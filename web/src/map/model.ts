import { inBackground, type Agent, type Group, type Shell, type Tree } from "../api";

/** How much a session wants you: nebula's red, amber and blue, green
 * for one whose turn left something running, else nothing. */
export type Heat = "needs" | "running" | "done" | "background" | "idle";

export const HEAT_RANK: Record<Heat, number> = { needs: 0, running: 1, done: 2, background: 3, idle: 4 };

export function heatOf(a: Pick<Agent, "status" | "unseen" | "background">): Heat {
  if (a.status === "needs_feedback") return "needs";
  if (a.status === "running") return "running";
  if (a.status === "finished" && a.unseen) return "done";
  if (inBackground(a)) return "background";
  return "idle";
}

/** A checkout's RUN TERMINAL while it runs: nebula counts the worktree as
 * running for as long as its shell is alive. */
export function runningApp(tree: Tree, worktreeId: string): Shell | undefined {
  return (tree.terminals ?? []).find((t) => t.worktree_id === worktreeId && t.run_command !== null && t.alive);
}

/** How many files a checkout shares with other branches and its base. */
export function sharedFiles(tree: Tree, worktreeId: string): { shared: number; sharedWithBranches: boolean } {
  const paths = new Set<string>();
  let least = 0;
  let sharedWithBranches = false;
  for (const o of tree.overlaps ?? []) {
    if (o.a.worktree_id !== worktreeId && o.b.worktree_id !== worktreeId) continue;
    sharedWithBranches = true;
    for (const f of o.files) paths.add(f.path);
    least = Math.max(least, o.count);
  }
  const moved = (tree.base_moved ?? []).find((m) => m.worktree_id === worktreeId);
  if (moved) {
    for (const f of moved.files) paths.add(f.path);
    least = Math.max(least, moved.count);
  }
  // The lists are cut at 50 files; the counts are whole.
  return { shared: Math.max(paths.size, least), sharedWithBranches };
}

/** Sessions in the order `.` walks them: waiting on you, working, unread
 * finishes, still running something in the background. */
export function attentionOrder(tree: Tree): Agent[] {
  return tree.agents
    .filter((a) => heatOf(a) !== "idle")
    .sort((a, b) => HEAT_RANK[heatOf(a)] - HEAT_RANK[heatOf(b)] || b.status_changed_at - a.status_changed_at);
}

/** The group a session is the orchestrator of. A session that leads a task
 * from its own project isn't one: it has a place of its own on the map. */
export function groupOfOrchestrator(tree: Tree, agentId: string): Group | undefined {
  return tree.groups.find((g) => g.orchestrator === agentId && !g.lead);
}
