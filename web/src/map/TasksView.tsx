import type { ReactNode } from "react";
import { machineById, type Group, type Tree } from "../api";
import { Dot, GroupIcon, HEAT_LOOK, MachineIcon, menuOn, orchestratorState, PlusIcon, type OpenMenu, type Place, type Selection } from "./parts";
import { useHover } from "./Rail";
import { SentIcon } from "./SessionRow";
import { branchName, stateOf, type Row } from "./rows";

/** As many columns as fit, and one where not even one does. */
const COLUMNS = "grid grid-cols-[repeat(auto-fill,minmax(min(100%,240px),1fr))] gap-3";

/** A group's workers; the session that leads it isn't one. */
const workersOf = (rows: Row[], group: Group) => rows.filter((r) => r.team?.id === group.id && !r.leads);

/** Done: just now, or read since. */
const finished = (r: Row) => r.heat === "done" || (r.heat === "idle" && r.agent.status === "finished");

/** The map arranged by task: a lane for each, with its workers by project. */
export function TasksView({
  tree,
  rows,
  all,
  filtering,
  now,
  selection,
  onSelect,
  onNew,
  onMenu,
  onHover,
}: {
  tree: Tree;
  /** The sessions that pass the filter and the search. */
  rows: Row[];
  /** Every session, unfiltered: a lane's progress counts these. */
  all: Row[];
  /** Something is filtered out: lanes with nothing left step back. */
  filtering: boolean;
  now: number;
  selection: Selection;
  onSelect: (sel: Selection) => void;
  /** `task`: a session for that task, as one of its workers. */
  onNew: (place: Place & { task?: string }) => void;
  onMenu: OpenMenu;
  onHover: (agentId: string | null) => void;
}) {
  const lanes = tree.groups
    .map((group) => ({ group, workers: workersOf(all, group), shown: workersOf(rows, group) }))
    .filter((l) => l.group.kind === "task" || l.workers.length > 0);
  const visible = filtering ? lanes.filter((l) => l.shown.length > 0) : lanes;
  const others = rows.filter((r) => !r.team && r.heat !== "idle");
  const loose = others.filter((r) => !r.agent.led_by);
  // Theirs is another machine's task: it has no lane here, only its name.
  const away = new Map<string, Row[]>();
  for (const row of others) {
    const by = row.agent.led_by;
    if (!by) continue;
    const name = `${by.task}, on ${by.machine}`;
    away.set(name, [...(away.get(name) ?? []), row]);
  }

  const card = (row: Row, withProject = false) => (
    <Card
      key={row.agent.id}
      row={row}
      withProject={withProject}
      now={now}
      selected={selection?.kind === "agent" && selection.id === row.agent.id}
      onSelect={onSelect}
      onMenu={onMenu}
      onHover={onHover}
    />
  );

  return (
    <div className="min-w-0 divide-y divide-line">
      {lanes.length === 0 && (
        <p className="py-5 text-sm text-muted">
          No tasks yet. A task is one piece of work with an orchestrator that plans it and starts sessions for its parts. New → Task orchestrator starts one.
        </p>
      )}
      {visible.map(({ group, workers, shown }) => (
        <section key={group.id} className="grid grid-cols-[minmax(0,1fr)] gap-4 py-5 @3xl:grid-cols-[210px_minmax(0,1fr)] @3xl:gap-6">
          <TaskHead
            tree={tree}
            group={group}
            workers={workers}
            selected={selection?.kind === "group" && selection.id === group.id}
            onSelect={onSelect}
          />
          <div className="min-w-0 space-y-3">
            {shown.length > 0 && (
              <div className={COLUMNS}>
                {byProject(shown).map((rows) => (
                  <div key={rows[0].project.id} className="min-w-0 space-y-2">
                    <h3 className="truncate text-xs font-medium text-muted" title={rows[0].project.name}>
                      {rows[0].project.name}
                    </h3>
                    {rows.map((row) => card(row))}
                  </div>
                ))}
              </div>
            )}
            {group.kind === "task" && !filtering && !onlyRemote(group) && (
              <button
                type="button"
                onClick={() => onNew({ task: group.id, project: group.projects.length === 1 ? group.projects[0] : undefined })}
                className="flex items-center gap-1.5 rounded-xl border border-dashed border-line px-3 py-2 text-[13px] text-muted hover:border-accent hover:text-text"
              >
                <PlusIcon className="size-3.5" />
                Add a worker
              </button>
            )}
          </div>
        </section>
      ))}
      {filtering && visible.length === 0 && others.length === 0 && (
        <p className="py-5 text-sm text-muted">No tasks, and no sessions with anything going on, in what the filter shows.</p>
      )}
      {[...away].map(([name, led]) => (
        <section key={name} className="space-y-3 py-5">
          <h2 className="text-sm font-semibold break-words">{name}</h2>
          <div className={COLUMNS}>{led.map((row) => card(row, true))}</div>
        </section>
      ))}
      {loose.length > 0 && (
        <section className="space-y-3 py-5">
          <h2 className="text-sm font-semibold">Not part of a task</h2>
          <div className={COLUMNS}>{loose.map((row) => card(row, true))}</div>
        </section>
      )}
    </div>
  );
}

/** Its workers on other machines are started by its orchestrator alone. */
const onlyRemote = (group: Group) => group.projects.length === 0 && (group.remote ?? []).length > 0;

/** Rows by project, in the order each project's first session was made. The
 * same repo on two machines is one project here, as on the map. */
function byProject(rows: Row[]): Row[][] {
  const out = new Map<string, Row[]>();
  for (const row of rows) {
    const id = row.project.repo ?? row.project.id;
    const list = out.get(id);
    if (list) list.push(row);
    else out.set(id, [row]);
  }
  return [...out.values()];
}

/** A lane's left side: the task, who leads it, and how far along it is. */
function TaskHead({
  tree,
  group,
  workers,
  selected,
  onSelect,
}: {
  tree: Tree;
  group: Group;
  /** All of them, whatever is filtered out. */
  workers: Row[];
  selected: boolean;
  onSelect: (sel: Selection) => void;
}) {
  const leader = tree.agents.find((a) => a.id === group.orchestrator) ?? null;
  const machine = machineById(tree, group.machine);
  const state = orchestratorState(leader);
  let led: ReactNode = "No leader";
  if (leader && group.lead) led = `Led by ${leader.name}`;
  else if (leader)
    led = (
      <>
        Orchestrator <span className={state.className}>{state.text}</span>
      </>
    );
  return (
    <div className="min-w-0 space-y-2">
      <h2 className="flex min-w-0 items-center gap-2">
        <span className="flex shrink-0 text-accent" style={group.color ? { color: group.color } : undefined}>
          <GroupIcon />
        </span>
        <button
          type="button"
          onClick={() => onSelect({ kind: "group", id: group.id })}
          title={group.name}
          aria-current={selected || undefined}
          className={`min-w-0 truncate rounded text-left text-sm font-semibold hover:text-accent ${selected ? "text-accent" : ""}`}
        >
          {group.name}
        </button>
      </h2>
      <p className="text-[13px] break-words text-muted">
        {led}
        {machine && ` on ${machine.name}`}
      </p>
      {workers.length > 0 && (
        <div className="flex h-1.5 gap-0.5 overflow-hidden rounded-full" aria-hidden>
          {workers.map((w) => (
            <span key={w.agent.id} className={`min-w-0 flex-1 ${HEAT_LOOK[w.heat].dot}`} />
          ))}
        </div>
      )}
      <p className="text-[13px] text-muted">
        {workers.length > 0 ? `${workers.filter(finished).length} of ${workers.length} finished` : "No workers yet"}
      </p>
    </div>
  );
}

/** A session: how it's doing, its branch, and where it runs. */
function Card({
  row,
  withProject,
  now,
  selected,
  onSelect,
  onMenu,
  onHover,
}: {
  row: Row;
  /** Says its project too: nothing around it does. */
  withProject: boolean;
  now: number;
  selected: boolean;
  onSelect: (sel: Selection) => void;
  onMenu: OpenMenu;
  onHover: (agentId: string | null) => void;
}) {
  const { agent, worktree, project, machine, sent, shared, sharedWithBranches } = row;
  const hover = useHover(agent.id, onHover);
  const state = stateOf(agent, now);
  return (
    <button
      type="button"
      {...hover}
      onClick={() => onSelect({ kind: "agent", id: agent.id })}
      onContextMenu={menuOn(onMenu, "agent", agent.id)}
      aria-current={selected || undefined}
      className={`block w-full min-w-0 space-y-1 rounded-xl border bg-surface p-3 text-left hover:bg-surface-2 ${
        row.heat === "needs" ? "border-red/60" : "border-line"
      } ${selected ? "ring-2 ring-accent" : ""}`}
    >
      <span className="flex items-center gap-2">
        <Dot agent={agent} />
        <span className="min-w-0 truncate text-sm font-medium" title={agent.name}>
          {agent.name}
        </span>
      </span>
      {withProject && <span className="block truncate text-[13px] text-muted">{project.name}</span>}
      <span className={`block truncate text-[13px] ${state.className}`} title={state.title}>
        {state.text}
      </span>
      <span className="block truncate font-mono text-xs text-muted" title={worktree.branch}>
        {branchName(worktree)}
      </span>
      {(sent || machine) && (
        <span className="flex items-center gap-1.5 text-[13px] text-muted">
          {sent ? <SentIcon className="size-4 text-text" /> : <MachineIcon className="size-3.5 shrink-0" color={machine?.color} />}
          <span className="min-w-0 truncate">
            {sent ? "Sent to" : "On"} {machine?.name ?? "this machine"}
          </span>
        </span>
      )}
      {shared > 0 && sharedWithBranches && (
        <span className="block text-[13px] text-amber">
          Shares {shared} {shared === 1 ? "file" : "files"} with another branch
        </span>
      )}
    </button>
  );
}
