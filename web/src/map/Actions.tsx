import { useEffect, useState } from "react";
import { api, apiPath, errorText, setProjectMuted, taskLedBy, type Agent, type Tree, type Worktree, type WorktreeCheck } from "../api";
import { NewSessionForm } from "../pages/NewSession";
import { AddProjectForm, DeleteConfirm, NewWorktree } from "../pages/Projects";
import { ArchivedList, archivable, archiveAll } from "./Archived";
import { Dot, type ProjectTab, type Selection } from "./parts";
import { LabelEditor } from "./Filter";
import { ColorDot } from "./colors";
import { Confirm, Crumb, Crumbs, Menu, PanelHeader, RenameField, Tabs, type MenuItem } from "./panel";
import { NoteList, openCount, useNotes, type FromNote } from "../notes/Notes";
import { activeCount, RuleList, useRules } from "../rules/Rules";
import { IssueList, IssueView, openIssues, useIssues, type FromIssue } from "../issues/Issues";
import { PrListView, PrView, RefreshButton, reviewsAsked, usePrs } from "../pages/PullRequests";
import { ProjectOverlaps } from "../overlaps/Overlaps";

/** Something just made from the map, to go to once nebula reports it,
 * with a problem to show when it only partly worked. */
export type Made = { kind: "agent" | "worktree" | "project" | "group"; id: string; note?: string };

const primary = "flex h-9 flex-1 items-center justify-center gap-1.5 rounded-lg bg-accent px-3 text-sm font-medium text-white hover:opacity-90 dark:text-bg";
const secondary = "flex h-9 flex-1 items-center justify-center gap-1.5 rounded-lg bg-surface-2 px-3 text-sm font-medium hover:bg-line";

export function Plus({ className = "size-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round">
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

/** Nebula's new-session dialog, in the side panel. */
export function NewSessionPanel({
  tree,
  project,
  worktree,
  fromNote,
  fromIssue,
  task: taskId,
  onCreated,
  onSelect,
  onClose,
}: {
  tree: Tree;
  project?: string;
  worktree?: string;
  fromNote?: FromNote;
  fromIssue?: FromIssue;
  task?: string;
  onCreated: (made: Made) => void;
  onSelect: (sel: Selection) => void;
  onClose: () => void;
}) {
  const w = tree.worktrees.find((x) => x.id === worktree);
  const projectId = project ?? w?.project_id;
  const p = tree.projects.find((x) => x.id === projectId);
  const task = tree.groups.find((g) => g.id === taskId && g.kind === "task");
  return (
    <>
      <PanelHeader
        lead={
          <span className="grid size-7 place-items-center rounded-lg bg-accent/15 text-accent">
            <Plus />
          </span>
        }
        title={fromIssue ? `New session for issue #${fromIssue.number}` : fromNote ? "New session from a note" : "New session"}
        subtitle={
          task ? (
            <Crumbs>
              <ColorDot color={task.color} className="size-2.5 self-center" />
              <Crumb onClick={() => onSelect({ kind: "group", id: task.id })}>For {task.name}</Crumb>
            </Crumbs>
          ) : p ? (
            <Crumbs>
              <Crumb onClick={() => onSelect({ kind: "project", id: p.id })}>{p.name}</Crumb>
              {w && !w.is_main && (
                <>
                  <span>·</span>
                  <Crumb mono onClick={() => onSelect({ kind: "worktree", id: w.id })}>
                    {w.branch}
                  </Crumb>
                </>
              )}
            </Crumbs>
          ) : (
            "Pick where it works below"
          )
        }
        onClose={onClose}
      />
      <div className="flex-1 overflow-y-auto px-4 py-4">
        <NewSessionForm
          key={`${projectId ?? ""}:${worktree ?? ""}:${fromNote?.note ?? ""}:${fromNote?.prompt ?? ""}:${fromIssue?.url ?? ""}:${task?.id ?? ""}`}
          initialProject={projectId}
          initialWorktree={worktree}
          fromNote={fromNote}
          fromIssue={fromIssue}
          task={task?.id}
          autoFocus
          onAddProject={() => onSelect({ kind: "add-project" })}
          onStarted={(id) => onCreated({ kind: "agent", id })}
        />
      </div>
    </>
  );
}

export function AddProjectPanel({ onCreated, onClose }: { onCreated: (made: Made) => void; onClose: () => void }) {
  return (
    <>
      <PanelHeader title="Add a project" subtitle="It gets a card of its own on the map" onClose={onClose} />
      <div className="flex-1 overflow-y-auto px-4 py-4">
        <AddProjectForm onAdded={(id) => onCreated({ kind: "project", id })} />
      </div>
    </>
  );
}

/** A project up close: its branches, and what you can do with it. */
export function ProjectPanel({
  tree,
  projectId,
  issue: openOn,
  tab: asked,
  onTab,
  labels,
  knownLabels,
  onLabels,
  onSelect,
  onCreated,
  onClose,
}: {
  tree: Tree;
  projectId: string;
  /** Open on this GitHub issue. */
  issue?: number;
  /** The tab asked for; none: the one last picked. */
  tab?: ProjectTab;
  onTab: (tab: ProjectTab) => void;
  /** Its labels, once the map has loaded them. */
  labels?: string[];
  /** Every label in use, to suggest. */
  knownLabels: string[];
  onLabels: (labels: string[]) => void;
  onSelect: (sel: Selection) => void;
  onCreated: (made: Made) => void;
  onClose: () => void;
}) {
  const project = tree.projects.find((p) => p.id === projectId)!;
  const [renaming, setRenaming] = useState(false);
  const [branching, setBranching] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const worktrees = tree.worktrees
    .filter((w) => w.project_id === project.id)
    .sort((a, b) => Number(b.is_main) - Number(a.is_main) || a.branch.localeCompare(b.branch));
  const agentsIn = (id: string) => tree.agents.filter((a) => a.worktree_id === id).sort((a, b) => a.id.localeCompare(b.id));
  const sessions = tree.agents.filter((a) => worktrees.some((w) => w.id === a.worktree_id)).length;
  const group = tree.groups.find((g) => g.kind !== "task" && g.projects.includes(project.id));
  const done = archivable(tree, tree.agents.filter((a) => worktrees.some((w) => w.id === a.worktree_id)));
  const [tab, setTab] = useState<ProjectTab>(openOn !== undefined ? "issues" : (asked ?? lastProjectTab));
  const notes = useNotes(project.id);
  const toDo = openCount(notes);
  const rules = useRules(project.id);
  const rulesOn = activeCount(rules);
  // Asked of GitHub only once the tab is opened, then kept fresh there.
  const [issuesSeen, setIssuesSeen] = useState(tab === "issues");
  const issues = useIssues(issuesSeen ? project.id : "");
  const [issue, setIssue] = useState<number | null>(openOn ?? null);
  const issueCount = openIssues(issues);
  const [prsSeen, setPrsSeen] = useState(tab === "reviews");
  const prs = usePrs(prsSeen ? project.id : "");
  const [pr, setPr] = useState<number | null>(null);
  const reviews = reviewsAsked(prs);
  const show = (t: ProjectTab) => {
    lastProjectTab = t;
    setTab(t);
    if (t === "issues") setIssuesSeen(true);
    if (t === "reviews") setPrsSeen(true);
  };
  // Asked for from the project's screen while this is open.
  useEffect(() => {
    if (asked) show(asked);
  }, [asked]);

  return (
    <>
      <PanelHeader
        lead={<FolderIcon />}
        title={
          renaming ? (
            <RenameField
              initial={project.name}
              placeholder="Empty: back to the folder's name"
              allowEmpty
              onSave={(name) => api(apiPath`/api/projects/${project.id}/rename`, { body: { name } })}
              onDone={() => setRenaming(false)}
            />
          ) : (
            project.name
          )
        }
        subtitle={renaming ? undefined : <span className="font-mono">{project.path}</span>}
        actions={
          <Menu
            items={[
              { label: "New session", keys: "N", onClick: () => onSelect({ kind: "new", project: project.id }) },
              { label: "New branch", hint: "A worktree of its own", onClick: () => setBranching(true) },
              done.length > 0 && {
                label: `Archive ${done.length} finished session${done.length === 1 ? "" : "s"}`,
                hint: "In every branch · leaves the ones working or waiting on you",
                onClick: () => {
                  setError(null);
                  archiveAll(done.map((a) => a.id)).catch((e) => setError(errorText(e)));
                },
              },
              group
                ? { label: `Open the group “${group.name}”`, hint: "Its orchestrator and workers", onClick: () => onSelect({ kind: "group", id: group.id }) }
                : { label: "Group with other projects…", hint: "Plan a feature across them, with an orchestrator", onClick: () => onSelect({ kind: "new-group", projects: [project.id] }) },
              { label: "Task orchestrator here…", hint: "An orchestrator of its own for one piece of work", onClick: () => onSelect({ kind: "new-task", projects: [project.id] }) },
              { label: "Rename…", hint: "Only nebula's label: the folder keeps its name", onClick: () => setRenaming(true) },
              {
                label: project.muted ? "Unmute notifications" : "Mute notifications",
                hint: project.muted ? "Its sessions notify again" : "Its sessions stop notifying",
                onClick: () => setProjectMuted(project.id, !project.muted, project.machine).catch((e) => setError(errorText(e))),
              },
              { label: "Remove from nebula…", hint: "The folder stays on disk", danger: true, onClick: () => setRemoving(true) },
            ]}
          />
        }
        onClose={onClose}
      />
      {removing && (
        <Confirm
          title={`Remove “${project.name}” from nebula?`}
          detail={
            <>
              {sessions > 0 && `Its ${sessions} session${sessions === 1 ? "" : "s"} stop and go away. `}
              The folder, its worktrees and their files stay on disk, and you can add it back.
            </>
          }
          yes="Remove"
          onYes={async () => {
            await api(apiPath`/api/projects/${project.id}/remove`, { method: "POST" });
            onClose();
          }}
          onCancel={() => setRemoving(false)}
        />
      )}
      {error && (
        <button onClick={() => setError(null)} className="border-b border-red/30 bg-red/10 px-4 py-2 text-left text-sm text-red">
          {error}
        </button>
      )}
      <Tabs<ProjectTab>
        value={tab}
        onChange={(t) => {
          show(t);
          if (t === "issues") setIssue(null);
          if (t === "reviews") setPr(null);
          onTab(t);
        }}
        options={[
          ["branches", "Branches"],
          ["notes", toDo ? `Notes · ${toDo}` : "Notes"],
          ["rules", rulesOn ? `Rules · ${rulesOn}` : "Rules"],
          ["issues", issueCount ? `Issues · ${issueCount}` : "Issues"],
          ["reviews", reviews ? `Reviews · ${reviews}` : "Reviews"],
        ]}
      />
      {tab === "reviews" ? (
        <div className="flex-1 overflow-y-auto px-4 pt-3">
          <div className="mb-3 flex items-center gap-2">
            {pr !== null ? (
              <button type="button" onClick={() => setPr(null)} className="-ml-1 flex items-center gap-1 rounded-lg px-1 py-1 text-sm text-muted hover:bg-surface-2 hover:text-text">
                <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2">
                  <path d="M15 18l-6-6 6-6" strokeLinecap="round" strokeLinejoin="round" />
                </svg>
                All pull requests
              </button>
            ) : (
              <span className="text-xs text-muted">Open on GitHub · pick one to review it with an agent</span>
            )}
            <span className="ml-auto" />
            {pr === null && <RefreshButton busy={prs.busy} onClick={prs.reload} />}
          </div>
          {pr === null ? (
            <PrListView state={prs} projectId={project.id} tree={tree} onOpen={setPr} />
          ) : (
            <PrView
              key={pr}
              projectId={project.id}
              number={pr}
              tree={tree}
              openSession={(id) => onSelect({ kind: "agent", id })}
              onStarted={(id) => onCreated({ kind: "agent", id })}
            />
          )}
          <div className="h-4" />
        </div>
      ) : tab === "issues" ? (
        <div className="flex-1 overflow-y-auto px-4 pt-3">
          <div className="mb-3 flex items-center gap-2">
            {issue !== null ? (
              <button type="button" onClick={() => setIssue(null)} className="-ml-1 flex items-center gap-1 rounded-lg px-1 py-1 text-sm text-muted hover:bg-surface-2 hover:text-text">
                <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2">
                  <path d="M15 18l-6-6 6-6" strokeLinecap="round" strokeLinejoin="round" />
                </svg>
                All issues
              </button>
            ) : (
              <span className="text-xs text-muted">Open on GitHub · pick one to start a session on it</span>
            )}
            <span className="ml-auto" />
            {issue === null && <RefreshButton busy={issues.busy} onClick={issues.reload} />}
          </div>
          {issue === null ? (
            <IssueList state={issues} tree={tree} onOpen={setIssue} />
          ) : (
            <IssueView
              projectId={project.id}
              number={issue}
              tree={tree}
              onStart={(fromIssue) => onSelect({ kind: "new", project: project.id, fromIssue })}
              openSession={(id) => onSelect({ kind: "agent", id })}
            />
          )}
          <div className="h-4" />
        </div>
      ) : tab === "rules" ? (
        <div className="flex-1 overflow-y-auto px-4 pt-4">
          <RuleList state={rules} />
          <div className="h-4" />
        </div>
      ) : tab === "notes" ? (
        <div className="flex-1 overflow-y-auto px-4 pt-4">
          <NoteList
            projectId={project.id}
            state={notes}
            onStart={(fromNote) => onSelect({ kind: "new", project: project.id, fromNote })}
            openSession={(id) => onSelect({ kind: "agent", id })}
          />
          <div className="h-4" />
        </div>
      ) : (
        <div className="flex-1 overflow-y-auto">
          <div className="flex gap-2 px-4 pt-4 pb-3">
            <button className={primary} onClick={() => onSelect({ kind: "new", project: project.id })}>
              <Plus /> New session
            </button>
            <button className={secondary} onClick={() => setBranching(!branching)} aria-expanded={branching}>
              <Plus /> New branch
            </button>
          </div>
          {branching && (
            <div className="px-4 pb-3">
              <NewWorktree
                projectId={project.id}
                onDone={(id) => {
                  setBranching(false);
                  if (id) onCreated({ kind: "worktree", id });
                }}
              />
            </div>
          )}
          {labels && <LabelEditor labels={labels} known={knownLabels} onChange={onLabels} />}
          {project.muted && <p className="px-4 pb-2 text-sm text-muted">Notifications are muted for this project.</p>}
          <ProjectOverlaps tree={tree} projectId={project.id} onSelect={onSelect} />
          <div className="px-4 pt-2 pb-1 text-xs font-semibold tracking-wide text-muted uppercase">
            {worktrees.length === 1 ? "1 checkout" : `${worktrees.length} checkouts`} · {sessions === 1 ? "1 session" : `${sessions} sessions`}
          </div>
          <ul className="divide-y divide-line">
            {worktrees.map((w) => (
              <WorktreeRow key={w.id} worktree={w} agents={agentsIn(w.id)} onSelect={onSelect} />
            ))}
          </ul>
          <ArchivedList tree={tree} worktreeIds={worktrees.map((w) => w.id)} showBranch onRestored={(id) => onCreated({ kind: "agent", id })} />
        </div>
      )}
    </>
  );
}

/** The tab a project's panel opens on: the one last picked, so notes stay
 * up while you go from project to project. */
let lastProjectTab: ProjectTab = "branches";

function WorktreeRow({ worktree, agents, onSelect }: { worktree: Worktree; agents: Agent[]; onSelect: (sel: Selection) => void }) {
  return (
    <li className="group flex items-center">
      <button onClick={() => onSelect({ kind: "worktree", id: worktree.id })} className="flex min-w-0 flex-1 items-center gap-3 py-2.5 pr-2 pl-4 text-left hover:bg-surface-2">
        <span className="min-w-0 flex-1 truncate font-mono text-sm">
          {worktree.is_main ? "root" : worktree.branch}
          {worktree.is_main && <span className="ml-2 text-xs text-muted">{worktree.branch}</span>}
        </span>
        <span className="flex shrink-0 items-center gap-1">
          {agents.slice(0, 8).map((a) => (
            <Dot key={a.id} agent={a} />
          ))}
          {agents.length > 8 && <span className="text-xs text-muted">+{agents.length - 8}</span>}
          {agents.length === 0 && <span className="text-xs text-muted">no sessions</span>}
        </span>
      </button>
      <button
        onClick={() => onSelect({ kind: "new", worktree: worktree.id })}
        title={`New session in ${worktree.is_main ? "the root checkout" : worktree.branch}`}
        aria-label={`New session in ${worktree.branch}`}
        className="mr-2 grid size-8 shrink-0 place-items-center rounded-lg text-muted hover:bg-surface-2 hover:text-text"
      >
        <Plus />
      </button>
    </li>
  );
}

/** Making a session a task's leader, or the way to the task it leads. */
export function leadItem(tree: Tree, agent: Agent, onSelect: (sel: Selection) => void): MenuItem | false {
  const task = taskLedBy(tree, agent.id);
  if (task) return { label: `Open the task “${task.name}”`, hint: "This session leads it", onClick: () => onSelect({ kind: "group", id: task.id }) };
  if (agent.role === "orchestrator" || agent.led_by) return false;
  return {
    label: "Let this session lead a task…",
    hint: "It starts workers and hears from them, and stays where it is",
    onClick: () => onSelect({ kind: "new-task", lead: agent.id }),
  };
}

/** The session's own actions, as nebula offers them. */
export function useAgentActions(agent: Agent, onArchived: () => void) {
  const [renaming, setRenaming] = useState(false);
  const [asking, setAsking] = useState<"restart" | "archive" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const interrupt = () => {
    setError(null);
    api(apiPath`/api/agents/${agent.id}/keys`, { body: { data: "\u001b" } }).catch((e) => setError(errorText(e)));
  };

  const takeBack = () => {
    setError(null);
    api(apiPath`/api/agents/${agent.id}/take-back`, { method: "POST" }).catch((e) => setError(errorText(e)));
  };

  const items = [
    { label: "Rename…", onClick: () => setRenaming(true) },
    agent.status === "running" && { label: "Interrupt", hint: "Stops the current turn", keys: "Esc", onClick: interrupt },
    agent.led_by && { label: `Take it back from ${agent.led_by.machine}`, hint: "Its orchestrator can't read or message it any more", onClick: takeBack },
    { label: "Restart…", hint: "Its CLI is killed and resumed", onClick: () => setAsking("restart") },
    { label: "Archive…", danger: true, onClick: () => setAsking("archive") },
  ];

  const title = renaming ? (
    <RenameField
      initial={agent.name}
      onSave={(name) => api(apiPath`/api/agents/${agent.id}/rename`, { body: { name } })}
      onDone={() => setRenaming(false)}
    />
  ) : null;

  const strip = (
    <>
      {asking === "restart" && (
        <Confirm
          danger={false}
          title={`Restart “${agent.name}”?`}
          detail="Its CLI is killed and started again, resuming the same conversation."
          yes="Restart"
          onYes={async () => {
            await api(apiPath`/api/agents/${agent.id}/restart`, { method: "POST" });
            setAsking(null);
          }}
          onCancel={() => setAsking(null)}
        />
      )}
      {asking === "archive" && (
        <Confirm
          title={`Archive “${agent.name}”?`}
          detail="It stops and leaves the map. Nebula keeps it under archived sessions."
          yes="Archive"
          onYes={async () => {
            await api(apiPath`/api/agents/${agent.id}/archive`, { method: "POST" });
            onArchived();
          }}
          onCancel={() => setAsking(null)}
        />
      )}
      {error && (
        <button onClick={() => setError(null)} className="border-b border-red/30 bg-red/10 px-4 py-2 text-left text-sm text-red">
          {error}
        </button>
      )}
    </>
  );

  return { items, title, renaming, strip };
}

/** Deleting a worktree: first what it would lose, then the delete. */
export function useWorktreeDelete(worktree: Worktree, sessions: number, onDeleted: () => void) {
  const [check, setCheck] = useState<WorktreeCheck | "checking" | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const start = async () => {
    setError(null);
    setCheck("checking");
    try {
      setCheck(await api<WorktreeCheck>(apiPath`/api/worktrees/${worktree.id}/check`));
    } catch (e) {
      setError(errorText(e));
      setCheck(null);
    }
  };
  const remove = async (force: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await api(apiPath`/api/worktrees/${worktree.id}/delete`, { body: { force } });
      onDeleted();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const strip =
    check !== null || error ? (
      <div className="border-b border-line px-4 py-3">
        {check !== null && <DeleteConfirm check={check} sessions={sessions} busy={busy} onDelete={remove} onCancel={() => setCheck(null)} />}
        {error && <p className="mt-2 text-sm text-red">{error}</p>}
      </div>
    ) : null;

  return { start, strip };
}

function FolderIcon() {
  return (
    <span className="grid size-7 shrink-0 place-items-center rounded-lg bg-surface-2 text-muted">
      <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round">
        <path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z" />
      </svg>
    </span>
  );
}
