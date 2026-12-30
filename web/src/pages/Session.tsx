import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useParams } from "react-router";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ago, api, apiPath, GROUP_TAG, type Agent, type Item, type Question, type Screen, type Transcript } from "../api";
import { ShellsChip } from "../components/BackgroundShells";
import { Composer } from "../components/Composer";
import { DialogPanel } from "../components/DialogPanel";
import { SessionMenu, SessionTabs, SessionTitle } from "../components/session";
import { BackgroundNote, Header, StatusDot, statusLook, useNow } from "../components/ui";
import { useLive } from "../tree";

type ToolItem = Extract<Item, { kind: "tool" }>;
type Block = Exclude<Item, ToolItem> | { kind: "tools"; tools: ToolItem[] };

export function Session() {
  const { id = "" } = useParams();
  const { tree } = useLive();
  const agent = tree?.agents.find((a) => a.id === id);
  const [transcript, setTranscript] = useState<Transcript | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setTranscript(await api<Transcript>(apiPath`/api/agents/${id}/transcript`));
      setError(null);
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
  }, [id]);

  // Reload on every status change — and once more shortly after, since a
  // turn's last message reaches the transcript just after its status does —
  // and keep polling while a turn is in progress.
  const active = agent?.status === "running" || agent?.status === "needs_feedback";
  useEffect(() => {
    load();
    const again = setTimeout(load, 1500);
    return () => clearTimeout(again);
  }, [load, agent?.status, agent?.status_changed_at]);
  useEffect(() => {
    if (!active) return;
    const t = setInterval(() => document.visibilityState === "visible" && load(), 4000);
    return () => clearInterval(t);
  }, [active, load]);

  // Opening a session reads it, on the desktop too.
  useEffect(() => {
    if (agent?.unseen) api(apiPath`/api/agents/${id}/seen`, { method: "POST" }).catch(() => {});
  }, [agent?.unseen, id]);

  const waiting = agent?.status === "needs_feedback";
  // Dialogs mostly come with needs_feedback, but not all: a session started
  // in a new folder stops at Claude's trust prompt while still "running".
  const watch = waiting ? "fast" : active && agent?.alive ? "slow" : null;
  const [screen, refreshScreen] = useScreen(id, watch);
  const dialog = screen?.dialog ?? null;
  const [replying, setReplying] = useState(false);
  useEffect(() => setReplying(false), [dialog === null]);

  // After acting, the agent takes a moment to move on.
  const afterAction = () => {
    refreshScreen();
    setTimeout(load, 1200);
  };

  useStickToBottom(transcript);

  if (tree && !agent) {
    return (
      <>
        <Header back title="Session" />
        <p className="p-8 text-center text-sm text-muted">This session was archived or removed.</p>
      </>
    );
  }

  return (
    <>
      <Header
        back
        title={agent && <SessionTitle agent={agent} />}
        right={agent && <SessionMenu agent={agent} />}
        below={<SessionTabs id={id} />}
      />
      <main className="mx-auto max-w-2xl px-4 pt-4 pb-6">
        {error && <p className="mb-4 rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {transcript?.kind === "chat" && <Chat items={transcript.items} truncated={transcript.truncated} waiting={waiting} />}
        {transcript?.kind === "text" && (
          <pre className="overflow-x-auto font-mono text-xs leading-relaxed whitespace-pre-wrap">{transcript.text}</pre>
        )}
        {!transcript && !error && <p className="py-8 text-center text-sm text-muted">Loading…</p>}
      </main>
      {agent && (
        <footer
          className="sticky bottom-0 border-t border-line bg-bg/95 backdrop-blur"
          style={{ paddingBottom: "env(safe-area-inset-bottom)" }}
        >
          <div className="mx-auto max-w-2xl space-y-2 px-4 pt-2 pb-3">
            <StatusLine agent={agent} />
            {dialog && !replying ? (
              <DialogPanel agentId={id} dialog={dialog} onDone={afterAction} onReply={() => setReplying(true)} />
            ) : (
              <Composer
                agent={agent}
                dismiss={Boolean(dialog)}
                onSent={afterAction}
                onCancel={dialog ? () => setReplying(false) : undefined}
              />
            )}
          </div>
        </footer>
      )}
    </>
  );
}

/** The session's screen, polled — briskly while it waits on you — to catch open dialogs. */
export function useScreen(id: string, watch: "fast" | "slow" | null): [Screen | null, () => void] {
  const [screen, setScreen] = useState<Screen | null>(null);
  const fetchScreen = useCallback(() => {
    api<Screen>(apiPath`/api/agents/${id}/screen`).then(setScreen, () => {});
  }, [id]);
  useEffect(() => {
    if (!watch) {
      setScreen(null);
      return;
    }
    fetchScreen();
    const t = setInterval(() => document.visibilityState === "visible" && fetchScreen(), watch === "fast" ? 2500 : 5000);
    return () => clearInterval(t);
  }, [watch, fetchScreen]);
  return [screen, fetchScreen];
}

function StatusLine({ agent }: { agent: Agent }) {
  const now = useNow(15_000);
  const look = statusLook(agent);
  const text =
    agent.status === "needs_feedback"
      ? "Waiting for you"
      : agent.status === "running"
        ? "Working…"
        : `${look.label} · ${ago(agent.status_changed_at, now)}${agent.alive ? "" : " · not running"}`;
  return (
    <div className={`flex items-center gap-2 text-xs ${look.text}`}>
      <StatusDot agent={agent} />
      {text}
      <BackgroundNote agent={agent} />
      <ShellsChip agentId={agent.id} />
    </div>
  );
}

/** Lands at the newest message, and stays there as messages arrive unless the reader scrolled up. */
function useStickToBottom(content: unknown) {
  const first = useRef(true);
  const atBottom = useRef(true);
  useEffect(() => {
    const onScroll = () => {
      atBottom.current = window.innerHeight + window.scrollY >= document.body.scrollHeight - 160;
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => window.removeEventListener("scroll", onScroll);
  }, []);
  useLayoutEffect(() => {
    if (!content) return;
    if (first.current || atBottom.current) window.scrollTo(0, document.body.scrollHeight);
    first.current = false;
  }, [content]);
}

function group(items: Item[]): Block[] {
  const blocks: Block[] = [];
  for (const item of items) {
    const last = blocks[blocks.length - 1];
    if (item.kind === "tool") {
      if (last?.kind === "tools") last.tools.push(item);
      else blocks.push({ kind: "tools", tools: [item] });
    } else {
      blocks.push(item);
    }
  }
  return blocks;
}

export function Chat({ items, truncated, waiting }: { items: Item[]; truncated: boolean; waiting: boolean }) {
  const blocks = group(items);
  return (
    <div className="space-y-4">
      {truncated && <p className="text-center text-xs text-muted">Earlier messages are on your PC.</p>}
      {blocks.map((block, i) => {
        const last = i === blocks.length - 1;
        switch (block.kind) {
          case "user":
            return block.text.trimStart().startsWith(GROUP_TAG) ? <WorkerNews key={i} text={block.text} /> : <UserMessage key={i} text={block.text} />;
          case "assistant":
            return (
              <div key={i} className="md text-[15px]">
                <Markdown remarkPlugins={[remarkGfm]} components={{ a: (props) => <a {...props} target="_blank" rel="noreferrer" /> }}>
                  {block.text}
                </Markdown>
              </div>
            );
          case "system":
            return (
              <p key={i} className="text-center text-xs text-muted">
                {block.text}
              </p>
            );
          case "tools":
            return <Tools key={i} tools={block.tools} waiting={waiting && last} />;
          case "question":
            return <QuestionCard key={i} questions={block.questions} answered={block.answered} waiting={waiting && last} />;
        }
      })}
    </div>
  );
}

/** What nebula-remote told a group's orchestrator about its workers: not
 * something you typed, so it reads as a note, not your bubble. */
function WorkerNews({ text }: { text: string }) {
  const lines = text
    .trim()
    .split("\n")
    .slice(1)
    .map((l) => l.replace(/^-\s*/, ""));
  return (
    <div className="rounded-xl border border-dashed border-line px-3.5 py-2.5 text-sm text-muted">
      <div className="mb-1 text-xs font-semibold tracking-wide uppercase">Worker update</div>
      <ul className="space-y-1">
        {lines.map((l, i) => (
          <li key={i} style={{ overflowWrap: "anywhere" }}>
            {l}
          </li>
        ))}
      </ul>
    </div>
  );
}

function UserMessage({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  const long = text.length > 600;
  return (
    <div className="flex justify-end">
      <div
        onClick={() => long && setOpen(!open)}
        className={`max-w-[88%] rounded-2xl rounded-br-md bg-accent/15 px-3.5 py-2.5 text-[15px] whitespace-pre-wrap ${
          long && !open ? "line-clamp-[10]" : ""
        }`}
        style={{ overflowWrap: "anywhere" }}
      >
        {text}
      </div>
    </div>
  );
}

const TOOL_MARK = { pending: "◌", ok: "✓", error: "✕" } as const;

function Tools({ tools, waiting }: { tools: ToolItem[]; waiting: boolean }) {
  const [open, setOpen] = useState(false);
  const pending = waiting ? tools.filter((t) => t.state === "pending") : [];
  const names = [...new Set(tools.map((t) => t.name))].slice(0, 4).join(", ");
  return (
    <div className="space-y-2">
      <div className="rounded-lg border border-line bg-surface text-sm">
        <button onClick={() => setOpen(!open)} className="flex w-full items-center gap-2 px-3 py-2 text-left text-muted">
          <svg viewBox="0 0 24 24" className={`size-3.5 shrink-0 transition ${open ? "rotate-90" : ""}`} fill="none" stroke="currentColor" strokeWidth="2.5">
            <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <span className="truncate">
            {tools.length === 1 ? `${tools[0].name} · ${tools[0].summary}` : `${tools.length} tool calls · ${names}`}
          </span>
        </button>
        {open && (
          <ul className="space-y-1 border-t border-line px-3 py-2">
            {tools.map((t) => (
              <li key={t.id} className="flex gap-2 font-mono text-xs">
                <span className={t.state === "error" ? "text-red" : t.state === "ok" ? "text-green" : "text-muted"}>{TOOL_MARK[t.state]}</span>
                <span className="shrink-0 text-muted">{t.name}</span>
                <span className="min-w-0 break-all">{t.summary}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
      {pending.map((t) => (
        <div key={t.id} className="rounded-lg border border-red/50 bg-red/10 p-3 text-sm">
          <div className="text-xs font-semibold tracking-wide text-red uppercase">Waiting for approval</div>
          <div className="mt-1 font-mono text-xs break-all">
            <span className="text-muted">{t.name}</span> {t.summary}
          </div>
        </div>
      ))}
    </div>
  );
}

/** The options an answer picked — the whole answer, or for several picks
 * each comma-joined part — and what was typed in besides. */
function picked(q: Question): { chosen: Set<string>; typed: string | null } {
  if (!q.answer) return { chosen: new Set(), typed: null };
  const labels = q.options.map((o) => o.label);
  if (labels.includes(q.answer)) return { chosen: new Set([q.answer]), typed: null };
  if (!q.multi_select) return { chosen: new Set(), typed: q.answer };
  const parts = q.answer.split(", ");
  // Typed text may hold ", " itself: whatever isn't an option, kept whole.
  const rest = parts.filter((a) => !labels.includes(a)).join(", ");
  return { chosen: new Set(parts.filter((a) => labels.includes(a))), typed: rest || null };
}

function QuestionCard({ questions, answered, waiting }: { questions: Question[]; answered: boolean; waiting: boolean }) {
  const open = waiting && !answered;
  const dismissed = answered && questions.every((q) => !q.answer);
  return (
    <div className={`rounded-xl border p-3 text-sm ${open ? "border-red/50 bg-red/10" : "border-line bg-surface"}`}>
      <div className={`text-xs font-semibold tracking-wide uppercase ${open ? "text-red" : "text-muted"}`}>
        {open ? "Question for you" : dismissed ? "Question dismissed" : answered ? "Answered" : "Question"}
      </div>
      {questions.map((q, i) => {
        const { chosen, typed } = picked(q);
        return (
          <div key={i} className="mt-2">
            <div className="font-medium">
              {q.question}
              {q.multi_select && <span className="ml-1.5 text-xs font-normal text-muted">· pick any</span>}
            </div>
            <ol className="mt-1.5 space-y-1">
              {q.options.map((o, j) => {
                const hit = chosen.has(o.label);
                return (
                  <li
                    key={j}
                    className={`rounded-md px-2.5 py-1.5 ${hit ? "bg-green/15 ring-1 ring-green/50" : "bg-surface-2"} ${answered && !hit ? "opacity-60" : ""}`}
                  >
                    <span className={hit ? "text-green" : "text-muted"}>{hit ? "✓" : `${j + 1}.`}</span> {o.label}
                    {o.description && <div className="text-xs text-muted">{o.description}</div>}
                  </li>
                );
              })}
            </ol>
            {typed && (
              <div className="mt-1 rounded-md bg-green/15 px-2.5 py-1.5 ring-1 ring-green/50">
                <span className="text-green">✓</span> “{typed}”
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
