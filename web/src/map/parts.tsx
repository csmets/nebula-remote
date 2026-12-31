import type { CSSProperties, MouseEvent as ReactMouseEvent } from "react";
import type { FromIssue } from "../issues/Issues";
import type { FromNote } from "../notes/Notes";
import { backgroundOf, etaOf, inBackground, type Agent, type Machine } from "../api";
import { heatOf, type Heat } from "./model";

// What the map's views and its panel share: what can be selected, how each
// state looks, and the small parts drawn in many places.

/** The tabs of a project's panel. */
export type ProjectTab = "branches" | "notes" | "rules" | "issues" | "reviews";

export type Selection =
  | { kind: "agent"; id: string }
  /** `terminal`: open on its Terminal tab, with a shell started if it has
   * none. A fresh value (`Date.now()`) each time it's asked for. */
  | { kind: "worktree"; id: string; terminal?: number }
  /** `issue`: open on that GitHub issue, in its Issues tab; `tab`: on that tab. */
  | { kind: "project"; id: string; issue?: number; tab?: ProjectTab }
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
export const menuOn = (onMenu: OpenMenu, kind: "agent" | "worktree" | "project", id: string) => (e: ReactMouseEvent) => {
  e.preventDefault();
  e.stopPropagation();
  onMenu({ kind, id }, e.clientX, e.clientY);
};

/** The ⋯ button: the menu opens under it. */
export const menuUnder = (onMenu: OpenMenu, kind: "agent" | "worktree" | "project", id: string) => (e: ReactMouseEvent) => {
  e.stopPropagation();
  const r = e.currentTarget.getBoundingClientRect();
  onMenu({ kind, id }, r.left, r.bottom + 4);
};

export const HEAT_LOOK: Record<Heat, { dot: string; text: string; label: string }> = {
  needs: {
    dot: "bg-red",
    text: "text-red",
    label: "need you",
  },
  running: {
    dot: "bg-amber",
    text: "text-amber",
    label: "working",
  },
  done: {
    dot: "bg-blue",
    text: "text-blue",
    label: "done",
  },
  background: {
    dot: "bg-green",
    text: "text-green",
    label: "in background",
  },
  idle: { dot: "bg-muted/45", text: "text-text", label: "idle" },
};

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

/** What the orchestrator is doing, in a word. */
export function orchestratorState(agent: Agent | null): { text: string; className: string } {
  if (!agent) return { text: "not started", className: "text-muted" };
  const heat = heatOf(agent);
  if (heat === "needs") return { text: "needs you", className: HEAT_LOOK.needs.text };
  if (heat === "running") return { text: "working", className: HEAT_LOOK.running.text };
  if (heat === "done") return { text: "answered", className: HEAT_LOOK.done.text };
  if (heat === "background") return { text: "in background", className: HEAT_LOOK.background.text };
  return { text: "ready", className: "text-muted" };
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

/** How many sessions are likely to keep working for a while yet. */
export function longRunning(agents: Agent[], now: number) {
  return agents.filter((a) => etaOf(a, now)?.long).length;
}

export function busyTitle(n: number) {
  return n === 1 ? "1 session is likely busy for 20 minutes or more" : `${n} sessions are likely busy for 20 minutes or more`;
}

export function GroupIcon({ className = "size-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" strokeLinecap="round">
      <rect x="3" y="4" width="8" height="7" rx="1.5" />
      <rect x="13" y="4" width="8" height="7" rx="1.5" />
      <rect x="8" y="14" width="8" height="7" rx="1.5" />
      <path d="M7 11v1.5h10V11M12 12.5V14" />
    </svg>
  );
}

export function PlusIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round">
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

export function DotsIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="currentColor">
      <circle cx="5" cy="12" r="1.9" />
      <circle cx="12" cy="12" r="1.9" />
      <circle cx="19" cy="12" r="1.9" />
    </svg>
  );
}

export function BranchIcon({ className, style }: { className?: string; style?: CSSProperties }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} style={style} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <circle cx="6" cy="5" r="2.2" />
      <circle cx="6" cy="19" r="2.2" />
      <circle cx="18" cy="8" r="2.2" />
      <path d="M6 7.2v9.6M18 10.2c0 4-6 3.5-11 6.6" />
    </svg>
  );
}
