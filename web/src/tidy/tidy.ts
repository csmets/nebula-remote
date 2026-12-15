import { api, type WorktreeCheck } from "../api";

/** What a sweep found: a merged or closed PR's worktree, a stale session, or an empty worktree. */
export type TidyKind = "merged" | "closed" | "stale" | "empty";

export interface TidySettings {
  /** Clean up a worktree on its own once its PR merged. */
  auto_merged: boolean;
  /** Archive stale sessions on their own. */
  auto_stale: boolean;
  /** Days a finished, seen session sits untouched before it's stale. */
  stale_days: number;
}

export interface Named {
  id: string;
  name: string;
}

export interface TidyPr {
  number: number;
  url: string;
  title: string;
  head_sha: string;
  /** When it merged or closed, RFC 3339. */
  at: string;
}

export interface Candidate {
  /** `<kind>:<worktree or session id>`. */
  id: string;
  kind: TidyKind;
  project_id: string;
  project: string;
  worktree_id: string;
  branch: string;
  is_main: boolean;
  /** What it archives: a stale session, or a worktree's live sessions. */
  sessions: Named[];
  /** Archived sessions that leave with a deleted worktree. */
  archived: number;
  pr: TidyPr | null;
  /** What deleting the worktree would lose. */
  check: WorktreeCheck | null;
  /** A stale session's last status change, epoch ms. */
  since: number;
  last_prompt: string | null;
  /** The sweep does it on its own. */
  auto: boolean;
  /** Why it can't be done now. */
  blocked: string | null;
  /** Why the last automatic try didn't do it; not tried on its own again for a day. */
  tried: string | null;
}

export interface TidyEntry {
  id: string;
  at: number;
  kind: TidyKind;
  auto: boolean;
  project: string;
  /** None for the main checkout. */
  branch: string | null;
  pr: TidyPr | null;
  sessions: Named[];
  ok: boolean;
  message: string | null;
  /** Sessions an undo restores. */
  undo: string[];
  undone: boolean;
}

export interface TidyReport {
  settings: TidySettings;
  swept_at: number | null;
  sweeping: boolean;
  candidates: Candidate[];
  problems: { project: string; message: string }[];
  /** Newest first. */
  log: TidyEntry[];
}

export interface TidyResult {
  id: string;
  ok: boolean;
  message: string | null;
}

export const tidyReport = () => api<TidyReport>("/api/tidy");
export const tidyNow = () => api<TidyReport>("/api/tidy/sweep", { method: "POST" });
export const tidyApply = (ids: string[]) => api<{ results: TidyResult[]; report: TidyReport }>("/api/tidy/apply", { body: { ids } });
export const tidyUndo = (entry: string) => api<TidyReport>(`/api/tidy/undo/${encodeURIComponent(entry)}`, { method: "POST" });
export const tidySettings = () => api<TidySettings>("/api/tidy/settings");
export const saveTidySettings = (settings: TidySettings) => api<TidySettings>("/api/tidy/settings", { body: settings });

/** It deletes a worktree, not just archives sessions. */
export const deletes = (c: Candidate) => c.kind !== "stale";

/** Ticked to start with: whatever goes without losing anything. A closed PR's
 * worktree waits for you to tick it. */
export const pickedFirst = (c: Candidate) => !c.blocked && c.kind !== "closed";
