import type { MouseEvent as ReactMouseEvent, ReactNode } from "react";
import { HourglassIcon, RunBars } from "../components/ui";
import { etaOf, type Machine } from "../api";
import { OverlapBadge } from "../overlaps/Overlaps";
import type { Spare } from "./cards";
import { ColorDot } from "./colors";
import { BranchIcon, Dot, DotsIcon, GroupIcon, MachineIcon, menuOn, menuUnder, PlusIcon, type OpenMenu, type OpenOverlap } from "./parts";
import { useHover } from "./Rail";
import { branchName, stateOf, type Row } from "./rows";

/** Work handed to another machine: an arrow into a screen. */
export function SentIcon({ className = "size-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <rect x="9" y="6" width="13" height="9" rx="1.5" />
      <path d="M8 18.5h15M1 10.5h5M4 8l2.5 2.5L4 13" />
    </svg>
  );
}

/** Which machine a session is on, when that's news. */
export function Whereabouts({ machine, sent }: { machine?: Machine; sent: boolean }) {
  if (!machine && !sent) return null;
  const name = machine?.name ?? "this machine";
  return (
    <span
      className={`flex max-w-32 shrink-0 items-center gap-1 ${sent ? "text-text" : ""}`}
      title={`${sent ? `Sent to ${name} by its orchestrator` : `On ${name}`}${machine && !machine.online ? ", which can't be reached" : ""}`}
    >
      {sent ? <SentIcon /> : <MachineIcon className="size-3.5 shrink-0" color={machine?.color} />}
      <span className="truncate">{name}</span>
    </span>
  );
}

/** The task or group a session is part of. */
function TeamMark({ row, within }: { row: Row; within?: string }) {
  const { team, leads, agent } = row;
  if (team && team.id === within && !leads) return null;
  if (!team) {
    if (!agent.led_by) return null;
    return (
      <span className="max-w-36 shrink-0 truncate" title={`Led by ${agent.led_by.task}, on ${agent.led_by.machine}`}>
        for {agent.led_by.task}
      </span>
    );
  }
  const color = (team.kind === "task" && team.color) || "var(--accent)";
  return (
    <span className="flex max-w-36 min-w-0 shrink-0 items-center gap-1.5" title={leads ? `Leads ${team.name}` : `Works for ${team.name}`}>
      {leads ? (
        <span style={{ color }}>
          <GroupIcon className="size-3.5" />
        </span>
      ) : (
        <span className="size-2 shrink-0 rounded-xs" style={{ background: color }} />
      )}
      <span className="truncate">{leads ? `Leads ${team.name}` : team.name}</span>
    </span>
  );
}

/** The ⋯ that comes up over a line's end as you point at it. */
function More({ label, onClick }: { label: string; onClick: (e: ReactMouseEvent) => void }) {
  return (
    <button
      onClick={onClick}
      title={label}
      aria-label={label}
      aria-haspopup="menu"
      className="absolute top-1 right-1 grid size-7 place-items-center rounded-lg bg-surface-2 text-muted opacity-0 group-hover:opacity-100 hover:text-text focus-visible:opacity-100 [@media(hover:none)]:hidden"
    >
      <DotsIcon className="size-4" />
    </button>
  );
}

const line = "flex min-w-0 flex-1 gap-2.5 rounded-lg px-2 py-2.5 text-left lg:py-[7px]";

/** A session on its project's card: what it is, how it's going, its branch,
 * and the machine and task when those are news. */
export function SessionRow({
  row,
  within,
  now,
  selected,
  lit,
  onOpen,
  onMenu,
  onOverlap,
  onHover,
}: {
  row: Row;
  /** The task or group whose sessions these all are: it needn't say so. */
  within?: string;
  now: number;
  selected: boolean;
  /** Pointed at somewhere else: in the left list, or by a search. */
  lit: boolean;
  onOpen: (agentId: string) => void;
  onMenu: OpenMenu;
  onOverlap: OpenOverlap;
  onHover: (agentId: string | null) => void;
}) {
  const { agent, worktree, app, shared, sharedWithBranches } = row;
  const state = stateOf(agent, now);
  const long = etaOf(agent, now)?.long;
  const team = row.team?.kind === "task" ? row.team.color : null;
  return (
    <div
      data-row={agent.id}
      {...useHover(agent.id, onHover)}
      onContextMenu={menuOn(onMenu, "agent", agent.id)}
      className={`group relative flex items-center rounded-lg hover:bg-surface-2 ${selected ? "bg-surface-2 ring-2 ring-accent" : lit ? "bg-surface-2" : ""} ${
        row.machine && !row.machine.online ? "opacity-55" : ""
      }`}
    >
      <button onClick={() => onOpen(agent.id)} aria-current={selected || undefined} className={line}>
        <span className="mt-[5px] flex">
          <Dot agent={agent} />
        </span>
        <span className="min-w-0 flex-1">
          <span className="flex items-baseline gap-2.5">
            <span className={`min-w-0 flex-1 truncate text-sm font-medium ${row.heat === "needs" ? "text-red" : ""}`}>{agent.name}</span>
            <span className={`flex shrink-0 items-center gap-1 text-xs ${state.className}`} title={state.title}>
              {long && <HourglassIcon className="size-3" />}
              {state.text}
            </span>
          </span>
          <span className="flex items-center gap-2.5 text-xs text-muted">
            <span className="flex min-w-0 flex-1 items-center gap-1.5">
              {worktree.color !== team && <ColorDot color={worktree.color} className="size-2" />}
              <span className="truncate font-mono" title={worktree.branch}>
                {branchName(worktree)}
              </span>
              {app && <RunBars className="size-3 text-green" title={`Running: ${app.run_command}`} />}
            </span>
            <Whereabouts machine={row.machine} sent={row.sent} />
            <TeamMark row={row} within={within} />
          </span>
          {row.heat !== "idle" && agent.last_prompt && <span className="mt-1 hidden text-[13px] leading-snug text-muted @min-[1400px]:line-clamp-2">{agent.last_prompt}</span>}
        </span>
      </button>
      {shared > 0 && row.heat !== "idle" && <OverlapBadge files={shared} withBranches={sharedWithBranches} onOpen={(x, y) => onOverlap(worktree.id, x, y)} />}
      <More label={`Actions for ${agent.name}`} onClick={menuUnder(onMenu, "agent", agent.id)} />
    </div>
  );
}

/** A worktree on its own line: one without a session, to start one in, or
 * one whose app runs with nobody at work there. */
export function SpareRow({
  spare,
  selected,
  onOpen,
  onNew,
  onMenu,
  onOverlap,
}: {
  spare: Spare;
  selected: boolean;
  onOpen: (worktreeId: string) => void;
  onNew: (worktreeId: string) => void;
  onMenu: OpenMenu;
  onOverlap: OpenOverlap;
}) {
  const { worktree, app, shared, sharedWithBranches } = spare;
  const name = branchName(worktree);
  let note: ReactNode = "no sessions";
  if (app)
    note = (
      <span className="flex items-center gap-1.5 text-green" title={`Running: ${app.run_command}`}>
        <RunBars className="size-3" /> running
      </span>
    );
  return (
    <div
      data-worktree={worktree.id}
      onContextMenu={menuOn(onMenu, "worktree", worktree.id)}
      className={`group relative flex items-center rounded-lg hover:bg-surface-2 ${selected ? "bg-surface-2 ring-2 ring-accent" : ""} ${
        spare.machine && !spare.machine.online ? "opacity-55" : ""
      }`}
    >
      <button onClick={() => onOpen(worktree.id)} className={`${line} items-center text-xs text-muted`}>
        <BranchIcon className="-mx-0.5 size-3.5" style={worktree.color ? { color: worktree.color } : undefined} />
        <span className="min-w-0 flex-1 truncate font-mono" title={worktree.branch}>
          {name}
        </span>
        <Whereabouts machine={spare.machine} sent={false} />
        {note}
      </button>
      {shared > 0 && <OverlapBadge files={shared} withBranches={sharedWithBranches} onOpen={(x, y) => onOverlap(worktree.id, x, y)} />}
      <button
        onClick={() => onNew(worktree.id)}
        title={`New session in ${name}`}
        aria-label={`New session in ${name}`}
        className="mr-1 grid size-10 shrink-0 place-items-center rounded-lg text-muted hover:text-text lg:size-7"
      >
        <PlusIcon className="size-3.5" />
      </button>
    </div>
  );
}
