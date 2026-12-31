import { machineById, type Agent, type Group, type Machine, type Project, type Shell, type Tree, type Worktree } from "../api";
import type { Labels } from "./Filter";
import { groupOfOrchestrator, heatOf, HEAT_RANK, runningApp, sharedFiles, type Heat } from "./model";
import { branchName, isOrchestrator, type Row } from "./rows";

/** A worktree on a line of its own: a side one with no session, as one an
 * agent cut in another project, or one whose app runs while its sessions
 * are quiet. */
export interface Spare {
  worktree: Worktree;
  project: Project;
  machine?: Machine;
  /** Its RUN TERMINAL, while it runs. */
  app?: Shell;
  shared: number;
  sharedWithBranches: boolean;
}

/** A project on the map. The same repo on this machine and on linked ones is
 * one card, with the machine said on each session. */
export interface ProjectCard {
  /** Its first project's id. */
  id: string;
  name: string;
  /** This machine's checkout of it, else the first linked one's. */
  project: Project;
  /** Every machine's, `project` first. */
  projects: Project[];
  /** The linked machine it's on, when it's on no other. */
  machine?: Machine;
  labels: string[];
  /** Its sessions, in the order they were made. */
  rows: Row[];
  spares: Spare[];
  counts: Record<Heat, number>;
  /** The latest status change of any of its sessions; 0: none yet. */
  last: number;
  /** The project group it's in. */
  group?: Group;
}

/** Nothing going on: every session read and still, and no app running. */
export const isQuiet = (c: ProjectCard) => c.rows.every((r) => r.heat === "idle") && !c.spares.some((s) => s.app);

function makeCard(tree: Tree, projects: Project[], rows: Row[], spares: Spare[], labels: string[], group?: Group): ProjectCard {
  const counts: Record<Heat, number> = { needs: 0, running: 0, done: 0, background: 0, idle: 0 };
  for (const r of rows) counts[r.heat]++;
  const machines = new Set(projects.map((p) => p.machine ?? ""));
  return {
    id: projects[0].id,
    name: projects[0].name,
    project: projects[0],
    projects,
    machine: machines.size === 1 ? machineById(tree, projects[0].machine) : undefined,
    labels,
    rows,
    spares,
    counts,
    last: rows.reduce((m, r) => Math.max(m, r.agent.status_changed_at), 0),
    group,
  };
}

/** The projects that are one: the same GitHub repo, once per machine. Two
 * clones of it on one machine stay apart. This machine's come first. */
function together(tree: Tree): Project[][] {
  const hidden = orchestratorFolders(tree);
  const out: Project[][] = [];
  const byRepo = new Map<string, Project[]>();
  const local = (p: Project) => Number(Boolean(p.machine));
  for (const p of [...tree.projects].sort((a, b) => local(a) - local(b))) {
    if (hidden.has(p.id)) continue;
    const same = p.repo ? byRepo.get(p.repo) : undefined;
    if (same && !same.some((o) => (o.machine ?? "") === (p.machine ?? ""))) {
      same.push(p);
      continue;
    }
    const set = [p];
    out.push(set);
    if (p.repo && !same) byRepo.set(p.repo, set);
  }
  return out;
}

/** The folders that only hold an orchestrator: it's drawn with the
 * orchestrators, so its folder isn't a project to look at. */
function orchestratorFolders(tree: Tree) {
  const out = new Set(tree.groups.map((g) => g.orchestrator_project).filter((id): id is string => Boolean(id)));
  const projectOf = new Map(tree.worktrees.map((w) => [w.id, w.project_id]));
  const others = new Set<string>();
  const led = new Set<string>();
  for (const a of tree.agents) {
    const project = projectOf.get(a.worktree_id);
    if (project) (isOrchestrator(tree, a) ? led : others).add(project);
  }
  for (const id of led) if (!others.has(id)) out.add(id);
  return out;
}

/** Every project as a card, by name. Names don't move as sessions come and
 * go, so neither do the cards. */
export function buildCards(tree: Tree, rows: Row[], labels: Labels): ProjectCard[] {
  const used = new Set(tree.agents.map((a) => a.worktree_id));
  const busy = new Set(tree.agents.filter((a) => heatOf(a) !== "idle").map((a) => a.worktree_id));
  return together(tree)
    .map((projects) => {
      const ids = new Set(projects.map((p) => p.id));
      const spares = tree.worktrees
        .filter((w) => ids.has(w.project_id) && !busy.has(w.id))
        .map((worktree) => {
          const project = projects.find((p) => p.id === worktree.project_id)!;
          return { worktree, project, machine: machineById(tree, project.machine), app: runningApp(tree, worktree.id), ...sharedFiles(tree, worktree.id) };
        })
        // The root checkout is always there, so it's news only while its app runs.
        .filter((s) => s.app || (!s.worktree.is_main && !used.has(s.worktree.id)))
        .sort((a, b) => a.worktree.id.localeCompare(b.worktree.id));
      return makeCard(
        tree,
        projects,
        rows.filter((r) => ids.has(r.project.id)),
        spares,
        [...new Set(projects.flatMap((p) => labels[p.id] ?? []))].sort(),
        tree.groups.find((g) => g.kind !== "task" && g.projects.some((id) => ids.has(id))),
      );
    })
    .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
}

/** The card with only some of its sessions, and none of its bare branches. */
function withRows(card: ProjectCard, rows: Row[]): ProjectCard {
  const counts: Record<Heat, number> = { needs: 0, running: 0, done: 0, background: 0, idle: 0 };
  for (const r of rows) counts[r.heat]++;
  return { ...card, rows, spares: [], counts };
}

/** What an orchestrator is linked to: each of its sessions, quiet ones too,
 * on its project's card, with the session that leads when one does; and a
 * group's projects that have none. */
export function linkedTo(cards: ProjectCard[], team: Team): { linked: ProjectCard[]; others: ProjectCard[] } {
  const mine = new Set(team.workers.map((r) => r.agent.id));
  if (team.group?.lead && team.leader) mine.add(team.leader.id);
  const linked: ProjectCard[] = [];
  const others: ProjectCard[] = [];
  for (const card of cards) {
    const rows = card.rows.filter((r) => mine.has(r.agent.id));
    if (rows.length > 0) linked.push(withRows(card, rows));
    else if (team.group && card.group?.id === team.id) others.push(card);
  }
  return { linked, others };
}

/** The card with only what's on one machine ("": this one). */
export function onOneMachine(tree: Tree, card: ProjectCard, machine: string): ProjectCard {
  const projects = card.projects.filter((p) => (p.machine ?? "") === machine);
  if (projects.length === 0 || projects.length === card.projects.length) return card;
  const ids = new Set(projects.map((p) => p.id));
  const made = makeCard(
    tree,
    projects,
    card.rows.filter((r) => ids.has(r.project.id)),
    card.spares.filter((s) => ids.has(s.project.id)),
    card.labels,
    card.group,
  );
  // It's the same card: it keeps its place and stays unfolded.
  return { ...made, id: card.id };
}

export const cardOf = (cards: ProjectCard[], projectId: string | undefined) => cards.find((c) => c.projects.some((p) => p.id === projectId));

export interface Section {
  id: string;
  title: string;
  group?: Group;
  cards: ProjectCard[];
}

/** A section per project group, then the projects in none. */
export function buildSections(tree: Tree, cards: ProjectCard[]): Section[] {
  const grouped = tree.groups
    .filter((g) => g.kind !== "task")
    .map((group) => ({ id: group.id, title: group.name, group, cards: cards.filter((c) => c.group?.id === group.id) }))
    .filter((s) => s.cards.length > 0);
  const rest = cards.filter((c) => !c.group);
  return [...grouped, ...(rest.length > 0 ? [{ id: "", title: grouped.length > 0 ? "On their own" : "Projects", cards: rest }] : [])];
}

/** The workers of one team on one machine. */
export interface Post {
  machine?: Machine;
  /** Not the leader's machine: the work was sent there. */
  sent: boolean;
  rows: Row[];
}

/** An orchestrator with the sessions it coordinates: a task's, a group's, or
 * nebula's own, which has no workers to list. */
export interface Team {
  /** The group's or task's id, else the orchestrator session's. */
  id: string;
  name: string;
  group?: Group;
  leader: Agent | null;
  /** The linked machine it's led from. */
  machine?: Machine;
  /** A task's color, else the accent. */
  color: string;
  workers: Row[];
  posts: Post[];
}

const ACCENT = "var(--accent)";

export function buildTeam(tree: Tree, group: Group, rows: Row[]): Team {
  const mine = new Set(group.workers);
  const workers = rows.filter((r) => mine.has(r.agent.id) && r.agent.id !== group.orchestrator);
  const machine = group.machine ?? "";
  // The leader's own machine first, then the ones work was sent to.
  const places = [...new Set(workers.map((r) => r.project.machine ?? ""))].sort((a, b) => Number(a !== machine) - Number(b !== machine) || a.localeCompare(b));
  return {
    id: group.id,
    name: group.name,
    group,
    leader: tree.agents.find((a) => a.id === group.orchestrator) ?? null,
    machine: machineById(tree, group.machine),
    color: (group.kind === "task" && group.color) || ACCENT,
    workers,
    posts: places.map((place) => ({
      machine: machineById(tree, place || undefined),
      sent: place !== machine,
      rows: workers.filter((r) => (r.project.machine ?? "") === place),
    })),
  };
}

/** nebula's own orchestrators, then each group's and each task's. */
export function buildTeams(tree: Tree, rows: Row[]): Team[] {
  const own = tree.agents
    .filter((a) => a.role === "orchestrator" && !tree.groups.some((g) => g.orchestrator === a.id))
    .sort((a, b) => a.id.localeCompare(b.id))
    .map((leader): Team => ({ id: leader.id, name: leader.name, leader, machine: machineById(tree, leader.machine), color: ACCENT, workers: [], posts: [] }));
  const groups = [...tree.groups].sort((a, b) => Number(a.kind === "task") - Number(b.kind === "task"));
  return [...own, ...groups.map((g) => buildTeam(tree, g, rows))];
}

/** The team a session is part of: the one it leads, else works for. */
export function teamIdOf(tree: Tree, rows: Row[], agentId: string | null | undefined): string | null {
  if (!agentId) return null;
  return rows.find((r) => r.agent.id === agentId)?.team?.id ?? groupOfOrchestrator(tree, agentId)?.id ?? null;
}

// -- finding things --

export interface Hit {
  kind: "agent" | "worktree" | "project" | "group";
  id: string;
  label: string;
  /** Where it is, or what it is. */
  sub: string;
  agent?: Agent;
}

interface Found {
  /** Best first: what Enter opens, and what ↓ and ↑ walk. */
  hits: Hit[];
  /** The cards with a match, holding only what matches. */
  cards: ProjectCard[];
  rows: Row[];
  /** Teams whose name matches, or that have a worker or leader that does. */
  teams: Set<string>;
}

/** Everything with all of the words in it: a session's name, branch, project
 * and task all count. Looks past the filter. */
export function find(cards: ProjectCard[], teams: Team[], query: string): Found {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const has = (...hay: (string | undefined)[]) => {
    const text = hay.filter(Boolean).join(" ").toLowerCase();
    return words.every((w) => text.includes(w));
  };
  const ranked: (Hit & { rank: number; at: number })[] = [];
  const rowsFound: Row[] = [];
  const cardsFound: ProjectCard[] = [];
  const teamsFound = new Set<string>();
  for (const card of cards) {
    const names = card.projects.map((p) => p.name).join(" ");
    const whole = has(names, ...card.labels);
    if (whole) ranked.push({ kind: "project", id: card.id, label: card.name, sub: "project", rank: 5, at: card.last });
    const rows = card.rows.filter((r) => has(r.agent.name, names, branchName(r.worktree), r.team?.name, r.machine?.name));
    for (const r of rows) ranked.push({ kind: "agent", id: r.agent.id, label: r.agent.name, sub: `${card.name} · ${branchName(r.worktree)}${r.machine ? ` on ${r.machine.name}` : ""}`, agent: r.agent, rank: HEAT_RANK[r.heat], at: r.agent.status_changed_at });
    const spares = card.spares.filter((s) => has(branchName(s.worktree), names));
    for (const s of spares) ranked.push({ kind: "worktree", id: s.worktree.id, label: branchName(s.worktree), sub: `${card.name} · branch`, rank: 4.5, at: 0 });
    if (!whole && rows.length === 0 && spares.length === 0) continue;
    rowsFound.push(...rows);
    // A project found by its name shows as it always does.
    cardsFound.push(whole ? card : { ...card, rows, spares });
  }
  const found = new Set(rowsFound.map((r) => r.agent.id));
  for (const t of teams) {
    const named = has(t.name, t.leader?.name, t.group ? (t.group.kind === "task" ? "task orchestrator" : "group orchestrator") : "orchestrator");
    if (named) {
      ranked.push(
        t.group
          ? { kind: "group", id: t.id, label: t.name, sub: t.group.kind === "task" ? "task orchestrator" : "group", rank: t.leader ? Math.min(4.8, HEAT_RANK[heatOf(t.leader)] + 0.5) : 4.8, at: t.leader?.status_changed_at ?? 0 }
          : { kind: "agent", id: t.id, label: t.name, sub: "orchestrator", agent: t.leader ?? undefined, rank: 4.8, at: t.leader?.status_changed_at ?? 0 },
      );
    }
    if (named || t.workers.some((r) => found.has(r.agent.id)) || (t.leader && found.has(t.leader.id))) teamsFound.add(t.id);
  }
  const starts = (h: Hit) => Number(!h.label.toLowerCase().startsWith(words[0] ?? ""));
  ranked.sort((a, b) => starts(a) - starts(b) || a.rank - b.rank || b.at - a.at);
  return { hits: ranked, cards: cardsFound, rows: rowsFound, teams: teamsFound };
}
