export type Status =
  | "fresh"
  | "running"
  | "finished"
  | "needs_feedback"
  | "terminated"
  | "disconnected";

export interface Project {
  id: string;
  /** The linked machine it's on; none: this one. */
  machine?: string;
  name: string;
  path: string;
  /** Its sessions never notify. */
  muted: boolean;
  /** Its GitHub repo, `host/owner/name`: the same repo checked out on
   * another machine has the same one. Absent from an older server. */
  repo?: string | null;
}

/** Whether you're at your PC, as its keyboard, mouse and lock screen tell. */
export type Desk = "here" | "away" | "unknown";

export interface Prefs {
  quiet_at_desk: boolean;
  away_after_mins: number;
  muted_projects: string[];
  speak_at_desk: boolean;
  speak_replies: boolean;
}

export interface PrefsView extends Prefs {
  desk: Desk;
}

export interface Me {
  id: string;
  name: string;
  /** This PC's Tailscale address, while Tailscale is up. */
  tailnet_url: string | null;
  /** This machine, as one linking to it sees it. */
  machine?: { name: string; instance: string; fingerprint: string };
}

/** Another machine running nebula-remote, found on the LAN (mDNS) or the
 * tailnet. Finding it grants nothing: linking takes a code from it. */
export interface Nearby {
  instance: string;
  name: string;
  /** What to link it by. */
  url: string;
  via: "lan" | "tailnet";
  /** What it says its fingerprint is. */
  fingerprint: string;
  /** Its machine id here, when it's linked already. */
  linked: string | null;
}

/** A pairing code made from the page, for another machine to link this one. */
export interface PairingCode {
  code: string;
  expires_at: number;
  /** Where this machine is reached. */
  urls: string[];
}

/** A machine that was linked to this one, and which of this machine's
 * projects its orchestrators may start workers in. */
export interface LinkedMachine {
  /** Its device id here, as `nebula-remote machines` lists it. */
  id: string;
  name: string;
  linked_at: number;
  projects: { id: string; name: string; open: boolean }[];
}

/** Another machine's nebula-remote, linked to this one: its sessions are in
 * the tree too, each item tagged with its id. */
export interface Machine {
  id: string;
  name: string;
  url: string;
  /** Its sessions are coming through. */
  online: boolean;
  /** nebula runs there. */
  connected: boolean;
  error: string | null;
  /** Its certificate's fingerprint: what `nebula-remote pair` prints there. */
  fingerprint: string;
  /** This machine's device id there, for `nebula-remote revoke`. */
  device_id: string;
  linked_at: number;
  /** Its notifications are sent to this machine's phones too. */
  relay: boolean;
  /** Its nebula-remote is new enough for that. */
  can_relay: boolean;
  /** Shared rule sets are kept the same there and here; an older server
   * doesn't say. */
  rules?: boolean;
  /** Why the last try at that failed. */
  rules_error?: string | null;
  /** Its projects this machine's orchestrators may start workers in, set on
   * it. Null: it doesn't say, being older or not reached yet. */
  open_projects: string[] | null;
  /** What its projects are outlined in; an older server doesn't say. */
  color?: string;
}

export interface FileDiff {
  path: string;
  old_path: string | null;
  status: "added" | "modified" | "deleted" | "renamed" | "untracked";
  added: number;
  removed: number;
  binary: boolean;
  /** Hunks, from the first `@@`. */
  patch: string;
  truncated: boolean;
  /** The file's bytes on disk, hashed; empty when it's gone. */
  hash: string;
}

export interface Changes {
  /** What the files are compared with: HEAD, or the branch's base. */
  base: string;
  /** The commit compared with, to read a file's earlier version from; empty when there's none. */
  from: string;
  commits: { sha: string; subject: string; at: number }[];
  files: FileDiff[];
  /** What these changes hold, hashed; a worktree's only. */
  fingerprint?: string;
}

/** Claude's explanation of a worktree's changes, with Mermaid diagrams. */
export interface Diagram {
  state: "running" | "done" | "failed";
  /** The changes it was drawn from: see Changes.fingerprint. */
  fingerprint: string;
  started_at: number;
  finished_at: number | null;
  /** A summary, and ```mermaid blocks under headings. */
  markdown: string | null;
  error: string | null;
}

export interface PullRequest {
  number: number;
  title: string;
  url: string;
  state: "open" | "draft" | "merged" | "closed";
  base: string;
  review: "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | null;
  checks: { passed: number; failed: number; pending: number };
}

/** A pull request open on a project's GitHub repo. */
export interface OpenPr {
  number: number;
  title: string;
  url: string;
  author: string;
  state: PullRequest["state"];
  /** The branch its worktree is checked out on (a fork's carries the fork's owner). */
  head: string;
  base: string;
  /** RFC 3339. */
  created_at: string;
  updated_at: string;
  additions: number;
  deletions: number;
  changed_files: number;
  checks: "passing" | "failing" | "pending" | null;
  review: PullRequest["review"];
  /** Your review is still asked for: by name, or through a team you're in. */
  requested: "you" | "team" | null;
  /** Your latest review on it. */
  reviewed: "APPROVED" | "CHANGES_REQUESTED" | "COMMENTED" | "DISMISSED" | "PENDING" | null;
  /** You opened it. */
  mine: boolean;
}

export interface PrList {
  /** Your GitHub login. */
  viewer: string;
  /** Open in all; the list holds the most recently active 100. */
  total: number;
  prs: OpenPr[];
}

export interface PrDetail extends OpenPr {
  /** Markdown. */
  body: string;
  /** Oldest first; `at` is RFC 3339. */
  commits: { sha: string; subject: string; at: string }[];
  commit_count: number;
}

/** An open issue on a project's GitHub repo. */
export interface Issue {
  number: number;
  title: string;
  url: string;
  author: string;
  /** Markdown. */
  body: string;
  /** RFC 3339. */
  created_at: string;
  updated_at: string;
  /** `color` is hex, without the `#`. */
  labels: { name: string; color: string }[];
  assignees: string[];
  comments: number;
  /** Assigned to you. */
  assigned: boolean;
  /** You opened it. */
  mine: boolean;
}

export interface IssueList {
  /** Your GitHub login. */
  viewer: string;
  /** Open in all; the list holds the newest 100. */
  total: number;
  /** Newest first. */
  issues: Issue[];
}

export interface IssueDetail extends Issue {
  state: "open" | "closed";
  /** Its comments, oldest first; `at` is RFC 3339. */
  thread: { author: string; at: string; body: string }[];
}

export interface Harness {
  id: string;
  label: string;
  models: string[];
  default_model: string | null;
  efforts: string[];
  default_effort: string | null;
}

/** The effort level a session is on, and those it can be switched to. */
export interface Effort {
  /** Fastest first; empty when it can't be switched. */
  levels: string[];
  /** Null: not known, or its CLI's own default. */
  level: string | null;
}

export interface Preset {
  name: string;
  harness: string;
  model: string | null;
  effort: string | null;
  skip_task: boolean;
}

export interface LaunchOptions {
  harnesses: Harness[];
  default_harness: string;
  presets: Preset[];
  base_branch: string | null;
}

export interface WorktreeCheck {
  processes: { pid: number; name: string }[];
  process_error: string | null;
  changes: number;
  newest_change_ms: number | null;
  ahead: number;
  base: string | null;
  detached: boolean;
  git_error: string | null;
}

export interface Worktree {
  id: string;
  /** The linked machine it's on; none: this one. */
  machine?: string;
  project_id: string;
  branch: string;
  is_main: boolean;
  /** Its color on the map, `#rrggbb`: worktrees that belong together share one. */
  color: string | null;
}

/** A terminal nebula keeps open in a checkout: a shell, or the RUN TERMINAL. */
export interface Shell {
  id: string;
  /** The linked machine it's on; none: this one. */
  machine?: string;
  worktree_id: string;
  name: string;
  /** Whether its shell is running; opening it starts one that isn't. */
  alive: boolean;
  /** Set on the worktree's RUN TERMINAL: the command it runs. */
  run_command: string | null;
}

export interface Agent {
  id: string;
  /** The linked machine it's on; none: this one. */
  machine?: string;
  worktree_id: string;
  name: string;
  status: Status;
  unseen: boolean;
  status_changed_at: number;
  kind: string;
  model: string | null;
  alive: boolean;
  /** What it has running in the background, whatever its status. A linked
   * machine on an older version doesn't say. */
  background?: BackgroundWork[];
  last_prompt: string | null;
  /** Epoch ms the last prompt was sent: when the current turn began. */
  prompt_at: number | null;
  /** How long that turn is likely to take, judged from how long similar
   * prompts took in this project. Null until sized. */
  estimate: Size | null;
  /** An orchestrator coordinates other sessions; a worker does the work. */
  role: "worker" | "orchestrator";
  /** The GitHub issue it was started for. */
  issue_url: string | null;
  /** The linked machine whose task orchestrator started and leads it. */
  led_by?: { machine: string; task: string } | null;
}

/** Projects treated as one, with an orchestrator of their own that plans a
 * feature across them and coordinates the sessions building each part. Or,
 * as a "task", an orchestrator for one piece of work: as many as you like,
 * in any project or a few, sharing projects, with no frame on the map. */
export interface Group {
  id: string;
  /** The linked machine it's on; none: this one. */
  machine?: string;
  kind: "group" | "task";
  name: string;
  /** A task's color: its workers' worktrees get it. */
  color: string | null;
  /** What a task was started for. */
  brief: string | null;
  /** Its projects, in the order they joined. A task with none: any project. */
  projects: string[];
  /** Its orchestrator session, while there is one. */
  orchestrator: string | null;
  /** The project that is the orchestrator's folder: drawn as part of the group. */
  orchestrator_project: string | null;
  /** The sessions its orchestrator coordinates, oldest first: a task's may
   * be on linked machines. */
  workers: string[];
  /** A task's projects on machines linked to the one it's on. */
  remote?: RemoteProject[];
  /** Its `orchestrator` is an ordinary session that leads the task from its
   * own project. An older server doesn't say. */
  lead?: boolean;
}

/** The task an ordinary session leads, if it does. */
export const taskLedBy = (tree: Tree, agentId: string) => tree.groups.find((g) => g.lead && g.orchestrator === agentId);

export interface RemoteProject {
  /** The machine's id, on the machine the task is on. */
  machine: string;
  project: string;
  /** The project's name when it was picked. */
  name: string;
}

/** Whether a task's orchestrator on this machine may start workers in a
 * linked machine's project right now. */
export function openHere(tree: Tree, p: Project) {
  const machine = machineById(tree, p.machine);
  return Boolean(machine?.online && machine.open_projects?.includes(p.id));
}

/** The names of the projects a group or task works in, other machines' too. */
export function groupProjects(tree: Tree, group: Group) {
  const names = group.projects.map((id) => tree.projects.find((p) => p.id === id)?.name).filter((n): n is string => Boolean(n));
  const there = (group.remote ?? []).map((r) => {
    const machine = group.machine ? undefined : machineById(tree, r.machine);
    return machine ? `${r.name} on ${machine.name}` : r.name;
  });
  return [...names, ...there];
}

/** Something to do or remember in a project, kept as a task item. */
export interface Note {
  id: string;
  /** Plain text, as typed. */
  text: string;
  done: boolean;
  created_at: number;
  /** When its text last changed: an edit sends the one it was made on. */
  updated_at: number;
  /** Sessions started from it, oldest first. */
  sessions: string[];
}

export interface Notes {
  /** Oldest first. */
  notes: Note[];
  version: number;
}

/** Something every change to a project must meet, checked by its agents. */
export interface Rule {
  /** `r1`, `r2`…, or `sr1`… for a shared one: what an agent's report names it by. */
  id: string;
  /** Plain text, as typed. */
  text: string;
  /** Off: kept, but agents aren't held to it. */
  enabled: boolean;
  created_at: number;
  /** When its text last changed: an edit sends the one it was made on. */
  updated_at: number;
}

/** Whether Claude Code's settings run the hooks that hold agents to the rules. */
export interface RuleHooks {
  installed: boolean;
  /** The settings file, `~` for home. */
  settings: string;
  error: string | null;
}

/** Rules written once and held to in every project that uses the set. */
export interface SharedRules {
  id: string;
  name: string;
  rules: Rule[];
  /** The projects that use it, by id: some may be gone from nebula. */
  projects: string[];
}

export interface Rules {
  /** Its own, in the order they were added. */
  rules: Rule[];
  /** The shared sets it uses, by id; none: left out. */
  sets?: string[];
  /** Every shared set on its machine; an older nebula-remote has none. */
  shared?: SharedRules[];
  version: number;
  hooks: RuleHooks;
}

/** What an agent found checking its work against one rule. */
export interface RuleCheck {
  id: string;
  /** The rule's text when it was checked. */
  rule: string;
  verdict: "pass" | "fail" | "na";
  note: string;
}

/** A session's rules report, on its outcome card. */
export interface RulesOutcome {
  /** checked: a report covers the code as the session left it. unchecked:
   * it changed code and stopped without one; results are an earlier report's. */
  state: "checked" | "unchecked";
  results: RuleCheck[];
  reported_at: number | null;
}

/** A session archived in nebula: off the map, kept to restore or delete. */
export interface ArchivedAgent {
  id: string;
  /** The linked machine it's on; none: this one. */
  machine?: string;
  worktree_id: string;
  name: string;
  /** Epoch ms; 0 when nebula didn't record it. */
  archived_at: number;
  kind: string;
  last_prompt: string | null;
}

export interface Tree {
  connected: boolean;
  /** Other machines linked to this one. */
  machines?: Machine[];
  projects: Project[];
  worktrees: Worktree[];
  agents: Agent[];
  /** The shells nebula keeps open in checkouts, in nebula's order. */
  terminals?: Shell[];
  /** Newest first. */
  archived: ArchivedAgent[];
  groups: Group[];
  /** Pairs of live checkouts in one project that change the same files. */
  overlaps: Overlap[];
  /** Branches whose base changed some of their files since they left it. */
  base_moved: BaseMoved[];
}

export interface Lines {
  added: number;
  removed: number;
}

/** A file both sides change, and how much each changes it. */
export interface SharedFile {
  path: string;
  a: Lines;
  b: Lines;
}

export interface OverlapSide {
  worktree_id: string;
  branch: string;
  is_main: boolean;
}

/** Two checkouts of one project changing the same files: one of them pays
 * at merge time. */
export interface Overlap {
  project_id: string;
  a: OverlapSide;
  b: OverlapSide;
  /** The first 50. */
  files: SharedFile[];
  /** How many they share in all. */
  count: number;
}

/** What the base (`origin/main`) changed since a branch left it, among the
 * files the branch changes too: `a` is the branch's side, `b` the base's. */
export interface BaseMoved {
  project_id: string;
  worktree_id: string;
  branch: string;
  base: string;
  files: SharedFile[];
  count: number;
}

/** Starts a message nebula-remote typed into a group's orchestrator. */
export const GROUP_TAG = "[group]";

export type ToolState = "pending" | "ok" | "error";

export interface Question {
  question: string;
  header: string;
  multi_select: boolean;
  options: { label: string; description: string }[];
  /** What was picked or typed, once answered; several picks comma-joined. */
  answer: string | null;
}

export type Item =
  | { kind: "user"; text: string; at: string | null }
  | { kind: "assistant"; text: string; at: string | null }
  | { kind: "system"; text: string; at: string | null }
  | { kind: "tool"; id: string; name: string; summary: string; state: ToolState; at: string | null }
  | { kind: "question"; id: string; questions: Question[]; answered: boolean; at: string | null };

export type Transcript =
  | { kind: "chat"; items: Item[]; truncated: boolean }
  | { kind: "text"; text: string };

export interface DialogOption {
  label: string;
  detail: string;
  /** Takes typed text. In a pick-several question its label is the text typed so far, once ticked. */
  free_text: boolean;
  /** In a pick-several question, whether the box is ticked; null for its action rows (Submit, Next). */
  checked: boolean | null;
}

/** A select dialog open on the session's terminal: a permission prompt or a question. */
export interface Dialog {
  prompt: string[];
  options: DialogOption[];
  selected: number;
  /** A pick-several question: picking toggles a checkbox, and an action row moves on. */
  multi: boolean;
}

export interface Screen {
  alive: boolean;
  lines: string[];
  dialog: Dialog | null;
}

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

/**
 * An API path with every value put into it escaped, so that no id can change
 * which endpoint a request reaches: apiPath`/api/agents/${id}/archive`. A `/`,
 * `?`, `#` or `%` in a value is escaped, and a value that's empty, `.` or `..`
 * (which a URL drops or resolves away) throws. A query goes on after, its
 * values escaped with encodeURIComponent.
 */
export function apiPath(parts: TemplateStringsArray, ...values: (string | number)[]): string {
  let path = parts[0];
  values.forEach((value, i) => {
    const text = String(value);
    if (text === "" || text === "." || text === "..") throw new Error(`Not a valid id: ${JSON.stringify(text)}`);
    path += encodeURIComponent(text) + parts[i + 1];
  });
  return path;
}

export async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<T> {
  const res = await fetch(path, {
    method: init?.method ?? (init?.body === undefined ? "GET" : "POST"),
    headers: init?.body === undefined ? undefined : { "content-type": "application/json" },
    body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    credentials: "same-origin",
  });
  if (!res.ok) throw new ApiError(res.status, (await res.text()) || res.statusText);
  const type = res.headers.get("content-type") ?? "";
  return (type.includes("application/json") ? res.json() : undefined) as Promise<T>;
}

/** Where a session lives, for labels: its project's name says which
 * linked machine it's on, when it's on one. */
export function placeOf(tree: Tree, agent: Agent) {
  const worktree = tree.worktrees.find((w) => w.id === agent.worktree_id);
  const project = tree.projects.find((p) => p.id === worktree?.project_id);
  const machine = machineById(tree, project?.machine);
  return {
    projectId: project?.id,
    project: machine ? `${project?.name ?? ""} on ${machine.name}` : (project?.name ?? ""),
    machine,
    muted: project?.muted ?? false,
    branch: worktree?.branch ?? "",
    isMain: worktree?.is_main ?? false,
  };
}

/** Projects, most recently active first. */
export function projectsByActivity(tree: Tree) {
  const last = new Map<string, number>();
  for (const a of tree.agents) {
    const project = tree.worktrees.find((w) => w.id === a.worktree_id)?.project_id;
    if (project) last.set(project, Math.max(last.get(project) ?? 0, a.status_changed_at));
  }
  return [...tree.projects].sort((a, b) => (last.get(b.id) ?? 0) - (last.get(a.id) ?? 0) || a.name.localeCompare(b.name));
}

/** Mutes or unmutes a project's notifications, on the machine it's on. */
export async function setProjectMuted(id: string, muted: boolean, machine?: string) {
  const path = `/api/prefs${onMachine(machine)}`;
  const prefs = await api<PrefsView>(path);
  const others = prefs.muted_projects.filter((p) => p !== id);
  return api<PrefsView>(path, { body: { ...prefs, muted_projects: muted ? [...others, id] : others } });
}

/** `?machine=…` for a request about a linked machine (`&` to add it to a
 * query), else nothing. Requests naming a session, worktree, project or
 * group by id find their machine on their own. */
export function onMachine(machine: string | null | undefined, join: "?" | "&" = "?") {
  return machine ? `${join}machine=${encodeURIComponent(machine)}` : "";
}

/** The linked machine a project is on; undefined: this one. */
export function machineOfProject(tree: Tree | null, projectId: string | undefined) {
  return projectId ? tree?.projects.find((p) => p.id === projectId)?.machine : undefined;
}

/** A linked machine, by its id. */
export function machineById(tree: Tree | null, id: string | undefined) {
  return id ? tree?.machines?.find((m) => m.id === id) : undefined;
}

export function errorText(e: unknown) {
  return e instanceof Error ? e.message : String(e);
}

/** A turn's likely length: under 5 minutes, 5–20, 20–45, or longer. */
export type Size = "quick" | "short" | "medium" | "long";

const SIZES: Record<Size, { guess: string; upTo: number; says: string }> = {
  quick: { guess: "<5m", upTo: 5, says: "under 5 minutes" },
  short: { guess: "~15m", upTo: 20, says: "5 to 20 minutes" },
  medium: { guess: "~30m", upTo: 45, says: "20 to 45 minutes" },
  long: { guess: "1h+", upTo: Infinity, says: "over 45 minutes" },
};

/** Working this long, a session counts as busy for a while. */
const A_WHILE_MIN = 20;

export interface Eta {
  /** How long it has been working on this prompt, e.g. "12m". */
  elapsed: string;
  /** The guess, e.g. "~30m". */
  guess: string;
  /** "12m of ~30m", or "50m · past 45m" once it outruns the guess. */
  text: string;
  over: boolean;
  /** Likely to keep going a while yet: 20 minutes or more all told. */
  long: boolean;
  /** The guess spelled out, for a tooltip. */
  title: string;
}

/** How a working session's turn is going against its estimate; null while
 * it isn't working or hasn't been sized. */
export function etaOf(agent: Pick<Agent, "status" | "prompt_at" | "estimate">, now = Date.now()): Eta | null {
  if (agent.status !== "running" || agent.prompt_at == null || !agent.estimate) return null;
  const size = SIZES[agent.estimate];
  const mins = Math.max(0, (now - agent.prompt_at) / 60_000);
  const elapsed = mins < 1 ? "<1m" : mins < 60 ? `${Math.floor(mins)}m` : `${Math.floor(mins / 60)}h ${Math.floor(mins % 60)}m`;
  const over = mins > size.upTo;
  return {
    elapsed,
    guess: size.guess,
    text: over ? `${elapsed} · past ${size.upTo}m` : `${elapsed} of ${size.guess}`,
    over,
    long: agent.estimate === "medium" || agent.estimate === "long" || mins >= A_WHILE_MIN,
    title: over
      ? `Working ${elapsed}: longer than the ${size.says} guessed`
      : `Likely ${size.says}, going by how long similar prompts took in this project`,
  };
}

export function ago(ms: number, now = Date.now()) {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 45) return "now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h}h`;
  return `${Math.round(h / 24)}d`;
}

/** Something a Claude session has running in the background. */
export interface BackgroundWork {
  kind: "agent" | "shell" | "monitor" | "workflow";
  /** What it's for, or a shell's command. */
  label: string | null;
}

/** "2 agents · 1 shell", and each by name; null with nothing running. */
export function backgroundOf(a: Pick<Agent, "background">): { text: string; title: string } | null {
  const work = a.background ?? [];
  if (work.length === 0) return null;
  const kinds = [...new Set(work.map((w) => w.kind))];
  const text = kinds
    .map((kind) => {
      const n = work.filter((w) => w.kind === kind).length;
      return `${n} ${kind}${n === 1 ? "" : "s"}`;
    })
    .join(" · ");
  return { text, title: ["Running in the background:", ...work.map((w) => `${w.kind}: ${w.label ?? "unnamed"}`)].join("\n") };
}

/** Its turn is over, but it left something working in the background. */
export const inBackground = (a: Pick<Agent, "status" | "background">) =>
  a.status !== "running" && a.status !== "needs_feedback" && (a.background ?? []).length > 0;

/** A shell a Claude session left running in the background. */
export interface BackgroundShell {
  id: string;
  command: string;
  description: string | null;
  started_at: string | null;
}

/** What a background shell printed since `next` was last handed out. */
export interface ShellOutput {
  text: string;
  next: number;
  /** Start over: this is its tail, not what follows what was shown. */
  reset: boolean;
  running: boolean;
}
