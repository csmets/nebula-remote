import type { Agent, Group, Project, Shell, Tree, Worktree } from "../../api";
import { heatOf, HEAT_RANK, runningApp, sharedFiles, type Heat } from "../model";

function hottest(heats: Heat[]): Heat {
  return heats.reduce<Heat>((best, h) => (HEAT_RANK[h] < HEAT_RANK[best] ? h : best), "idle");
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

/** The tree as the canvas draws it. Orders stay put while statuses change, so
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
