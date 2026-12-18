import { useCallback, useEffect, useRef, useState } from "react";
import { api, apiPath, ApiError, errorText } from "../api";

export type Severity = "high" | "medium" | "low" | "nit" | "question";

export interface ThreadMessage {
  id: string;
  from: "agent" | "you";
  /** Markdown. */
  body: string;
  at: number;
  agent?: string;
}

/** A conversation about some lines: an agent's finding, or a question
 * you asked, with every reply since. Kept on the PC, never on GitHub. */
export interface Thread {
  id: string;
  path: string;
  /** First and last line, from 1; both 0 for the file as a whole. */
  start: number;
  end: number;
  /** Those lines as they read when the thread began. */
  quote: string;
  severity?: Severity;
  title?: string;
  resolved: boolean;
  /** The session that answers it. */
  agent?: string;
  /** The session started to fix it. */
  fixer?: string;
  at: number;
  messages: ThreadMessage[];
}

export interface Discussion {
  threads: Thread[];
  version: number;
}

/** A thread placed in the file as it reads now. */
export interface PlacedThread {
  thread: Thread;
  start: number;
  end: number;
  /** Its lines are gone from the file. */
  outdated: boolean;
}

/** Your word was last: the agent owes an answer. */
export const waiting = (t: Thread) => t.messages[t.messages.length - 1]?.from === "you";

/** Where a thread's lines are in `lines` now: where they were if they're
 * still there, else the nearest place they read the same. */
export function place(t: Thread, lines: string[] | null): PlacedThread {
  if (!t.start || !t.quote || !lines) return { thread: t, start: t.start, end: t.end, outdated: false };
  const q = t.quote.split("\n");
  const fits = (at: number) => at >= 0 && at + q.length <= lines.length && q.every((l, k) => lines[at + k] === l);
  if (fits(t.start - 1)) return { thread: t, start: t.start, end: t.end, outdated: false };
  let best = -1;
  for (let i = 0; i + q.length <= lines.length; i++) {
    if (lines[i] === q[0] && fits(i) && (best < 0 || Math.abs(i - t.start + 1) < Math.abs(best - t.start + 1))) best = i;
  }
  if (best >= 0) return { thread: t, start: best + 1, end: best + q.length, outdated: false };
  const end = Math.min(t.end, lines.length);
  return { thread: t, start: Math.min(t.start, end), end, outdated: true };
}

export const SEVERITY_LOOK: Record<Severity, { label: string; className: string; border: string }> = {
  high: { label: "High", className: "bg-red/15 text-red", border: "var(--red)" },
  medium: { label: "Medium", className: "bg-amber/15 text-amber", border: "var(--amber)" },
  low: { label: "Low", className: "bg-accent/15 text-accent", border: "var(--accent)" },
  nit: { label: "Nit", className: "bg-surface-2 text-muted", border: "var(--muted)" },
  question: { label: "Question", className: "bg-accent/15 text-accent", border: "var(--accent)" },
};

/** Most serious first. */
export const SEVERITY_ORDER: Record<string, number> = { high: 0, medium: 1, low: 2, question: 3, nit: 4 };

/** A message couldn't reach the agent. `question` when a question is open
 * in its session, which sending again with `dismiss` closes. */
export interface SendError {
  message: string;
  question: boolean;
}

function sendError(e: unknown): SendError {
  return { message: errorText(e), question: e instanceof ApiError && e.status === 409 && /question is open/.test(e.message) };
}

/** The worktree's review threads, kept fresh while the page is open: the
 * agent files and answers them from its own session. */
export function useDiscussion(worktreeId: string, target: () => string | undefined) {
  const [discussion, setDiscussion] = useState<Discussion>({ threads: [], version: 0 });
  const [error, setError] = useState<string | null>(null);
  const version = useRef(-1);
  const pull = useCallback(async () => {
    try {
      const d = await api<Discussion>(apiPath`/api/worktrees/${worktreeId}/discussion`);
      setError(null);
      if (d.version === version.current) return;
      version.current = d.version;
      setDiscussion({ threads: d.threads ?? [], version: d.version });
    } catch (e) {
      setError(errorText(e));
    }
  }, [worktreeId]);

  useEffect(() => {
    version.current = -1;
    setDiscussion({ threads: [], version: 0 });
    pull();
    const t = setInterval(() => document.visibilityState === "visible" && pull(), 3000);
    const onFocus = () => pull();
    window.addEventListener("focus", onFocus);
    return () => {
      clearInterval(t);
      window.removeEventListener("focus", onFocus);
    };
  }, [pull]);

  /** Runs a change on the PC, then shows what it made. A failed send
   * throws a {@link SendError}. */
  const act = useCallback(
    async (run: () => Promise<unknown>) => {
      try {
        await run();
      } catch (e) {
        throw sendError(e);
      } finally {
        await pull();
      }
    },
    [pull],
  );

  const reply = useCallback(
    (thread: string, body: string, dismiss = false) =>
      act(() => api(apiPath`/api/worktrees/${worktreeId}/discussion/${thread}/reply`, { body: { body, dismiss, agent: target() } })),
    [act, worktreeId, target],
  );
  const ask = useCallback(
    (at: { path: string; start: number; end: number; quote: string }, body: string, dismiss = false) =>
      act(() => api(apiPath`/api/worktrees/${worktreeId}/discussion`, { body: { ...at, body, dismiss, agent: target() } })),
    [act, worktreeId, target],
  );
  const resolve = useCallback(
    (thread: string, resolved: boolean) =>
      act(() => api(apiPath`/api/worktrees/${worktreeId}/discussion/${thread}/resolve`, { body: { resolved } })),
    [act, worktreeId],
  );
  const remove = useCallback(
    (thread: string) =>
      act(() => api(apiPath`/api/worktrees/${worktreeId}/discussion/${thread}/delete`, { body: {} })),
    [act, worktreeId],
  );
  /** Starts a session in the worktree to fix it; answers the session's id. */
  const fix = useCallback(
    async (thread: string, note: string) => {
      let agent = "";
      await act(async () => {
        agent = (await api<{ agent_id: string }>(apiPath`/api/worktrees/${worktreeId}/discussion/${thread}/fix`, { body: { note } })).agent_id;
      });
      return agent;
    },
    [act, worktreeId],
  );
  const clear = useCallback(
    (resolvedOnly: boolean) =>
      act(() => api(apiPath`/api/worktrees/${worktreeId}/discussion/clear`, { body: { resolved_only: resolvedOnly } })),
    [act, worktreeId],
  );

  return { threads: discussion.threads, error, reply, ask, resolve, remove, fix, clear, refresh: pull };
}

/** What a thread's actions need, for the cards that show it. */
export interface ThreadActions {
  reply(thread: string, body: string, dismiss?: boolean): Promise<void>;
  resolve(thread: string, resolved: boolean): Promise<void>;
  remove(thread: string): Promise<void>;
  /** Starts a session to fix it, with `note` as extra instructions;
   * answers the session's id. */
  fix(thread: string, note: string): Promise<string>;
  /** The name of the session a thread's messages go to. */
  agentName(thread: Thread): string | undefined;
  /** It's at work on something. */
  agentBusy(thread: Thread): boolean;
}
