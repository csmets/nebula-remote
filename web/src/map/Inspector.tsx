import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useNavigate } from "react-router";
import { ago, api, apiPath, errorText, etaOf, placeOf, taskLedBy, type Agent, type Transcript, type Tree, type Worktree } from "../api";
import { ShellsChip } from "../components/BackgroundShells";
import { Composer } from "../components/Composer";
import { DialogPanel } from "../components/DialogPanel";
import { Segmented } from "../components/form";
import { ResizeHandle } from "../components/resize";
import { BackgroundNote, RunBars, statusLook, useNow } from "../components/ui";
import { DiagramCard } from "../code/Diagram";
import { ChangeList, PrCard, useWorktreeChanges, type Scope } from "../pages/Changes";
import { Chat, useScreen } from "../pages/Session";
import { codeUrl } from "../code/url";
import { ArchivedList, archivable, archiveAll } from "./Archived";
import { AddProjectPanel, leadItem, NewSessionPanel, Plus, ProjectPanel, useAgentActions, useWorktreeDelete, type Made } from "./Actions";
import { Dot, HEAT_LOOK, type Selection } from "./parts";
import { GroupPanel, NewGroupPanel } from "./GroupPanel";
import type { Labels } from "./Filter";
import { buildTeam } from "./cards";
import type { Row } from "./rows";
import { TeamBlock } from "./Team";
import { ColorDot, ColorPopover } from "./colors";
import { heatOf, runningApp } from "./model";
import { Crumb, Crumbs, Menu, PanelHeader, Tabs } from "./panel";
import { issueNumber } from "../issues/Issues";
import { OutcomeStrip } from "../outcome/OutcomeCard";
import { baseMovedOf, OverlapDetail, OverlapIcon, overlapsOf } from "../overlaps/Overlaps";
import { shellsIn, ShellsPane } from "./Shells";

// xterm is heavy; it loads the first time a terminal tab opens.
const TerminalPane = lazy(() => import("../pages/Terminal").then((m) => ({ default: m.TerminalPane })));

export const PANEL_DEFAULT = 480;
const PANEL_MIN = 360;
/** The left list's width (its `w-76`). */
const RAIL = 304;
/** However wide the panel gets, this much of the map stays in view. */
const MAP_MIN = RAIL + 340;
/** The panel's width as drawn, on a screen this wide. */
export const panelWidthFor = (w: number) => Math.round(Math.max(PANEL_MIN, Math.min(w, window.innerWidth - MAP_MIN)));

/** The side panel: what's selected on the map, up close. Beside the map on a
 * wide screen, over it on a phone. */
export function Inspector({
  tree,
  rows,
  selection,
  width,
  labels,
  knownLabels,
  onLabels,
  onResize,
  onSelect,
  onCreated,
  onClose,
}: {
  tree: Tree;
  /** Every session: `buildRows(tree)`. */
  rows: Row[];
  selection: NonNullable<Selection>;
  width: number;
  /** Every project's labels, once loaded. */
  labels: Labels | null;
  knownLabels: string[];
  onLabels: (projectId: string, labels: string[]) => void;
  onResize: (width: number, done: boolean) => void;
  onSelect: (sel: Selection) => void;
  onCreated: (made: Made) => void;
  onClose: () => void;
}) {
  const agent = selection.kind === "agent" ? tree.agents.find((a) => a.id === selection.id) : undefined;
  const project = selection.kind === "project" ? tree.projects.find((p) => p.id === selection.id) : undefined;
  const group = selection.kind === "group" ? tree.groups.find((g) => g.id === selection.id) : undefined;
  const worktree =
    selection.kind === "worktree"
      ? tree.worktrees.find((w) => w.id === selection.id)
      : tree.worktrees.find((w) => w.id === agent?.worktree_id);

  return (
    <aside
      className="absolute inset-0 z-20 flex flex-col bg-surface lg:relative lg:inset-auto lg:z-auto lg:w-(--panel-w) lg:shrink-0 lg:border-l lg:border-line"
      style={{ "--panel-w": `max(${PANEL_MIN}px, min(${width}px, calc(100vw - ${MAP_MIN}px)))` } as CSSProperties}
    >
      <ResizeHandle
        edge="left"
        width={panelWidthFor(width)}
        clamp={panelWidthFor}
        initial={PANEL_DEFAULT}
        onResize={onResize}
        className="hidden lg:block"
      />
      {selection.kind === "agent" && agent && worktree ? (
        <AgentPanel key={agent.id} tree={tree} rows={rows} agent={agent} worktree={worktree} onSelect={onSelect} onClose={onClose} />
      ) : selection.kind === "worktree" && worktree ? (
        <WorktreePanel
          // Asked for its terminal again: open on it, whatever tab it was on.
          key={`${worktree.id}:${selection.terminal ?? ""}`}
          tree={tree}
          worktree={worktree}
          terminal={selection.terminal}
          onSelect={onSelect}
          onCreated={onCreated}
          onClose={onClose}
        />
      ) : selection.kind === "project" && project ? (
        <ProjectPanel
          key={`${project.id}:${selection.issue ?? ""}`}
          tree={tree}
          projectId={project.id}
          issue={selection.issue}
          tab={selection.tab}
          onTab={(tab) => onSelect({ kind: "project", id: project.id, tab })}
          labels={labels ? (labels[project.id] ?? []) : undefined}
          knownLabels={knownLabels}
          onLabels={(l) => onLabels(project.id, l)}
          onSelect={onSelect}
          onCreated={onCreated}
          onClose={onClose}
        />
      ) : selection.kind === "new" ? (
        <NewSessionPanel
          tree={tree}
          project={selection.project}
          worktree={selection.worktree}
          fromNote={selection.fromNote}
          fromIssue={selection.fromIssue}
          task={selection.task}
          onSelect={onSelect}
          onCreated={onCreated}
          onClose={onClose}
        />
      ) : selection.kind === "add-project" ? (
        <AddProjectPanel onCreated={onCreated} onClose={onClose} />
      ) : selection.kind === "group" && group ? (
        <GroupPanel key={group.id} tree={tree} rows={rows} group={group} onSelect={onSelect} onClose={onClose} />
      ) : selection.kind === "new-group" ? (
        <NewGroupPanel tree={tree} projects={selection.projects} onCreated={onCreated} onClose={onClose} />
      ) : selection.kind === "new-task" ? (
        <NewGroupPanel key={selection.lead ?? ""} task tree={tree} projects={selection.projects} lead={tree.agents.find((a) => a.id === selection.lead)} onCreated={onCreated} onClose={onClose} />
      ) : (
        <>
          <PanelHeader title="Gone" subtitle="It was archived or removed." onClose={onClose} />
        </>
      )}
    </aside>
  );
}

/** Into the code view: the worktree's files and changes, to read and review. */
function CodeButton({ worktreeId, agentId }: { worktreeId: string; agentId?: string }) {
  const navigate = useNavigate();
  return (
    <button
      onClick={() => navigate(codeUrl(worktreeId, { agent: agentId }))}
      className="flex shrink-0 items-center gap-1.5 rounded-lg bg-surface-2 px-2.5 py-1.5 text-xs font-medium hover:bg-line"
      title="Read the code, comment on it, and send a review"
    >
      <svg viewBox="0 0 24 24" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
        <path d="M16 18l6-6-6-6M8 6l-6 6 6 6" />
      </svg>
      Code
    </button>
  );
}

function AgentPanel({
  tree,
  rows,
  agent,
  worktree,
  onSelect,
  onClose,
}: {
  tree: Tree;
  rows: Row[];
  agent: Agent;
  worktree: Worktree;
  onSelect: (sel: Selection) => void;
  onClose: () => void;
}) {
  const { project, projectId, branch, isMain } = placeOf(tree, agent);
  // The task it leads, else the one it works for.
  const task = taskLedBy(tree, agent.id) ?? tree.groups.find((g) => g.workers.includes(agent.id));
  const now = useNow(15_000);
  const team = useMemo(() => (task ? buildTeam(tree, task, rows) : null), [tree, task, rows]);
  const [tab, setTab] = useState<"chat" | "changes" | "terminal">("chat");
  const actions = useAgentActions(agent, () => onSelect({ kind: "worktree", id: worktree.id }));

  // Looking at it reads it, as it would in nebula.
  useEffect(() => {
    if (agent.unseen) api(apiPath`/api/agents/${agent.id}/seen`, { method: "POST" }).catch(() => {});
  }, [agent.unseen, agent.id]);

  return (
    <>
      <PanelHeader
        lead={<Dot agent={agent} />}
        title={actions.title ?? agent.name}
        subtitle={
          actions.renaming ? undefined : (
            <Crumbs>
              {projectId ? <Crumb onClick={() => onSelect({ kind: "project", id: projectId })}>{project}</Crumb> : <span>{project}</span>}
              <span>·</span>
              <ColorDot color={worktree.color} className="size-2 self-center" />
              <Crumb mono={!isMain} onClick={() => onSelect({ kind: "worktree", id: worktree.id })}>
                {isMain ? "root" : branch}
              </Crumb>
              {task && (
                <>
                  <span>·</span>
                  <ColorDot color={task.color} className="size-2 self-center" />
                  <Crumb onClick={() => onSelect({ kind: "group", id: task.id })}>
                    {task.orchestrator === agent.id ? "leads" : "for"} {task.name}
                  </Crumb>
                </>
              )}
              {agent.led_by && !task && (
                <>
                  <span>·</span>
                  <span className="truncate">
                    for {agent.led_by.task} on {agent.led_by.machine}
                  </span>
                </>
              )}
              {projectId && issueNumber(agent.issue_url) !== null && (
                <>
                  <span>·</span>
                  <Crumb onClick={() => onSelect({ kind: "project", id: projectId, issue: issueNumber(agent.issue_url)! })}>
                    issue #{issueNumber(agent.issue_url)}
                  </Crumb>
                </>
              )}
            </Crumbs>
          )
        }
        actions={
          <>
            <CodeButton worktreeId={worktree.id} agentId={agent.id} />
            <Menu
              label="Session actions"
              items={[
                ...actions.items,
                leadItem(tree, agent, onSelect),
                { label: "New session beside it", hint: "In the same checkout", onClick: () => onSelect({ kind: "new", worktree: worktree.id }) },
                {
                  label: "Terminal in its checkout",
                  hint: "A shell, as nebula opens one",
                  keys: "T",
                  onClick: () => onSelect({ kind: "worktree", id: worktree.id, terminal: Date.now() }),
                },
              ]}
            />
          </>
        }
        onClose={onClose}
      />
      {actions.strip}
      <OutcomeStrip agent={agent} onChanges={() => setTab("changes")} onArchived={() => onSelect({ kind: "worktree", id: worktree.id })} />
      {team && (
        <TeamBlock
          team={team}
          current={agent.id}
          now={now}
          onOpen={(id) => onSelect({ kind: "agent", id })}
          onOpenTeam={() => onSelect({ kind: "group", id: team.id })}
        />
      )}
      <Tabs
        value={tab}
        options={[
          ["chat", "Chat"],
          ["changes", "Changes"],
          ["terminal", "Terminal"],
        ]}
        onChange={setTab}
      />
      {tab === "chat" && <ChatPane agent={agent} />}
      {tab === "changes" && <ChangesPane worktree={worktree} agentId={agent.id} refresh={agent.status} />}
      {tab === "terminal" && (
        <Suspense fallback={<p className="py-8 text-center text-sm text-muted">Loading…</p>}>
          <TerminalPane key={agent.id} src={apiPath`/api/agents/${agent.id}/terminal`} fitTo="panel" />
        </Suspense>
      )}
    </>
  );
}

/** The conversation, kept current like the session page keeps it, with the
 * reply box (or the open dialog) under it. */
export function ChatPane({ agent }: { agent: Agent }) {
  const id = agent.id;
  const [transcript, setTranscript] = useState<Transcript | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      setTranscript(await api<Transcript>(apiPath`/api/agents/${id}/transcript`));
      setError(null);
    } catch (e) {
      setError(errorText(e));
    }
  }, [id]);
  const active = agent.status === "running" || agent.status === "needs_feedback";
  useEffect(() => {
    load();
    const again = setTimeout(load, 1500);
    return () => clearTimeout(again);
  }, [load, agent.status, agent.status_changed_at]);
  useEffect(() => {
    if (!active) return;
    const t = setInterval(() => document.visibilityState === "visible" && load(), 4000);
    return () => clearInterval(t);
  }, [active, load]);

  const waiting = agent.status === "needs_feedback";
  const [screen, refreshScreen] = useScreen(id, waiting ? "fast" : active && agent.alive ? "slow" : null);
  const dialog = screen?.dialog ?? null;
  const [replying, setReplying] = useState(false);
  useEffect(() => setReplying(false), [dialog === null]);
  const afterAction = () => {
    refreshScreen();
    setTimeout(load, 1200);
  };

  // Lands at the newest message and follows new ones, unless scrolled up.
  const scroller = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && atBottom.current) el.scrollTop = el.scrollHeight;
  }, [transcript]);

  return (
    <>
      <div
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          atBottom.current = el.scrollTop + el.clientHeight >= el.scrollHeight - 120;
        }}
        className="min-h-0 flex-1 overflow-y-auto px-4 py-4 select-text"
      >
        {error && <p className="mb-4 rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {transcript?.kind === "chat" && <Chat items={transcript.items} truncated={transcript.truncated} waiting={waiting} />}
        {transcript?.kind === "text" && (
          <pre className="overflow-x-auto font-mono text-xs leading-relaxed whitespace-pre-wrap">{transcript.text}</pre>
        )}
        {!transcript && !error && <p className="py-8 text-center text-sm text-muted">Loading…</p>}
      </div>
      <footer className="space-y-2 border-t border-line px-4 pt-2 pb-3">
        <StatusLine agent={agent} />
        {dialog && !replying ? (
          <DialogPanel agentId={id} dialog={dialog} onDone={afterAction} onReply={() => setReplying(true)} />
        ) : (
          <Composer agent={agent} dismiss={Boolean(dialog)} onSent={afterAction} onCancel={dialog ? () => setReplying(false) : undefined} />
        )}
      </footer>
    </>
  );
}

function StatusLine({ agent }: { agent: Agent }) {
  const now = useNow(15_000);
  const look = statusLook(agent);
  const eta = etaOf(agent, now);
  const text =
    agent.status === "needs_feedback"
      ? "Waiting for you"
      : agent.status === "running"
        ? eta
          ? `Working · ${eta.text}`
          : "Working…"
        : `${look.label} · ${ago(agent.status_changed_at, now)}${agent.alive ? "" : " · not running"}`;
  return (
    <div className={`flex items-center gap-2 text-xs ${look.text}`} title={eta?.title}>
      <Dot agent={agent} />
      {text}
      <BackgroundNote agent={agent} />
      <ShellsChip agentId={agent.id} />
    </div>
  );
}

/** The worktree's diff and pull request; a click on a file or a line opens
 * it in the code view. */
function ChangesPane({ worktree, agentId, refresh }: { worktree: Worktree; agentId?: string; refresh: unknown }) {
  const navigate = useNavigate();
  const [scope, setScope] = useState<Scope>(worktree.is_main ? "uncommitted" : "branch");
  const { changes, error, busy, load, onPr, base } = useWorktreeChanges(worktree.id, scope);
  useEffect(() => {
    load();
  }, [load, refresh]);

  const open = (path: string, line?: number) => navigate(codeUrl(worktree.id, { file: path, line, agent: agentId }));

  return (
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-4">
      {!worktree.is_main && <PrCard worktreeId={worktree.id} onPr={onPr} />}
      <div className="flex items-center gap-2">
        <div className="flex-1">
          <Segmented<Scope>
            value={scope}
            options={[
              ["branch", "Whole branch"],
              ["uncommitted", "Uncommitted"],
            ]}
            onChange={setScope}
          />
        </div>
        <button
          onClick={load}
          disabled={busy}
          aria-label="Refresh"
          className="grid size-10 place-items-center rounded-lg bg-surface-2 hover:bg-line disabled:opacity-50"
        >
          <svg viewBox="0 0 24 24" className={`size-4 ${busy ? "animate-spin" : ""}`} fill="none" stroke="currentColor" strokeWidth="2">
            <path d="M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
      </div>
      {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
      {changes && <DiagramCard worktreeId={worktree.id} scope={scope} base={base} changes={changes} onOpenFile={open} />}
      {changes && <ChangeList worktreeId={worktree.id} changes={changes} scope={scope} onOpenFile={open} />}
      {!changes && !error && <p className="py-8 text-center text-sm text-muted">Loading…</p>}
      {changes && changes.files.length > 0 && <p className="text-center text-xs text-muted">Click a line to open the file there, to read it whole and comment.</p>}
    </div>
  );
}

function WorktreePanel({
  tree,
  worktree,
  terminal,
  onSelect,
  onCreated,
  onClose,
}: {
  tree: Tree;
  worktree: Worktree;
  /** When its terminal was asked for: it opens on it, starting a shell if
   * it has none — unless this is the panel coming back later. */
  terminal?: number;
  onSelect: (sel: Selection) => void;
  onCreated: (made: Made) => void;
  onClose: () => void;
}) {
  const now = useNow();
  const [error, setError] = useState<string | null>(null);
  const project = tree.projects.find((p) => p.id === worktree.project_id);
  const agents = tree.agents.filter((a) => a.worktree_id === worktree.id).sort((a, b) => a.id.localeCompare(b.id));
  const remove = useWorktreeDelete(worktree, agents.length, () => onSelect({ kind: "project", id: worktree.project_id }));
  const newHere = () => onSelect({ kind: "new", worktree: worktree.id });
  const done = archivable(tree, agents);
  const [tab, setTab] = useState<"sessions" | "terminal">(terminal !== undefined ? "terminal" : "sessions");
  const [startShell] = useState(() => terminal !== undefined && Date.now() - terminal < 5000);
  const shells = shellsIn(tree, worktree.id).length;
  const app = runningApp(tree, worktree.id);
  return (
    <>
      <PanelHeader
        title={<span className="font-mono">{worktree.is_main ? "root" : worktree.branch}</span>}
        subtitle={
          <>
            <Crumb onClick={() => onSelect({ kind: "project", id: worktree.project_id })}>{project?.name ?? ""}</Crumb>
            {worktree.is_main && <span className="font-mono"> · {worktree.branch}</span>}
          </>
        }
        actions={
          <>
            <ColorPopover tree={tree} worktreeId={worktree.id} />
            <CodeButton worktreeId={worktree.id} />
            <Menu
              label="Branch actions"
              items={[
                { label: "New session here", keys: "N", onClick: newHere },
                tab === "sessions" && { label: "Open a terminal", keys: "T", onClick: () => onSelect({ kind: "worktree", id: worktree.id, terminal: Date.now() }) },
                done.length > 0 && {
                  label: done.length === agents.length ? "Archive all its sessions" : `Archive ${done.length} finished session${done.length === 1 ? "" : "s"}`,
                  hint: done.length < agents.length ? "Leaves the ones working or waiting on you" : "Restore them from Archived, below",
                  onClick: () => {
                    setError(null);
                    archiveAll(done.map((a) => a.id)).catch((e) => setError(errorText(e)));
                  },
                },
                !worktree.is_main && {
                  label: "Delete worktree…",
                  hint: "Checks for unsaved work first",
                  danger: true,
                  onClick: remove.start,
                },
              ]}
            />
          </>
        }
        onClose={onClose}
      />
      {remove.strip}
      {error && (
        <button onClick={() => setError(null)} className="border-b border-red/30 bg-red/10 px-4 py-2 text-left text-sm text-red">
          {error}
        </button>
      )}
      <OverlapStrip tree={tree} worktreeId={worktree.id} onSelect={onSelect} />
      <Tabs
        value={tab}
        options={[
          ["sessions", agents.length ? `Sessions · ${agents.length}` : "Sessions"],
          [
            "terminal",
            <span className="flex items-center gap-1.5">
              {shells ? `Terminal · ${shells}` : "Terminal"}
              {app && <RunBars className="size-3" title={`Running: ${app.run_command}`} />}
            </span>,
          ],
        ]}
        onChange={setTab}
      />
      {tab === "terminal" ? (
        <ShellsPane tree={tree} worktree={worktree} start={startShell} />
      ) : (
        <>
      <div className="max-h-[45%] shrink-0 divide-y divide-line overflow-y-auto border-b border-line">
        {agents.map((a) => {
          const heat = heatOf(a);
          return (
            <button key={a.id} onClick={() => onSelect({ kind: "agent", id: a.id })} className="flex w-full items-center gap-3 px-4 py-2.5 text-left hover:bg-surface-2">
              <Dot agent={a} />
              <div className="min-w-0 flex-1">
                <div className={`truncate text-sm font-medium ${heat === "idle" ? "" : HEAT_LOOK[heat].text}`}>{a.name}</div>
                {a.last_prompt && <div className="truncate text-xs text-muted">{a.last_prompt}</div>}
              </div>
              <BackgroundNote agent={a} />
              <span className="shrink-0 text-xs text-muted">{ago(a.status_changed_at, now)}</span>
            </button>
          );
        })}
        <button onClick={newHere} className="flex w-full items-center gap-3 px-4 py-2.5 text-left text-sm font-medium text-accent hover:bg-surface-2">
          <Plus className="size-3.5" />
          {agents.length ? "New session here" : "No sessions yet: start one"}
        </button>
        <ArchivedList tree={tree} worktreeIds={[worktree.id]} onRestored={(id) => onCreated({ kind: "agent", id })} />
      </div>
      <ChangesPane worktree={worktree} refresh={agents.map((a) => a.status).join()} />
        </>
      )}
    </>
  );
}

/** A branch's overlaps with the project's other branches and its base,
 * folded to one line until opened. */
function OverlapStrip({ tree, worktreeId, onSelect }: { tree: Tree; worktreeId: string; onSelect: (sel: Selection) => void }) {
  const facing = overlapsOf(tree, worktreeId);
  const moved = baseMovedOf(tree, worktreeId);
  if (facing.length === 0 && !moved) return null;
  const summary =
    facing.length > 0
      ? `Changes files ${facing.length === 1 ? `${facing[0].other.is_main ? "root" : facing[0].other.branch} changes` : `${facing.length} other branches change`} too`
      : `${moved!.base} changed ${moved!.count === 1 ? "a file" : "files"} this branch changes`;
  return (
    <details className={`shrink-0 border-b px-4 py-2 ${facing.length > 0 ? "border-amber/30 bg-amber/5" : "border-line"}`}>
      <summary className={`flex cursor-pointer items-center gap-1.5 text-sm font-medium ${facing.length > 0 ? "text-amber" : "text-muted"}`}>
        <OverlapIcon className="size-3.5" />
        <span className="min-w-0 truncate">{summary}</span>
      </summary>
      <div className="max-h-64 overflow-y-auto pt-2 pb-1">
        <OverlapDetail tree={tree} worktreeId={worktreeId} onSelect={onSelect} />
      </div>
    </details>
  );
}
