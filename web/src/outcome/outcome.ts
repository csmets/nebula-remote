import { useCallback, useEffect, useState } from "react";
import { api, apiPath, errorText, taskLedBy, type Agent, type PullRequest, type RulesOutcome, type Tree } from "../api";

export type CheckKind = "test" | "build" | "lint";
export type Verdict = "running" | "passed" | "failed" | "unknown";

/** A test or build a session's turn ran. */
export interface CheckRun {
  /** What ran, without flags: `cargo test`, `npm run build`. */
  label: string;
  kind: CheckKind;
  verdict: Verdict;
  /** The command's first line. */
  command: string;
  at: string | null;
}

export interface Diffstat {
  /** What the branch is measured against: `origin/main`, or `HEAD` on a main checkout. */
  base: string;
  files: number;
  added: number;
  removed: number;
  /** Commits the base lacks. */
  commits: number;
  /** Files with edits not yet committed. */
  uncommitted: number;
  /** Commits not pushed yet; null when the branch was never pushed. */
  unpushed: number | null;
}

export interface OutcomePr extends PullRequest {
  /** UNKNOWN while GitHub works it out. */
  mergeable: "MERGEABLE" | "CONFLICTING" | "UNKNOWN" | null;
}

/** What a finished session did, without opening it. */
export interface Outcome {
  /** Its last message's first sentence or two. */
  said: string | null;
  /** The question its last message ends on: a "Done" that waits on you. */
  asks: string | null;
  /** The latest of each test and build its turn ran. */
  checks: CheckRun[];
  /** Its turn ran none: these are from the last turn that did. */
  checks_earlier: boolean;
  /** What it found checking its work against the project's rules. */
  rules: RulesOutcome | null;
  changed: Diffstat | null;
  changed_error: string | null;
  pr: OutcomePr | null;
  pr_error: string | null;
  /** All of it on one line, as the finish notification says it. */
  digest: string;
  /** Epoch ms its git and GitHub part was read. */
  read_at: number;
}

/** Cards already read, so moving between the inbox, triage and the map shows them at once. */
const seen = new Map<string, Outcome>();

/** How often an open card asks again (the server answers from its cache unless something moved). */
const REFRESH_MS = 90_000;

/** A session's outcome card, read again whenever it runs a turn. */
export function useOutcome(agent: Pick<Agent, "id" | "status" | "status_changed_at">) {
  const id = agent.id;
  const [outcome, setOutcome] = useState<Outcome | null>(() => seen.get(id) ?? null);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      const o = await api<Outcome>(apiPath`/api/agents/${id}/outcome`);
      seen.set(id, o);
      setOutcome(o);
      setError(null);
    } catch (e) {
      setError(errorText(e));
    }
  }, [id]);
  useEffect(() => {
    setOutcome(seen.get(id) ?? null);
    load();
    // A turn's last message reaches the transcript just after its status.
    const fresh = Date.now() - agent.status_changed_at < 10_000;
    const again = fresh ? setTimeout(load, 2000) : undefined;
    return () => clearTimeout(again);
  }, [id, load, agent.status, agent.status_changed_at]);
  useEffect(() => {
    const t = setInterval(() => document.visibilityState === "visible" && load(), REFRESH_MS);
    return () => clearInterval(t);
  }, [load]);
  return { outcome, error, reload: load };
}

/** Finished sessions to step through: unread ones (the inbox's Done), newest
 * first, and with `all`, the read ones never closed out after them. */
export function triageQueue(tree: Tree, all: boolean) {
  const byRecent = (a: Agent, b: Agent) => b.status_changed_at - a.status_changed_at;
  const finished = tree.agents.filter((a) => a.status === "finished");
  const done = finished.filter((a) => a.unseen).sort(byRecent);
  const read = all ? finished.filter((a) => !a.unseen && a.role !== "orchestrator" && !taskLedBy(tree, a.id)).sort(byRecent) : [];
  return [...done, ...read].map((a) => a.id);
}

/** Read finished sessions that were never closed out. */
export const leftOpen = (tree: Tree) => tree.agents.filter((a) => a.status === "finished" && !a.unseen && a.role !== "orchestrator" && !taskLedBy(tree, a.id));
