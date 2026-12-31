import { inBackground, type Agent, type Group, type Project, type Shell, type Tree, type Worktree } from "../api";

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

function hottest(heats: Heat[]): Heat {
  return heats.reduce<Heat>((best, h) => (HEAT_RANK[h] < HEAT_RANK[best] ? h : best), "idle");
}

/** A checkout's RUN TERMINAL while it runs: nebula counts the worktree as
 * running for as long as its shell is alive. */
export function runningApp(tree: Tree, worktreeId: string): Shell | undefined {
  return (tree.terminals ?? []).find((t) => t.worktree_id === worktreeId && t.run_command !== null && t.alive);
}

export interface WorktreeNode {
  worktree: Worktree;
  /** Its RUN TERMINAL, while it runs. */
  app?: Shell;
  /** In the order they were made, so rows don't shuffle as statuses change. */
  agents: Agent[];
  heat: Heat;
  /** Files it changes that another live branch, or its base since it
   * branched, changes too. */
  shared: number;
  /** Whether another branch shares any, not only the base. */
  sharedWithBranches: boolean;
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

export interface ProjectNode {
  project: Project;
  /** The root checkout first, then the rest in the order they were made. */
  worktrees: WorktreeNode[];
  counts: Record<Heat, number>;
  heat: Heat;
  /** The latest status change of any of its sessions. */
  last: number;
  /** How many of its checkouts have their RUN TERMINAL running. */
  apps: number;
}

/** The tree as the map draws it. Orders stay put while statuses change, so
 * everything keeps its place on the map. Ids are ULIDs: sorting them sorts
 * by creation. */
export function buildModel(tree: Tree): ProjectNode[] {
  // A group's orchestrator folder is drawn as the group's header instead.
  const hidden = new Set(tree.groups.map((g) => g.orchestrator_project).filter(Boolean));
  const byWorktree = new Map<string, Agent[]>();
  for (const a of tree.agents) {
    const list = byWorktree.get(a.worktree_id) ?? [];
    list.push(a);
    byWorktree.set(a.worktree_id, list);
  }
  return tree.projects.filter((p) => !hidden.has(p.id)).map((project) => {
    const worktrees = tree.worktrees
      .filter((w) => w.project_id === project.id)
      .map((worktree) => {
        const agents = (byWorktree.get(worktree.id) ?? []).sort((a, b) => a.id.localeCompare(b.id));
        const app = runningApp(tree, worktree.id);
        return { worktree, agents, app, heat: hottest(agents.map(heatOf)), ...sharedFiles(tree, worktree.id) };
      })
      // A side worktree with no sessions still shows, as nebula shows it:
      // one an agent cut in another project has none of its own.
      .sort((a, b) => Number(b.worktree.is_main) - Number(a.worktree.is_main) || a.worktree.id.localeCompare(b.worktree.id));
    const agents = worktrees.flatMap((w) => w.agents);
    const counts: Record<Heat, number> = { needs: 0, running: 0, done: 0, background: 0, idle: 0 };
    for (const a of agents) counts[heatOf(a)]++;
    return {
      project,
      worktrees,
      counts,
      heat: hottest(agents.map(heatOf)),
      last: agents.reduce((m, a) => Math.max(m, a.status_changed_at), 0),
      apps: worktrees.filter((w) => w.app).length,
    };
  });
}

/** Nothing to look at: no sessions, no app running, and no worktree beside its root. */
export function isEmpty(node: ProjectNode): boolean {
  return node.worktrees.every((w) => w.worktree.is_main && w.agents.length === 0 && !w.app);
}

/** Sessions in the order `.` walks them: waiting on you, working, unread
 * finishes, still running something in the background. */
export function attentionOrder(tree: Tree): Agent[] {
  return tree.agents
    .filter((a) => heatOf(a) !== "idle")
    .sort((a, b) => HEAT_RANK[heatOf(a)] - HEAT_RANK[heatOf(b)] || b.status_changed_at - a.status_changed_at);
}

export interface GroupNode {
  group: Group;
  /** Its projects on the map, in the group's order. */
  members: ProjectNode[];
  orchestrator: Agent | null;
  /** The sessions its orchestrator coordinates. */
  workers: Agent[];
  /** How its workers are doing, as one dot. */
  heat: Heat;
}

export function buildGroups(tree: Tree, nodes: ProjectNode[]): GroupNode[] {
  const byId = new Map(nodes.map((n) => [n.project.id, n]));
  const agents = new Map(tree.agents.map((a) => [a.id, a]));
  // Tasks draw no frame: their workers share their color instead.
  return tree.groups.filter((g) => g.kind !== "task").map((group) => {
    const workers = group.workers.map((id) => agents.get(id)).filter((a): a is Agent => Boolean(a));
    return {
      group,
      members: group.projects.map((id) => byId.get(id)).filter((n): n is ProjectNode => Boolean(n)),
      orchestrator: (group.orchestrator && agents.get(group.orchestrator)) || null,
      workers,
      heat: hottest(workers.map(heatOf)),
    };
  });
}

/** The group a session belongs to on the map: as its orchestrator, which
 * has no card of its own. A session that leads a task does. */
export function groupOfOrchestrator(tree: Tree, agentId: string): Group | undefined {
  return tree.groups.find((g) => g.orchestrator === agentId && !g.lead);
}
