import { ago, backgroundOf, etaOf, machineById, type Agent, type Group, type Machine, type Project, type Tree } from "../api";
import { HEAT_LOOK } from "./parts";
import { heatOf, sharedFiles, runningApp, type Heat } from "./model";
import type { Shell, Worktree } from "../api";

/** A session with everything a line about it says: where it is, and whose
 * work it does. The map, the task view and the left list draw from these. */
export interface Row {
  agent: Agent;
  worktree: Worktree;
  project: Project;
  /** The linked machine it's on; none: this one. */
  machine?: Machine;
  heat: Heat;
  /** The task or group it leads, else the one it works for. */
  team?: Group;
  /** It leads `team`, from its own project. */
  leads: boolean;
  /** Its leader is on another machine: the work was sent there. */
  sent: boolean;
  /** Its checkout's RUN TERMINAL, while it runs. */
  app?: Shell;
  /** Files its checkout changes that another branch or the base changes too. */
  shared: number;
  sharedWithBranches: boolean;
}

/** Whether an agent coordinates others from a folder of its own: it's drawn
 * with the orchestrators, not in a project. */
export function isOrchestrator(tree: Tree, a: Agent) {
  return a.role === "orchestrator" || tree.groups.some((g) => g.orchestrator === a.id && !g.lead);
}

/** Every session but the orchestrators, in the order they were made, so
 * nothing changes places as statuses do. Ids are ULIDs: they sort by age. */
export function buildRows(tree: Tree): Row[] {
  const worktrees = new Map(tree.worktrees.map((w) => [w.id, w]));
  const projects = new Map(tree.projects.map((p) => [p.id, p]));
  const team = new Map<string, { group: Group; leads: boolean }>();
  // A leader's own task comes before one it works for.
  for (const g of tree.groups) for (const id of g.workers) if (!team.has(id)) team.set(id, { group: g, leads: false });
  for (const g of tree.groups) if (g.lead && g.orchestrator) team.set(g.orchestrator, { group: g, leads: true });
  const checkouts = new Map<string, Pick<Row, "app" | "shared" | "sharedWithBranches">>();
  const checkout = (id: string) => {
    let c = checkouts.get(id);
    if (!c) checkouts.set(id, (c = { app: runningApp(tree, id), ...sharedFiles(tree, id) }));
    return c;
  };
  return [...tree.agents]
    .sort((a, b) => a.id.localeCompare(b.id))
    .flatMap((agent) => {
      const worktree = worktrees.get(agent.worktree_id);
      const project = worktree && projects.get(worktree.project_id);
      if (!worktree || !project || isOrchestrator(tree, agent)) return [];
      const t = team.get(agent.id);
      return [
        {
          agent,
          worktree,
          project,
          machine: machineById(tree, project.machine),
          heat: heatOf(agent),
          team: t?.group,
          leads: t?.leads ?? false,
          sent: Boolean(t && !t.leads && (project.machine ?? "") !== (t.group.machine ?? "")),
          ...checkout(worktree.id),
        },
      ];
    });
}

/** The branch as a line shows it: "root" for the main checkout. */
export const branchName = (w: Worktree) => (w.is_main ? "root" : w.branch);

/** How a session is doing, in a few words. */
export function stateOf(agent: Agent, now: number): { text: string; title?: string; className: string } {
  const heat = heatOf(agent);
  const className = heat === "idle" ? "text-muted" : HEAT_LOOK[heat].text;
  switch (heat) {
    case "needs":
      return { text: "Needs you", className };
    case "running": {
      const eta = etaOf(agent, now);
      return eta ? { text: eta.text, title: eta.title, className } : { text: "Working", className };
    }
    case "done":
      return { text: "Finished", className };
    case "background": {
      const work = backgroundOf(agent);
      return { text: work?.text ?? "In background", title: work?.title, className };
    }
    default:
      return { text: ago(agent.status_changed_at, now), className };
  }
}
