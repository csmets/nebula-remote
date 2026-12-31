import { useEffect, useMemo, useState } from "react";
import { ago, api, apiPath, errorText, groupProjects, machineById, openHere, type Agent, type Group, type Project, type RemoteProject, type Tree } from "../api";
import { field, Label } from "../components/form";
import { tint } from "./colors";
import { BackgroundNote, useNow } from "../components/ui";
import { Plus, type Made } from "./Actions";
import { Dot, GroupIcon, HEAT_LOOK, orchestratorState, type Selection } from "./parts";
import { ChatPane } from "./Inspector";
import { buildTeam } from "./cards";
import { heatOf } from "./model";
import { Confirm, Crumb, Menu, PanelHeader, RenameField, Tabs } from "./panel";
import type { Row } from "./rows";
import { TeamBlock } from "./Team";

const primary =
  "flex h-10 w-full items-center justify-center gap-1.5 rounded-lg bg-accent px-3 text-sm font-medium text-white hover:opacity-90 disabled:opacity-50 dark:text-bg";

/** Projects that can't be in a group: an orchestrator's own folder. */
function orchestratorProjects(tree: Tree) {
  const out = new Set<string>();
  for (const g of tree.groups) if (g.orchestrator_project) out.add(g.orchestrator_project);
  for (const a of tree.agents) {
    if (a.role !== "orchestrator") continue;
    const w = tree.worktrees.find((x) => x.id === a.worktree_id);
    if (w) out.add(w.project_id);
  }
  return out;
}

/** Where a project already is, if it's in a group. */
function groupOf(tree: Tree, projectId: string): Group | undefined {
  return tree.groups.find((g) => g.kind !== "task" && g.projects.includes(projectId));
}

/** Projects that could join a group, sorted by name. */
function candidates(tree: Tree) {
  const hidden = orchestratorProjects(tree);
  return tree.projects.filter((p) => !hidden.has(p.id)).sort((a, b) => a.name.localeCompare(b.name));
}

/** Whether one orchestrator can work in all of these. On one machine it runs
 * there; across machines a task's runs here, in the ones the others have
 * opened to it. */
function together(tree: Tree, projects: Project[], task: boolean) {
  const machines = new Set(projects.map((p) => p.machine ?? ""));
  return machines.size <= 1 || (task && projects.every((p) => !p.machine || openHere(tree, p)));
}

/** The group's icon, in a task's own color. */
function Lead({ group }: { group?: Group }) {
  const color = group?.kind === "task" ? group.color : null;
  return (
    <span
      className="grid size-7 shrink-0 place-items-center rounded-lg bg-accent/15 text-accent"
      style={color ? { color, background: tint(color, 18) } : undefined}
    >
      <GroupIcon />
    </span>
  );
}

/** Making a group (a name and the projects a feature spans), or a task
 * orchestrator (a name, what it's for, and the projects it keeps to, if
 * any). */
export function NewGroupPanel({
  tree,
  task = false,
  projects: initial = [],
  lead,
  onCreated,
  onClose,
}: {
  tree: Tree;
  task?: boolean;
  projects?: string[];
  /** The session that leads the task, instead of an orchestrator. */
  lead?: Agent;
  onCreated: (made: Made) => void;
  onClose: () => void;
}) {
  const [name, setName] = useState(lead?.name.slice(0, 60) ?? "");
  const [brief, setBrief] = useState("");
  const [picked, setPicked] = useState<string[]>(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const options = useMemo(() => candidates(tree), [tree]);
  const pickedProjects = options.filter((p) => picked.includes(p.id));
  const machines = [...new Set(pickedProjects.map((p) => p.machine ?? ""))];
  // Across machines, a task's orchestrator runs here.
  const across = machines.length > 1;
  const runsOn = lead ? machineById(tree, lead.machine) : across ? undefined : machineById(tree, machines[0]);
  // A leader stays where it is: from here it reaches linked machines, from
  // one of those only its own projects.
  const reachable = (p: Project) =>
    lead ? (lead.machine ? p.machine === lead.machine : !p.machine || openHere(tree, p)) : together(tree, [...pickedProjects, p], task);
  const closed = task && options.some((p) => p.machine && !openHere(tree, p));

  const toggle = (id: string) => setPicked((p) => (p.includes(id) ? p.filter((x) => x !== id) : [...p, id]));
  const create = async () => {
    setBusy(true);
    setError(null);
    try {
      const split = lead ? !lead.machine : across;
      const here = pickedProjects.filter((p) => !split || !p.machine).map((p) => p.id);
      const remote = split ? pickedProjects.filter((p) => p.machine).map((p) => ({ machine: p.machine, project: p.id })) : [];
      const body = task ? { name, projects: here, remote, kind: "task", brief } : { name, projects: here };
      const made = await api<{ group_id: string; error: string | null }>(lead ? apiPath`/api/agents/${lead.id}/lead` : "/api/groups", { body });
      onCreated({ kind: "group", id: made.group_id, note: made.error ?? undefined });
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const ready = name.trim() !== "" && (task || picked.length > 0);
  return (
    <>
      <PanelHeader
        lead={<Lead />}
        title={lead ? "Lead a task" : task ? "New task orchestrator" : "New group"}
        subtitle={lead ? `Led by “${lead.name}”, from where it is` : task ? "One piece of work, with an orchestrator of its own" : "Projects a feature spans, with an orchestrator of their own"}
        onClose={onClose}
      />
      <form
        className="flex-1 space-y-5 overflow-y-auto px-4 py-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy && ready) create();
        }}
      >
        <Label title="Name">
          <input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder={task ? "Login redirect, Q3 cleanup…" : "Checkout, Billing, Mobile…"}
            className={field}
            maxLength={60}
            autoComplete="off"
            data-1p-ignore
            data-lpignore="true"
          />
        </Label>
        {task && (
          <Label title="What should it do?">
            <textarea
              value={brief}
              onChange={(e) => setBrief(e.target.value)}
              rows={5}
              placeholder={
                lead
                  ? "The task, as you'd tell it. Leave it empty when it's what the session is working on already."
                  : "The task, as you'd tell it. It plans the work, shows you the plan, then starts its workers. Leave it empty to tell it in its chat."
              }
              className={`${field} h-auto py-2`}
            />
          </Label>
        )}
        <div className="space-y-1.5">
          <span className="text-xs font-semibold tracking-wide text-muted uppercase">{task ? "Keep to projects (optional)" : "Projects"}</span>
          <ul className="divide-y divide-line overflow-hidden rounded-lg border border-line">
            {options.map((p) => {
              // Tasks share projects; a group's frame holds a project alone.
              const taken = task ? undefined : groupOf(tree, p.id);
              const machine = machineById(tree, p.machine);
              const elsewhere = !picked.includes(p.id) && !reachable(p);
              return (
                <li key={p.id}>
                  <label className={`flex items-center gap-3 px-3 py-2.5 ${taken || elsewhere ? "opacity-50" : "cursor-pointer hover:bg-surface-2"}`}>
                    <input
                      type="checkbox"
                      disabled={Boolean(taken) || elsewhere}
                      checked={picked.includes(p.id)}
                      onChange={() => toggle(p.id)}
                      className="size-4 accent-(--accent)"
                    />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-medium">
                        {p.name}
                        {machine && <span className="font-normal text-muted"> on {machine.name}</span>}
                      </span>
                      <span className="block truncate font-mono text-xs text-muted">{p.path}</span>
                    </span>
                    {taken && <span className="shrink-0 text-xs text-muted">in {taken.name}</span>}
                    {!taken && elsewhere && (
                      <span className="shrink-0 text-xs text-muted">
                        {task && machine && !openHere(tree, p) ? (machine.online ? "not open to this machine" : "can't be reached") : "another machine"}
                      </span>
                    )}
                  </label>
                </li>
              );
            })}
            {options.length === 0 && <li className="px-3 py-2.5 text-sm text-muted">No projects yet.</li>}
          </ul>
          <span className="block text-xs text-muted">
            {task
              ? picked.length === 0
                ? `None picked: it may work in any project on ${runsOn?.name ?? "this machine"}. Other orchestrators can work in the same projects; it keeps to its own worktrees, which get its color on the map.`
                : "It works only in the projects you pick, in worktrees of its own that get its color on the map. Other orchestrators can work there too."
              : "Each project stays where it is on disk. The group gets its own orchestrator, which can read every project you pick and starts a worker in each to build its part."}
          </span>
          {across && !lead && <span className="block text-xs text-muted">The orchestrator runs on this machine and starts workers on each.</span>}
          {task && runsOn && !lead && <span className="block text-xs text-muted">The orchestrator runs on {runsOn.name}, where its projects are.</span>}
          {closed && (
            <span className="block text-xs text-muted">
              To work across machines, turn the project on on the machine it's on: Settings → Machines → Linked to this one.
            </span>
          )}
        </div>
        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        <button type="submit" disabled={busy || !ready} className={primary}>
          {lead
            ? busy
              ? "Telling the session…"
              : "Let it lead"
            : task
            ? busy
              ? "Starting the task orchestrator…"
              : "Start the task orchestrator"
            : busy
              ? "Making the group and starting its orchestrator…"
              : picked.length < 2
                ? "Make the group"
                : `Group ${picked.length} projects`}
        </button>
      </form>
    </>
  );
}

/** A group up close: its orchestrator to talk to, and the projects and
 * workers it coordinates. */
export function GroupPanel({
  tree,
  rows,
  group,
  onSelect,
  onClose,
}: {
  tree: Tree;
  /** Every session: `buildRows(tree)`. */
  rows: Row[];
  group: Group;
  onSelect: (sel: Selection) => void;
  onClose: () => void;
}) {
  const now = useNow(15_000);
  const [tab, setTab] = useState<"orchestrator" | "projects">("orchestrator");
  const team = useMemo(() => buildTeam(tree, group, rows), [tree, group, rows]);
  const [renaming, setRenaming] = useState(false);
  const [asking, setAsking] = useState<"delete" | "restart" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const orchestrator = tree.agents.find((a) => a.id === group.orchestrator) ?? null;
  const members = group.projects.map((id) => tree.projects.find((p) => p.id === id)).filter((p): p is Project => Boolean(p));
  const state = orchestratorState(orchestrator);
  const task = group.kind === "task";
  const noun = task ? "task" : "group";
  /** An ordinary session leads it: not the task's to restart or stop. */
  const led = Boolean(group.lead);
  // Its workers on another machine are started by its orchestrator alone.
  const onlyRemote = group.projects.length === 0 && (group.remote ?? []).length > 0;
  // A session of the task's own: one of its workers, in its color.
  const newSession = () => onSelect({ kind: "new", task: group.id, project: group.projects.length === 1 ? group.projects[0] : undefined });

  // Looking at its answer reads it, as it would in nebula.
  useEffect(() => {
    if (tab === "orchestrator" && orchestrator?.unseen) api(apiPath`/api/agents/${orchestrator.id}/seen`, { method: "POST" }).catch(() => {});
  }, [tab, orchestrator?.unseen, orchestrator?.id]);

  return (
    <>
      <PanelHeader
        lead={<Lead group={group} />}
        title={
          renaming ? (
            <RenameField initial={group.name} onSave={(name) => api(apiPath`/api/groups/${group.id}`, { body: { name } })} onDone={() => setRenaming(false)} />
          ) : (
            group.name
          )
        }
        subtitle={
          renaming ? undefined : (
            <span>
              {groupProjects(tree, group).join(" + ") || (task ? "any project" : "no projects")} ·{" "}
              <span className={state.className}>{led ? (orchestrator ? `leader ${state.text}` : "no leader") : `orchestrator ${state.text}`}</span>
            </span>
          )
        }
        actions={
          <>
            {task && !onlyRemote && (
              <button
                onClick={newSession}
                className="flex h-8 shrink-0 items-center gap-1 rounded-lg px-2 text-sm font-medium text-muted hover:bg-surface-2 hover:text-text"
                title="A session for this task: one of its workers, in its color (N)"
              >
                <Plus className="size-3.5" /> Session
              </button>
            )}
            <Menu
              label={task ? "Task actions" : "Group actions"}
              items={[
                task && !onlyRemote && { label: "New session", keys: "N", hint: "One of its workers, in its color", onClick: newSession },
                { label: "Rename…", onClick: () => setRenaming(true) },
                {
                  label: task ? "Workers and projects" : "Projects and workers",
                  hint: task ? "Its workers, and where it may work" : "Add or remove projects",
                  onClick: () => setTab("projects"),
                },
                led && orchestrator && {
                  label: "Go to the session leading it",
                  hint: "An ordinary session, in its own project",
                  onClick: () => onSelect({ kind: "agent", id: orchestrator.id }),
                },
                !led && orchestrator && {
                  label: "Restart orchestrator…",
                  hint: "Its CLI is killed and resumed",
                  onClick: () => setAsking("restart"),
                },
                task
                  ? { label: "End task…", hint: "Its workers and their worktrees stay", danger: true, onClick: () => setAsking("delete") }
                  : { label: "Delete group…", hint: "The projects and their sessions stay", danger: true, onClick: () => setAsking("delete") },
              ]}
            />
          </>
        }
        onClose={onClose}
      />
      {asking === "delete" && (
        <Confirm
          title={task ? `End the task “${group.name}”?` : `Delete the group “${group.name}”?`}
          detail={
            led
              ? "The session leading it stops hearing about the workers, and carries on as it is. The workers, their worktrees and their colors stay too."
              : task
              ? "Its orchestrator stops and leaves nebula. Its workers, their worktrees and their colors stay as they are."
              : "Its orchestrator stops and leaves nebula. The projects, their worktrees and their sessions stay as they are."
          }
          yes={task ? "End task" : "Delete group"}
          onYes={async () => {
            await api(apiPath`/api/groups/${group.id}/delete`, { method: "POST" });
            onClose();
          }}
          onCancel={() => setAsking(null)}
        />
      )}
      {asking === "restart" && orchestrator && (
        <Confirm
          danger={false}
          title="Restart the orchestrator?"
          detail={`Its CLI is killed and started again, resuming the same conversation. It picks up ${noun} changes on a fresh start.`}
          yes="Restart"
          onYes={async () => {
            await api(apiPath`/api/agents/${orchestrator.id}/restart`, { method: "POST" });
            setAsking(null);
          }}
          onCancel={() => setAsking(null)}
        />
      )}
      {error && (
        <button onClick={() => setError(null)} className="border-b border-red/30 bg-red/10 px-4 py-2 text-left text-sm text-red">
          {error}
        </button>
      )}
      <Tabs
        value={tab}
        options={[
          ["orchestrator", led ? "Leader" : "Orchestrator"],
          ["projects", `${task ? "Workers" : "Projects"} · ${group.workers.length} worker${group.workers.length === 1 ? "" : "s"}`],
        ]}
        onChange={setTab}
      />
      {tab === "orchestrator" ? (
        orchestrator ? (
          <>
            {!led && !orchestrator.last_prompt && (task ? <FirstTask /> : <FirstTime members={members} />)}
            <TeamBlock team={team} now={now} onOpen={(id) => onSelect({ kind: "agent", id })} />
            <ChatPane key={orchestrator.id} agent={orchestrator} />
          </>
        ) : (
          <StartOrchestrator group={group} />
        )
      ) : (
        <ProjectsTab tree={tree} group={group} members={members} onSelect={onSelect} onError={setError} />
      )}
    </>
  );
}

/** Before a task orchestrator's first message: what it's for. */
function FirstTask() {
  return (
    <div className="space-y-1.5 border-b border-line bg-accent/[0.06] px-4 py-3 text-sm">
      <div className="font-medium">Describe the task this orchestrator should run.</div>
      <ol className="list-decimal space-y-0.5 pl-5 text-muted">
        <li>It reads the code and plans the work, as one worker or a few.</li>
        <li>It shows you the plan, and waits for your go.</li>
        <li>It starts its workers in worktrees of their own, in its color, and hears when each finishes.</li>
        <li>It keeps them in step, and reports when it's all done.</li>
      </ol>
      <div className="text-xs text-muted">If Claude first asks to trust its folder, answer below.</div>
    </div>
  );
}

/** Before the first message: what the orchestrator is for. */
function FirstTime({ members }: { members: Project[] }) {
  const names = members.map((p) => p.name);
  const spans = names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}` : (names[0] ?? "its projects");
  return (
    <div className="space-y-1.5 border-b border-line bg-accent/[0.06] px-4 py-3 text-sm">
      <div className="font-medium">Describe a feature that spans {spans}.</div>
      <ol className="list-decimal space-y-0.5 pl-5 text-muted">
        <li>It reads the code in each project and writes the contract between them.</li>
        <li>It shows you a task per project, and waits for your go.</li>
        <li>It starts a worker in each, on one branch name, and hears when each finishes.</li>
        <li>It relays changes between them, and reports when it's all done.</li>
      </ol>
      <div className="text-xs text-muted">If Claude first asks to trust its folder, answer below.</div>
    </div>
  );
}

function StartOrchestrator({ group }: { group: Group }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(apiPath`/api/groups/${group.id}/orchestrator`, { method: "POST" });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 px-8 text-center">
      <GroupIcon className="size-10 text-muted" />
      <p className="text-sm text-muted">
        {group.lead
          ? "The session that led this task is archived or gone. Restore it from its branch, or start an orchestrator to take over."
          : group.kind === "task"
          ? "The task has no orchestrator running. Start one to plan the work and coordinate the sessions that do it."
          : "The group has no orchestrator running. Start one to plan a feature across its projects and coordinate the sessions that build it."}
      </p>
      {error && <p className="text-sm text-red">{error}</p>}
      <button onClick={start} disabled={busy} className={`${primary} max-w-60`}>
        {busy ? "Starting…" : "Start the orchestrator"}
      </button>
    </div>
  );
}

function ProjectsTab({
  tree,
  group,
  members,
  onSelect,
  onError,
}: {
  tree: Tree;
  group: Group;
  members: Project[];
  onSelect: (sel: Selection) => void;
  onError: (e: string | null) => void;
}) {
  const now = useNow();
  const [adding, setAdding] = useState("");
  const workers = new Set(group.workers);
  const sessionsIn = (projectId: string) => {
    const worktrees = new Map(tree.worktrees.filter((w) => w.project_id === projectId).map((w) => [w.id, w]));
    return tree.agents
      .filter((a) => worktrees.has(a.worktree_id))
      .sort((a, b) => a.id.localeCompare(b.id))
      .map((a) => ({ agent: a, worktree: worktrees.get(a.worktree_id)! }));
  };
  const task = group.kind === "task";
  const remote = group.remote ?? [];
  const anywhere = task && members.length === 0 && remote.length === 0;
  // Tasks share projects: any not already picked, and for one here the ones
  // other machines opened. A group's frame holds a project alone.
  const addable = candidates(tree).filter((p) =>
    (p.machine ?? "") === (group.machine ?? "")
      ? task
        ? !group.projects.includes(p.id)
        : !groupOf(tree, p.id)
      : task && !group.machine && openHere(tree, p) && !remote.some((r) => r.machine === p.machine && r.project === p.id),
  );
  // A task kept to no projects lists the ones its workers are in.
  const sections = anywhere
    ? candidates(tree).filter((p) => sessionsIn(p.id).some((s) => workers.has(s.agent.id)))
    : members;

  const setProjects = (projects: string[]) => {
    onError(null);
    api(apiPath`/api/groups/${group.id}`, { body: { projects } }).catch((e) => onError(errorText(e)));
  };
  const setRemote = (remote: Pick<RemoteProject, "machine" | "project">[]) => {
    onError(null);
    api(apiPath`/api/groups/${group.id}`, { body: { remote } }).catch((e) => onError(errorText(e)));
  };
  const setWorker = (session: string, track: boolean) => {
    onError(null);
    api(apiPath`/api/groups/${group.id}/workers`, { body: { session, track } }).catch((e) => onError(errorText(e)));
  };

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      {anywhere && (
        <p className="border-b border-line px-4 py-3 text-sm text-muted">
          This task may work in any project on {machineById(tree, group.machine)?.name ?? "this machine"}.{" "}
          {sections.length === 0 ? "It has no workers yet." : "Its workers are below."} Add a project to keep it to some.
        </p>
      )}
      {sections.map((p) => {
        const sessions = sessionsIn(p.id);
        const mine = sessions.filter((s) => workers.has(s.agent.id));
        // A task anywhere would list every session in nebula: only its own.
        const others = anywhere ? [] : sessions.filter((s) => !workers.has(s.agent.id) && s.agent.id !== group.orchestrator);
        return (
          <section key={p.id} className="border-b border-line">
            <div className="flex items-center gap-2 px-4 pt-3 pb-1.5">
              <Crumb onClick={() => onSelect({ kind: "project", id: p.id })}>
                <span className="font-semibold">{p.name}</span>
              </Crumb>
              <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted">{p.path}</span>
              {!anywhere && (task || members.length > 1) && (
                <button
                  onClick={() => setProjects(group.projects.filter((id) => id !== p.id))}
                  className="shrink-0 rounded-md px-2 py-1 text-xs text-muted hover:bg-surface-2 hover:text-red"
                  title={
                    task
                      ? members.length === 1 && remote.length === 0
                        ? "Stop keeping the task to this project: it may then work in any"
                        : "Take this project out of the task; it stays in nebula"
                      : "Take this project out of the group; it stays in nebula"
                  }
                >
                  Remove
                </button>
              )}
            </div>
            <ul className="pb-2">
              {mine.map(({ agent, worktree }) => (
                <SessionRow
                  key={agent.id}
                  agent={agent}
                  branch={worktree.is_main ? "root" : worktree.branch}
                  now={now}
                  onOpen={() => onSelect({ kind: "agent", id: agent.id })}
                  action={{ label: "Release", title: "The orchestrator stops hearing about it", onClick: () => setWorker(agent.id, false) }}
                />
              ))}
              {mine.length === 0 && <li className="px-4 py-1.5 text-sm text-muted">No workers here yet.</li>}
              {others.length > 0 && (
                <li className="px-4 pt-2 pb-0.5 text-[11px] font-semibold tracking-wide text-muted uppercase">Other sessions</li>
              )}
              {others.map(({ agent, worktree }) => (
                <SessionRow
                  key={agent.id}
                  agent={agent}
                  branch={worktree.is_main ? "root" : worktree.branch}
                  now={now}
                  muted
                  onOpen={() => onSelect({ kind: "agent", id: agent.id })}
                  action={{ label: "Coordinate", title: "Hand it to the orchestrator: it hears when this finishes", onClick: () => setWorker(agent.id, true) }}
                />
              ))}
            </ul>
          </section>
        );
      })}
      {remote.map((r) => {
        const machine = group.machine ? undefined : machineById(tree, r.machine);
        const project = machine && tree.projects.find((p) => p.id === r.project && p.machine === r.machine);
        const mine = project ? sessionsIn(project.id).filter((s) => workers.has(s.agent.id)) : [];
        const open = project && machine.open_projects?.includes(project.id);
        return (
          <section key={`${r.machine}:${r.project}`} className="border-b border-line">
            <div className="flex items-center gap-2 px-4 pt-3 pb-1.5">
              {project ? (
                <Crumb onClick={() => onSelect({ kind: "project", id: project.id })}>
                  <span className="font-semibold">{project.name}</span>
                </Crumb>
              ) : (
                <span className="font-semibold">{r.name}</span>
              )}
              <span className="min-w-0 flex-1 truncate text-xs text-muted">on {machine?.name ?? "another machine"}</span>
              {!group.machine && (
                <button
                  onClick={() => setRemote(remote.filter((o) => o !== r))}
                  className="shrink-0 rounded-md px-2 py-1 text-xs text-muted hover:bg-surface-2 hover:text-red"
                  title={
                    members.length === 0 && remote.length === 1
                      ? "Stop keeping the task to this project: it may then work in any on this machine"
                      : "Take this project out of the task; its workers there carry on"
                  }
                >
                  Remove
                </button>
              )}
            </div>
            {machine && !machine.online && <p className="px-4 pb-1 text-xs text-amber">Can't be reached: its workers show as they last were.</p>}
            {machine?.online && !open && (
              <p className="px-4 pb-1 text-xs text-amber">
                Not open to this machine: turn it on on {machine.name}, in Settings → Machines → Linked to this one.
              </p>
            )}
            <ul className="pb-2">
              {mine.map(({ agent, worktree }) => (
                <SessionRow
                  key={agent.id}
                  agent={agent}
                  branch={worktree.is_main ? "root" : worktree.branch}
                  now={now}
                  onOpen={() => onSelect({ kind: "agent", id: agent.id })}
                  action={{ label: "Release", title: "The orchestrator stops hearing about it, and it's an ordinary session there", onClick: () => setWorker(agent.id, false) }}
                />
              ))}
              {mine.length === 0 && <li className="px-4 py-1.5 text-sm text-muted">No workers here yet.</li>}
            </ul>
          </section>
        );
      })}
      <div className="space-y-2 px-4 py-4">
        <span className="text-xs font-semibold tracking-wide text-muted uppercase">{task ? "Keep it to a project" : "Add a project"}</span>
        <div className="flex gap-2">
          <select value={adding} onChange={(e) => setAdding(e.target.value)} className={field} disabled={addable.length === 0}>
            <option value="">{addable.length ? "Pick a project…" : task ? "It keeps to every project already" : "Every project is in a group"}</option>
            {addable.map((p) => (
              <option key={p.id} value={p.id}>
                {p.machine && p.machine !== group.machine ? `${p.name} — on ${machineById(tree, p.machine)?.name ?? "another machine"}` : p.name}
              </option>
            ))}
          </select>
          <button
            disabled={!adding}
            onClick={() => {
              const p = addable.find((a) => a.id === adding);
              if (p?.machine && p.machine !== group.machine) setRemote([...remote, { machine: p.machine, project: p.id }]);
              else setProjects([...group.projects, adding]);
              setAdding("");
            }}
            className="flex h-11 shrink-0 items-center gap-1.5 rounded-lg bg-surface-2 px-3 text-sm font-medium hover:bg-line disabled:opacity-50"
          >
            <Plus className="size-3.5" /> Add
          </button>
        </div>
        <p className="text-xs text-muted">
          {task
            ? "Once it keeps to some projects, it can't start workers elsewhere. " + (group.lead ? "Tell the session leading it if it's mid-task." : "Restart the orchestrator if it was mid-task.")
            : "The orchestrator can read a project as soon as it joins. Restart the orchestrator if it was mid-task."}
        </p>
      </div>
    </div>
  );
}

function SessionRow({
  agent,
  branch,
  now,
  muted,
  onOpen,
  action,
}: {
  agent: Agent;
  branch: string;
  now: number;
  muted?: boolean;
  onOpen: () => void;
  action: { label: string; title: string; onClick: () => void };
}) {
  const heat = heatOf(agent);
  return (
    <li className={`group flex items-center ${muted ? "opacity-70" : ""}`}>
      <button onClick={onOpen} className="flex min-w-0 flex-1 items-center gap-3 py-2 pr-2 pl-4 text-left hover:bg-surface-2">
        <Dot agent={agent} />
        <span className="min-w-0 flex-1">
          <span className={`block truncate text-sm font-medium ${heat === "idle" ? "" : HEAT_LOOK[heat].text}`}>{agent.name}</span>
          <span className="block truncate text-xs text-muted">
            <span className="font-mono">{branch}</span>
            {agent.last_prompt && ` · ${agent.last_prompt}`}
          </span>
        </span>
        <BackgroundNote agent={agent} />
        <span className="shrink-0 text-xs text-muted">{ago(agent.status_changed_at, now)}</span>
      </button>
      <button
        onClick={action.onClick}
        title={action.title}
        className="mr-2 shrink-0 rounded-md px-2 py-1 text-xs text-muted opacity-0 group-hover:opacity-100 hover:bg-surface-2 hover:text-text focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
      >
        {action.label}
      </button>
    </li>
  );
}
