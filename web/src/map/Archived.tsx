import { useState } from "react";
import { ago, api, apiPath, errorText, inBackground, taskLedBy, type Agent, type ArchivedAgent, type Tree } from "../api";
import { useNow } from "../components/ui";

/** Sessions that are done with: not mid-turn, not waiting on you, with
 * nothing left running in the background, and not a group's orchestrator or
 * a session leading a task. What "archive the finished ones" takes. */
export const archivable = (tree: Tree, agents: Agent[]) =>
  agents.filter((a) => a.role !== "orchestrator" && !taskLedBy(tree, a.id) && a.status !== "running" && a.status !== "needs_feedback" && !inBackground(a));

/** Archives each; throws once all were tried if any failed. */
export async function archiveAll(ids: string[]) {
  const results = await Promise.allSettled(ids.map((id) => api(apiPath`/api/agents/${id}/archive`, { method: "POST" })));
  const failed = results.filter((r) => r.status === "rejected");
  if (failed.length) throw new Error(`${failed.length} of ${ids.length} didn't archive: ${errorText((failed[0] as PromiseRejectedResult).reason)}`);
}

export async function restoreAll(ids: string[]) {
  await Promise.allSettled(ids.map((id) => api(apiPath`/api/agents/${id}/unarchive`, { method: "POST" })));
}

export const archivedIn = (tree: Tree, worktreeIds: string[]) => tree.archived.filter((a) => worktreeIds.includes(a.worktree_id));

/** Archived sessions in some checkouts, to restore or delete for good. */
export function ArchivedList({
  tree,
  worktreeIds,
  showBranch,
  onRestored,
}: {
  tree: Tree;
  worktreeIds: string[];
  /** Name each one's branch: the list spans checkouts. */
  showBranch?: boolean;
  onRestored: (id: string) => void;
}) {
  const archived = archivedIn(tree, worktreeIds);
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (archived.length === 0) return null;
  const branchOf = (a: ArchivedAgent) => {
    const w = tree.worktrees.find((x) => x.id === a.worktree_id);
    return w ? (w.is_main ? "root" : w.branch) : "";
  };
  return (
    <section className="border-t border-line">
      <button
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className="flex w-full items-center gap-2 px-4 py-2.5 text-left text-xs font-semibold tracking-wide text-muted uppercase hover:bg-surface-2"
      >
        <svg viewBox="0 0 24 24" className={`size-3.5 transition-transform ${open ? "rotate-90" : ""}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
          <path d="M9 6l6 6-6 6" />
        </svg>
        Archived · {archived.length}
      </button>
      {open && (
        <>
          {error && (
            <button onClick={() => setError(null)} className="w-full bg-red/10 px-4 py-2 text-left text-sm text-red">
              {error}
            </button>
          )}
          <ul className="divide-y divide-line">
            {archived.map((a) => (
              <ArchivedRow key={a.id} agent={a} branch={showBranch ? branchOf(a) : undefined} onRestored={onRestored} onError={setError} />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

function ArchivedRow({
  agent,
  branch,
  onRestored,
  onError,
}: {
  agent: ArchivedAgent;
  branch?: string;
  onRestored: (id: string) => void;
  onError: (e: string) => void;
}) {
  const now = useNow(60_000);
  const when = ago(agent.archived_at, now);
  const [busy, setBusy] = useState<"restore" | "delete" | null>(null);
  const [deleting, setDeleting] = useState(false);
  const run = async (what: "restore" | "delete") => {
    setBusy(what);
    try {
      await api(apiPath`/api/agents/${agent.id}/${what === "restore" ? "unarchive" : "delete"}`, { method: "POST" });
      if (what === "restore") onRestored(agent.id);
    } catch (e) {
      onError(errorText(e));
      setBusy(null);
    }
  };
  return (
    <li className="flex items-center gap-2 py-2 pr-2 pl-4">
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium text-muted">{agent.name}</div>
        <div className="truncate text-xs text-muted">
          {branch && <span className="font-mono">{branch} · </span>}
          {agent.archived_at > 0 && (when === "now" ? "archived just now" : `archived ${when} ago`)}
          {agent.archived_at > 0 && agent.last_prompt && " · "}
          {agent.last_prompt}
        </div>
      </div>
      {deleting ? (
        <>
          <button disabled={busy !== null} onClick={() => run("delete")} className="h-8 shrink-0 rounded-lg bg-red px-2.5 text-xs font-medium text-white disabled:opacity-50 dark:text-bg">
            {busy === "delete" ? "Deleting…" : "Delete for good"}
          </button>
          <button disabled={busy !== null} onClick={() => setDeleting(false)} className="h-8 shrink-0 rounded-lg bg-surface-2 px-2.5 text-xs hover:bg-line">
            Keep
          </button>
        </>
      ) : (
        <>
          <button
            disabled={busy !== null}
            onClick={() => run("restore")}
            title="Back on the map; it resumes when you open it"
            className="h-8 shrink-0 rounded-lg bg-surface-2 px-2.5 text-xs font-medium hover:bg-line disabled:opacity-50"
          >
            {busy === "restore" ? "Restoring…" : "Restore"}
          </button>
          <button
            disabled={busy !== null}
            onClick={() => setDeleting(true)}
            aria-label={`Delete ${agent.name} for good`}
            title="Delete for good"
            className="grid size-8 shrink-0 place-items-center rounded-lg text-muted hover:bg-red/10 hover:text-red disabled:opacity-50"
          >
            <TrashIcon />
          </button>
        </>
      )}
    </li>
  );
}

export function TrashIcon({ className = "size-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 002 2h6a2 2 0 002-2l1-12M9 7V4h6v3" />
    </svg>
  );
}
