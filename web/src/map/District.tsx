import { memo, type CSSProperties, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import type { FromIssue } from "../issues/Issues";
import type { FromNote } from "../notes/Notes";
import { ago, backgroundOf, etaOf, inBackground, type Agent, type Group, type Machine } from "../api";
import { BackgroundNote, HourglassIcon, RunBars } from "../components/ui";
import { OverlapBadge } from "../overlaps/Overlaps";
import type { Detail } from "./camera";
import { CARD_HEAD, HEAD, PAD, ROW_H, type CardBox, type DistrictBox, type Point } from "./layout";
import { tint } from "./colors";
import { GroupIcon } from "./GroupFrame";
import { heatOf, type Heat, type ProjectNode } from "./model";

export type Selection =
  | { kind: "agent"; id: string }
  /** `terminal`: open on its Terminal tab, with a shell started if it has
   * none. A fresh value (`Date.now()`) each time it's asked for. */
  | { kind: "worktree"; id: string; terminal?: number }
  /** `issue`: open on that GitHub issue, in its Issues tab. */
  | { kind: "project"; id: string; issue?: number }
  /** The new-session form, for a project or a checkout; `task`: as one of
   * that task orchestrator's workers. */
  | { kind: "new"; project?: string; worktree?: string; fromNote?: FromNote; fromIssue?: FromIssue; task?: string }
  | { kind: "add-project" }
  /** A group: its orchestrator, projects and workers. */
  | { kind: "group"; id: string }
  /** The new-group form, with projects already picked. */
  | { kind: "new-group"; projects?: string[] }
  /** The new task orchestrator form, perhaps kept to some projects.
   * `lead`: led by that session instead of an orchestrator. */
  | { kind: "new-task"; projects?: string[]; lead?: string }
  | null;

/** Where a new session should start. */
export type Place = { project?: string; worktree?: string };

/** Asks for the actions menu of something on the map, at a point on screen. */
export type OpenMenu = (target: { kind: "agent" | "worktree" | "project"; id: string }, x: number, y: number) => void;

/** Asks for a branch's overlaps, at a point on screen. */
export type OpenOverlap = (worktreeId: string, x: number, y: number) => void;

/** Right-click, or a long press on a touch screen. */
const menuOn = (onMenu: OpenMenu, kind: "agent" | "worktree" | "project", id: string) => (e: ReactMouseEvent) => {
  e.preventDefault();
  e.stopPropagation();
  onMenu({ kind, id }, e.clientX, e.clientY);
};

/** The ⋯ button: the menu opens under it. */
const menuUnder = (onMenu: OpenMenu, kind: "agent" | "worktree" | "project", id: string) => (e: ReactMouseEvent) => {
  e.stopPropagation();
  const r = e.currentTarget.getBoundingClientRect();
  onMenu({ kind, id }, r.left, r.bottom + 4);
};

export const HEAT_LOOK: Record<Heat, { dot: string; edge: string; glow: string; text: string; fill: string; label: string }> = {
  needs: {
    dot: "bg-red",
    edge: "border-red/70",
    glow: "shadow-[0_0_70px_-6px_var(--red)]",
    text: "text-red",
    fill: "bg-red/30",
    label: "need you",
  },
  running: {
    dot: "bg-amber",
    edge: "border-amber/60",
    glow: "shadow-[0_0_60px_-12px_var(--amber)]",
    text: "text-amber",
    fill: "bg-amber/25",
    label: "working",
  },
  done: {
    dot: "bg-blue",
    edge: "border-blue/60",
    glow: "shadow-[0_0_50px_-14px_var(--blue)]",
    text: "text-blue",
    fill: "bg-blue/25",
    label: "done",
  },
  background: {
    dot: "bg-green",
    edge: "border-green/60",
    glow: "",
    text: "text-green",
    fill: "bg-green/20",
    label: "in background",
  },
  idle: { dot: "bg-muted/45", edge: "border-line", glow: "", text: "text-text", fill: "bg-surface-2", label: "idle" },
};

/** Idle this long, a session fades back. */
const STALE_MS = 3 * 24 * 3600 * 1000;

interface Props {
  node: ProjectNode;
  box: DistrictBox;
  pos: Point;
  labels?: string[];
  /** The linked machine it's on; none: this one. */
  machine?: Machine;
  /** The filter leaves it off: it's only on the map while it's selected. */
  ghost?: boolean;
  detail: Detail;
  selection: Selection;
  /** The tasks led by an ordinary session, by that session. */
  leads: Map<string, Group>;
  now: number;
  onSelect: (sel: Selection) => void;
  onNew: (place: Place) => void;
  onMenu: OpenMenu;
  onOverlap: OpenOverlap;
  onGrab: (e: ReactPointerEvent, projectId: string) => void;
  onFocus: (projectId: string) => void;
}

/** One project's region on the map. */
export const District = memo(function District({ node, box, pos, labels, machine, ghost, detail, selection, leads, now, onSelect, onNew, onMenu, onOverlap, onGrab, onFocus }: Props) {
  const look = HEAT_LOOK[node.heat];
  const far = detail === "far";
  const picked = selection?.kind === "project" && selection.id === node.project.id;
  // A machine that can't be reached: what it last sent, faded.
  const away = machine && !machine.online;
  const machineColor = machine?.color;
  return (
    <div className={`absolute ${ghost || away ? "opacity-55" : ""}`} style={{ left: pos.x, top: pos.y, width: box.w, height: box.h }}>
      {look.glow && (
        <div className={`pointer-events-none absolute inset-0 rounded-[30px] ${look.glow} ${node.heat === "needs" ? "map-breathe" : node.heat === "running" ? "map-breathe-slow" : ""}`} />
      )}
      <div className={`absolute inset-0 rounded-[30px] border-2 bg-surface/45 ${look.edge} ${picked ? "ring-4 ring-accent" : ""}`} />
      {/* Its machine's color, around the edge its status colors: as thick on
       * screen zoomed out, up to what keeps it off its neighbours. */}
      {machineColor && (
        <div
          className="pointer-events-none absolute inset-0 rounded-[30px]"
          style={{ outline: `clamp(4px, calc(3px / var(--k)), 16px) solid ${machineColor}`, outlineOffset: picked ? 4 : 0 }}
        />
      )}
      {/* Which machine it's on, as a tab on its edge: out of the header's way. */}
      {machine && !far && <MachineChip machine={machine} className="absolute -top-3 left-7 z-10 shadow-sm" />}

      <header
        onPointerDown={(e) => onGrab(e, node.project.id)}
        onClick={() => onSelect({ kind: "project", id: node.project.id })}
        onDoubleClick={() => onFocus(node.project.id)}
        onContextMenu={menuOn(onMenu, "project", node.project.id)}
        className="group absolute inset-x-0 top-0 flex cursor-grab items-center gap-3 active:cursor-grabbing"
        style={{ height: HEAD, paddingInline: PAD }}
        title="Click for the project · drag to move · double-click to zoom in · right-click for actions"
      >
        {!far && (
          <>
            <span className={`truncate text-[26px] font-semibold tracking-tight ${node.heat === "idle" ? "" : look.text}`}>
              {node.project.name}
            </span>
            {labels?.map((l) => (
              <span key={l} className="max-w-32 shrink-0 truncate rounded-full border border-line bg-surface px-2 py-0.5 text-xs text-muted">
                {l}
              </span>
            ))}
            {node.project.muted && <span className="rounded-full bg-surface-2 px-2 py-0.5 text-xs text-muted">muted</span>}
            {ghost && <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-xs text-muted">filtered out</span>}
            <Counts node={node} now={now} className="ml-auto text-[15px]" />
            <button
              onPointerDown={(e) => e.stopPropagation()}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onNew({ project: node.project.id });
              }}
              title={`New session in ${node.project.name}`}
              aria-label={`New session in ${node.project.name}`}
              className={`${node.counts.needs + node.counts.running + node.counts.done + node.apps ? "" : "ml-auto"} flex h-9 shrink-0 cursor-pointer items-center gap-1.5 rounded-xl border border-line bg-surface px-3 text-sm font-medium text-muted opacity-0 shadow-sm group-hover:opacity-100 hover:text-text focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100`}
            >
              <PlusIcon className="size-4" /> Session
            </button>
            <button
              onPointerDown={(e) => e.stopPropagation()}
              onDoubleClick={(e) => e.stopPropagation()}
              onClick={menuUnder(onMenu, "project", node.project.id)}
              title={`Actions for ${node.project.name}`}
              aria-label={`Actions for ${node.project.name}`}
              aria-haspopup="menu"
              className="grid size-9 shrink-0 cursor-pointer place-items-center rounded-xl border border-line bg-surface text-muted opacity-0 shadow-sm group-hover:opacity-100 hover:text-text focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
            >
              <DotsIcon className="size-4" />
            </button>
          </>
        )}
      </header>

      {node.worktrees.length > 0 &&
        box.cards.map((card) =>
          far ? (
            <FarCard key={card.node.worktree.id} card={card} />
          ) : (
            <Card
              key={card.node.worktree.id}
              card={card}
              detail={detail}
              selection={selection}
              leads={leads}
              now={now}
              onSelect={onSelect}
              onNew={onNew}
              onMenu={onMenu}
              onOverlap={onOverlap}
            />
          ),
        )}

      {far && <FarLabel node={node} machine={machine} width={box.w} now={now} />}
    </div>
  );
});

/** Zoomed out, the name and counts are drawn at a size that stays legible:
 * they divide by the zoom (`--k`, set on the world), up to what fits across
 * the region, so neighbours never run into each other. */
function FarLabel({ node, machine, width, now }: { node: ProjectNode; machine?: Machine; width: number; now: number }) {
  const look = HEAT_LOOK[node.heat];
  // Semibold sans runs about 0.6em a character.
  const fits = (width - 48) / (0.6 * Math.max(4, node.project.name.length));
  return (
    <div className="pointer-events-none absolute inset-0 grid place-items-center overflow-hidden rounded-[30px]">
      <div
        className="flex max-w-full flex-col items-center rounded-2xl bg-bg/75 text-center shadow-lg backdrop-blur-sm"
        style={{ padding: `min(calc(8px / var(--k)), ${fits * 0.4}px) min(calc(14px / var(--k)), ${fits * 0.6}px)`, gap: `min(calc(4px / var(--k)), ${fits * 0.2}px)` }}
      >
        <span
          className={`max-w-full truncate font-semibold tracking-tight ${node.heat === "idle" ? "" : look.text}`}
          style={{ fontSize: `min(calc(17px / var(--k)), ${fits}px)`, lineHeight: 1.15 }}
        >
          {node.project.name}
        </span>
        {machine && (
          <span className="flex max-w-full items-center gap-[0.3em] truncate text-muted" style={{ fontSize: `min(calc(12px / var(--k)), ${fits * 0.75}px)` }}>
            <MachineIcon className="size-[1em] shrink-0" color={machine.color} />
            {machine.name}
            {!machine.online && " · offline"}
          </span>
        )}
        <Counts node={node} now={now} style={{ fontSize: `min(calc(12px / var(--k)), ${fits * 0.75}px)` }} />
        <Colors node={node} style={{ fontSize: `min(calc(12px / var(--k)), ${fits * 0.75}px)` }} />
      </div>
    </div>
  );
}

/** The linked machine a project is on, beside its name, in its color. */
export function MachineChip({ machine, className = "" }: { machine: Machine; className?: string }) {
  return (
    <span
      className={`flex max-w-52 items-center gap-1.5 rounded-full border px-2 py-0.5 text-xs ${machine.online ? "border-line bg-surface text-muted" : "border-amber/50 bg-surface text-amber"} ${className}`}
      style={machine.color ? { borderColor: machine.color } : undefined}
      title={machine.online ? `On ${machine.name} (${machine.url})` : (machine.error ?? `${machine.name} can't be reached`)}
    >
      <MachineIcon className="size-3.5 shrink-0" color={machine.color} />
      <span className="truncate">{machine.name}</span>
      {!machine.online && <span className="shrink-0">· offline</span>}
    </span>
  );
}

export function MachineIcon({ className = "", color }: { className?: string; color?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className={className} style={color ? { color } : undefined} aria-hidden>
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M8 20h8M12 16v4" />
    </svg>
  );
}

/** Its worktrees' colors, once each: zoomed out, the label covers the
 * cards, so this is where you see which projects share a color. */
function Colors({ node, style }: { node: ProjectNode; style?: CSSProperties }) {
  const colors = [...new Set(node.worktrees.map((w) => w.worktree.color).filter((c): c is string => Boolean(c)))];
  if (colors.length === 0) return null;
  return (
    <span className="flex items-center gap-[0.4em]" style={style}>
      {colors.map((c) => (
        <span key={c} className="inline-block size-[0.9em] rounded-full" style={{ background: c }} />
      ))}
    </span>
  );
}

function Counts({ node, now, className = "", style }: { node: ProjectNode; now: number; className?: string; style?: CSSProperties }) {
  const shown = (["needs", "running", "done", "background"] as const).filter((h) => node.counts[h] > 0);
  if (shown.length === 0 && node.apps === 0) return null;
  const busy = longRunning(node.worktrees.flatMap((w) => w.agents), now);
  return (
    <span className={`flex items-center gap-[0.8em] font-medium ${className}`} style={style}>
      {shown.map((h) => (
        <span key={h} className={`flex items-center gap-[0.35em] ${HEAT_LOOK[h].text}`} title={`${node.counts[h]} ${HEAT_LOOK[h].label}`}>
          <span className={`inline-block size-[0.6em] rounded-full ${HEAT_LOOK[h].dot}`} />
          {node.counts[h]}
          {h === "running" && busy > 0 && (
            <span className="flex items-center gap-[0.15em] opacity-80" title={busyTitle(busy)}>
              <HourglassIcon className="size-[0.85em]" />
              {busy}
            </span>
          )}
        </span>
      ))}
      {node.apps > 0 && (
        <span className="flex items-center gap-[0.35em] text-green" title={node.apps === 1 ? "1 app running" : `${node.apps} apps running`}>
          <RunBars className="size-[0.75em]" />
          {node.apps}
        </span>
      )}
    </span>
  );
}

/** How many sessions are likely to keep working for a while yet. */
export function longRunning(agents: Agent[], now: number) {
  return agents.filter((a) => etaOf(a, now)?.long).length;
}

export function busyTitle(n: number) {
  return n === 1 ? "1 session is likely busy for 20 minutes or more" : `${n} sessions are likely busy for 20 minutes or more`;
}

function FarCard({ card }: { card: CardBox }) {
  const { heat, app } = card.node;
  const color = card.node.worktree.color;
  return (
    <div
      className={`absolute overflow-hidden rounded-2xl border-2 ${HEAT_LOOK[heat].fill} ${heat === "idle" && app ? APP_EDGE : HEAT_LOOK[heat].edge} ${
        heat === "running" ? "work-shimmer" : heat === "background" ? "work-shimmer work-green" : ""
      }`}
      style={{ left: card.x, top: card.y, width: card.w, height: card.h }}
    >
      {color && <div style={{ height: CARD_HEAD, background: color }} />}
      {/* Zoomed out the rows are gone: its app's bars are drawn big, in a corner the label leaves clear. */}
      {app && <RunBars className="absolute right-[6%] bottom-[10%] aspect-square h-[40%] max-h-28" />}
    </div>
  );
}

/** A card whose only news is its app running. */
const APP_EDGE = "border-green/60";

/** How wide a worktree's color runs down its card's left edge. */
const STRIPE = { near: 6, mid: 10 } as const;

function Card({
  card,
  detail,
  selection,
  leads,
  now,
  onSelect,
  onNew,
  onMenu,
  onOverlap,
}: {
  card: CardBox;
  detail: Detail;
  selection: Selection;
  leads: Map<string, Group>;
  now: number;
  onSelect: (sel: Selection) => void;
  onNew: (place: Place) => void;
  onMenu: OpenMenu;
  onOverlap: OpenOverlap;
}) {
  const { worktree, agents, app, heat, shared, sharedWithBranches } = card.node;
  const selected = selection?.kind === "worktree" && selection.id === worktree.id;
  const near = detail === "near";
  const { color } = worktree;
  const stripe = color ? STRIPE[near ? "near" : "mid"] : 0;
  return (
    <div
      className={`absolute overflow-hidden rounded-2xl border bg-surface shadow-sm ${
        selected ? "ring-3 ring-accent" : ""
      } ${heat === "idle" ? (app ? APP_EDGE : "border-line") : HEAT_LOOK[heat].edge}`}
      style={{ left: card.x, top: card.y, width: card.w, height: card.h, paddingLeft: stripe }}
    >
      {color && <div className="pointer-events-none absolute inset-y-0 left-0" style={{ width: stripe, background: color }} />}
      <div
        className="group flex items-center border-b border-line"
        style={{ height: CARD_HEAD, background: color ? tint(color, 15) : undefined }}
        onContextMenu={menuOn(onMenu, "worktree", worktree.id)}
      >
        <button
          onClick={() => onSelect({ kind: "worktree", id: worktree.id })}
          className={`flex h-full min-w-0 flex-1 items-center gap-2 px-3 text-left ${color ? "hover:bg-text/5" : "hover:bg-surface-2"}`}
        >
          <BranchIcon className={`${near ? "size-4" : "size-5"} ${color ? "" : "text-muted"}`} style={color ? { color } : undefined} />
          <span className={`min-w-0 flex-1 truncate font-mono ${near ? "text-[13px]" : "text-[19px]"}`}>
            {worktree.is_main ? "root" : worktree.branch}
          </span>
          {worktree.is_main && near && <span className="shrink-0 font-mono text-[11px] text-muted">{worktree.branch}</span>}
          {app && (
            <span className="flex shrink-0 items-center gap-1 text-green" title={`Running: ${app.run_command}`}>
              <RunBars className={near ? "size-3" : "size-5"} />
              {near && <span className="text-[11px] font-medium">running</span>}
            </span>
          )}
        </button>
        {shared > 0 && (
          <OverlapBadge files={shared} withBranches={sharedWithBranches} large={!near} onOpen={(x, y) => onOverlap(worktree.id, x, y)} />
        )}
        <button
          onClick={() => onNew({ worktree: worktree.id })}
          title={`New session in ${worktree.is_main ? "the root checkout" : worktree.branch}`}
          aria-label={`New session in ${worktree.branch}`}
          className={`mr-1.5 grid shrink-0 place-items-center rounded-lg text-muted opacity-0 group-hover:opacity-100 hover:bg-surface-2 hover:text-text focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100 ${
            near ? "size-7" : "size-9"
          }`}
        >
          <PlusIcon className={near ? "size-4" : "size-5"} />
        </button>
        <button
          onClick={menuUnder(onMenu, "worktree", worktree.id)}
          title="Actions: archive sessions, delete the worktree…"
          aria-label={`Actions for ${worktree.branch}`}
          aria-haspopup="menu"
          className={`mr-1.5 -ml-1 grid shrink-0 place-items-center rounded-lg text-muted opacity-0 group-hover:opacity-100 hover:bg-surface-2 hover:text-text focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100 ${
            near ? "size-7" : "size-9"
          }`}
        >
          <DotsIcon className={near ? "size-4" : "size-5"} />
        </button>
      </div>
      {agents.map((a) => (
        <Row key={a.id} agent={a} task={leads.get(a.id)} near={near} now={now} selected={selection?.kind === "agent" && selection.id === a.id} onSelect={onSelect} onMenu={onMenu} />
      ))}
      {agents.length === 0 && (
        <button
          onClick={() => onNew({ worktree: worktree.id })}
          onContextMenu={menuOn(onMenu, "worktree", worktree.id)}
          className={`group/empty flex w-full items-center gap-2 px-3 text-left text-muted hover:bg-surface-2 hover:text-text ${near ? "text-xs" : "text-base"}`}
          style={{ height: ROW_H }}
        >
          No sessions
          <span className="text-accent opacity-0 group-hover/empty:opacity-100 [@media(pointer:coarse)]:opacity-100">· start one</span>
        </button>
      )}
    </div>
  );
}

function Row({
  agent,
  task,
  near,
  now,
  selected,
  onSelect,
  onMenu,
}: {
  agent: Agent;
  /** The task it leads. */
  task?: Group;
  near: boolean;
  now: number;
  selected: boolean;
  onSelect: (sel: Selection) => void;
  onMenu: OpenMenu;
}) {
  const heat = heatOf(agent);
  const stale = heat === "idle" && now - agent.status_changed_at > STALE_MS;
  const eta = etaOf(agent, now);
  return (
    <button
      onClick={() => onSelect({ kind: "agent", id: agent.id })}
      onContextMenu={menuOn(onMenu, "agent", agent.id)}
      className={`flex w-full items-center gap-2.5 px-3 text-left hover:bg-surface-2 ${selected ? "bg-accent/15" : ""} ${
        stale ? "opacity-50" : ""
      } ${heat === "running" ? "work-sweep" : inBackground(agent) ? "work-sweep work-green" : ""}`}
      style={{ height: ROW_H, ...(near ? {} : { "--sweep": "3px" }) } as CSSProperties}
    >
      <Dot agent={agent} large={!near} />
      <div className="min-w-0 flex-1">
        <div className={`truncate font-medium ${near ? "text-[13.5px]" : "text-[19px]"} ${heat === "idle" ? "" : HEAT_LOOK[heat].text}`}>
          {agent.name}
        </div>
        {near && <div className="truncate text-[11.5px] text-muted">{agent.last_prompt ?? agent.kind}</div>}
      </div>
      {task && (
        <span className="flex max-w-[40%] shrink-0 items-center gap-1 text-accent" style={task.color ? { color: task.color } : undefined} title={`Leads the task “${task.name}”`}>
          <GroupIcon className={near ? "size-3.5" : "size-5"} />
          {near && <span className="truncate text-[11px] font-medium">leads</span>}
        </span>
      )}
      {near && <BackgroundNote agent={agent} className="text-[11px]" />}
      {near &&
        (eta ? (
          <span className={`shrink-0 text-[11px] ${eta.over ? "text-amber" : "text-muted"}`} title={eta.title}>
            {eta.text}
          </span>
        ) : (
          <span className="shrink-0 text-[11px] text-muted">{ago(agent.status_changed_at, now)}</span>
        ))}
      {!near && eta?.long && (
        <span className="flex shrink-0 items-center gap-1 text-[17px] text-amber" title={eta.title}>
          <HourglassIcon className="size-4.5" />
          {eta.over ? eta.elapsed : eta.guess}
        </span>
      )}
    </button>
  );
}

export function Dot({ agent, large }: { agent: Pick<Agent, "status" | "unseen" | "alive" | "background">; large?: boolean }) {
  const heat = heatOf(agent);
  const size = large ? "size-4" : "size-2.5";
  if (heat === "idle" && !agent.alive) return <span className={`${size} shrink-0 rounded-full border-2 border-muted/45`} />;
  return (
    <span
      className={`${size} shrink-0 rounded-full ${HEAT_LOOK[heat].dot} ${heat === "running" ? "work-spin" : inBackground(agent) ? "work-spin work-green" : ""}`}
      title={backgroundOf(agent)?.title}
      style={large ? ({ "--ring": "2px" } as CSSProperties) : undefined}
    />
  );
}

function PlusIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round">
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

function DotsIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="currentColor">
      <circle cx="5" cy="12" r="1.9" />
      <circle cx="12" cy="12" r="1.9" />
      <circle cx="19" cy="12" r="1.9" />
    </svg>
  );
}

function BranchIcon({ className, style }: { className?: string; style?: CSSProperties }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} style={style} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <circle cx="6" cy="5" r="2.2" />
      <circle cx="6" cy="19" r="2.2" />
      <circle cx="18" cy="8" r="2.2" />
      <path d="M6 7.2v9.6M18 10.2c0 4-6 3.5-11 6.6" />
    </svg>
  );
}
