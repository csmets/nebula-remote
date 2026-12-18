import { useCallback, useEffect, useRef, useState } from "react";
import { api, apiPath, type FileDiff } from "../api";
import { extOf } from "./files";

/** A note on some lines of a file, for the agent to act on. */
export interface ReviewComment {
  id: string;
  path: string;
  /** First and last line, from 1; both 0 for the file as a whole. */
  start: number;
  end: number;
  /** Those lines as they read when the comment was made: how the comment
   * finds them again after the file changes. */
  quote: string;
  body: string;
  at: number;
  /** The quoted lines are gone from the file. */
  outdated?: boolean;
}

/** The review being drafted on a worktree, kept on the PC so the phone and
 * the desktop share it. */
export interface Review {
  comments: ReviewComment[];
  /** A note on the whole thing. */
  summary: string;
  /** The session it goes to. */
  target?: string;
  /** Files marked reviewed: each path, with what the file held then
   * ({@link fingerprint}). Kept when the review is sent. */
  viewed: Record<string, string>;
}

const EMPTY: Review = { comments: [], summary: "", viewed: {} };

function normalize(value: unknown): Review {
  const v = (value ?? {}) as Partial<Review>;
  return {
    comments: Array.isArray(v.comments) ? v.comments.filter((c) => c && typeof c.path === "string") : [],
    summary: typeof v.summary === "string" ? v.summary : "",
    target: typeof v.target === "string" ? v.target : undefined,
    viewed: Object.fromEntries(
      Object.entries(v.viewed && typeof v.viewed === "object" ? v.viewed : {}).filter(([, h]) => typeof h === "string"),
    ),
  };
}

export const isEmpty = (r: Review) => r.comments.length === 0 && !r.summary.trim();

/** What's saved: nothing at all drops the file on the PC. */
const stored = (r: Review) => (isEmpty(r) && !r.target && Object.keys(r.viewed).length === 0 ? {} : r);

/** What a changed file holds now. A reviewed mark holds while it's the
 * same: once the file changes, it wants reviewing again. */
export const fingerprint = (f: FileDiff) => f.hash || `${f.status}:${f.added}:${f.removed}`;

export const isReviewed = (r: Review, f: FileDiff) => r.viewed[f.path] === fingerprint(f);

/** Marks `files` reviewed, or not. */
export function markReviewed(r: Review, files: FileDiff[], on: boolean): Review {
  const viewed = { ...r.viewed };
  for (const f of files) {
    if (on) viewed[f.path] = fingerprint(f);
    else delete viewed[f.path];
  }
  return { ...r, viewed };
}

/** The worktree's draft review, saved shortly after each change. With no
 * worktree, it's kept in memory only. */
export function useReview(worktreeId: string | undefined) {
  const [review, setReview] = useState<Review>(EMPTY);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const latest = useRef(review);
  const timer = useRef<number | null>(null);

  const pull = useCallback(async () => {
    if (timer.current !== null) return; // a save is on its way: ours is newer
    if (!worktreeId) return setLoaded(true);
    try {
      const next = normalize(await api(apiPath`/api/worktrees/${worktreeId}/review`));
      latest.current = next;
      setReview(next);
    } catch {
      // Keep what's shown; the next save will say if the PC is gone.
    } finally {
      setLoaded(true);
    }
  }, [worktreeId]);

  useEffect(() => {
    latest.current = EMPTY;
    setReview(EMPTY);
    setLoaded(false);
    pull();
    // Pick up what was drafted on another screen.
    const onFocus = () => pull();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [pull]);

  const push = useCallback(async () => {
    timer.current = null;
    const r = latest.current;
    if (!worktreeId) return;
    try {
      await api(apiPath`/api/worktrees/${worktreeId}/review`, { method: "PUT", body: stored(r) });
      setError(null);
    } catch (e) {
      setError(`Couldn't save the review: ${e instanceof Error ? e.message : String(e)}`);
    }
  }, [worktreeId]);

  const update = useCallback(
    (change: (r: Review) => Review) => {
      const next = change(latest.current);
      if (next === latest.current) return;
      latest.current = next;
      setReview(next);
      if (timer.current !== null) clearTimeout(timer.current);
      timer.current = window.setTimeout(push, 400);
    },
    [push],
  );

  // Don't lose the last keystrokes to a closed tab.
  useEffect(() => {
    const flush = () => {
      if (timer.current === null) return;
      clearTimeout(timer.current);
      timer.current = null;
      if (!worktreeId) return;
      const r = latest.current;
      fetch(apiPath`/api/worktrees/${worktreeId}/review`, {
        method: "PUT",
        keepalive: true,
        credentials: "same-origin",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(stored(r)),
      }).catch(() => {});
    };
    window.addEventListener("pagehide", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [worktreeId]);

  return { review, loaded, error, update };
}

export function newId() {
  return Math.random().toString(36).slice(2, 10) + Date.now().toString(36).slice(-4);
}

/** Moves a comment to where its quoted lines are now, or marks it outdated
 * when they're nowhere in `text`. */
export function reanchor(c: ReviewComment, lines: string[]): ReviewComment {
  if (!c.start || !c.quote) return c;
  const q = c.quote.split("\n");
  const fits = (at: number) => at >= 0 && at + q.length <= lines.length && q.every((l, k) => lines[at + k] === l);
  if (fits(c.start - 1)) return c.outdated ? { ...c, outdated: false } : c;
  let best = -1;
  for (let i = 0; i + q.length <= lines.length; i++) {
    if (lines[i] === q[0] && fits(i) && (best < 0 || Math.abs(i - c.start + 1) < Math.abs(best - c.start + 1))) best = i;
  }
  if (best >= 0) return { ...c, start: best + 1, end: best + q.length, outdated: false };
  return c.outdated ? c : { ...c, outdated: true };
}

export function lineLabel(c: Pick<ReviewComment, "start" | "end">) {
  if (!c.start) return "whole file";
  return c.start === c.end ? `line ${c.start}` : `lines ${c.start}–${c.end}`;
}

const LANG_TAG: Record<string, string> = {
  rs: "rust",
  ts: "ts",
  tsx: "tsx",
  js: "js",
  jsx: "jsx",
  py: "python",
  go: "go",
  rb: "ruby",
  lua: "lua",
  sh: "bash",
  md: "markdown",
  json: "json",
  toml: "toml",
  yml: "yaml",
  yaml: "yaml",
  css: "css",
  html: "html",
  astro: "astro",
  sql: "sql",
  cs: "csharp",
  cpp: "cpp",
  c: "c",
  h: "c",
  java: "java",
  kt: "kotlin",
  swift: "swift",
  gd: "gdscript",
};

/** The quoted code, cut to a readable length. */
function snippet(quote: string) {
  const lines = quote.split("\n");
  if (lines.length <= 24) return quote;
  return [...lines.slice(0, 18), `… ${lines.length - 18} more lines`].join("\n");
}

function fenced(code: string, lang: string) {
  const fence = code.includes("```") ? "~~~~" : "```";
  return `${fence}${lang}\n${code}\n${fence}`;
}

/** The review as one message to the agent: each comment with its file,
 * lines and the code it's about, then the overall note. */
export function formatReview(review: Review, where: string) {
  const comments = [...review.comments].sort((a, b) => a.path.localeCompare(b.path) || a.start - b.start);
  const n = comments.length;
  const parts: string[] = [];
  if (n) {
    parts.push(
      `Code review on ${where}: ${n} comment${n === 1 ? "" : "s"}. Please work through ${n === 1 ? "it" : "each one"}, then tell me what you changed. Line numbers are for the files as they are on disk now.`,
    );
    comments.forEach((c, i) => {
      let head = `${i + 1}. ${c.path}`;
      if (c.start) head += ` ${lineLabel(c)}`;
      else head += " (the whole file)";
      if (c.outdated) head += " (this code has changed since I commented; it's quoted as it was)";
      const block = [head];
      if (c.start && c.quote) block.push(fenced(snippet(c.quote), LANG_TAG[extOf(c.path)] ?? ""));
      block.push(c.body.trim());
      parts.push(block.join("\n"));
    });
    if (review.summary.trim()) parts.push(`Overall: ${review.summary.trim()}`);
  } else {
    parts.push(`About ${where}: ${review.summary.trim()}`);
  }
  return parts.join("\n\n");
}
