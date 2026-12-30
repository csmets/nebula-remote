import { memo, type PointerEvent as ReactPointerEvent } from "react";
import type { Agent } from "../api";
import type { Detail } from "./camera";
import { Dot, HEAT_LOOK } from "./District";
import { GROUP_HEAD, type Rect } from "./layout";
import { heatOf, type GroupNode } from "./model";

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

/** A group on the map: a frame around its projects, and a header band with
 * its name, its orchestrator and its workers. Only the header takes the
 * pointer: inside the frame, the map pans as anywhere else. */
export const GroupFrame = memo(function GroupFrame({
  node,
  frame,
  detail,
  selected,
  onSelect,
  onGrab,
  onFocus,
}: {
  node: GroupNode;
  frame: Rect;
  detail: Detail;
  selected: boolean;
  onSelect: (id: string) => void;
  onGrab: (e: ReactPointerEvent, groupId: string) => void;
  onFocus: (id: string) => void;
}) {
  const { group, orchestrator, workers } = node;
  const far = detail === "far";
  const state = orchestratorState(orchestrator);
  const orchestratorHeat = orchestrator ? heatOf(orchestrator) : "idle";
  return (
    <div className="pointer-events-none absolute" style={{ left: frame.x, top: frame.y, width: frame.w, height: frame.h }}>
      <div
        className={`absolute inset-0 rounded-[44px] border-[3px] border-dashed bg-accent/[0.045] ${
          selected ? "border-accent" : "border-accent/40"
        } ${orchestratorHeat === "needs" ? "map-breathe" : ""}`}
      />
      <header
        onPointerDown={(e) => onGrab(e, group.id)}
        onClick={() => onSelect(group.id)}
        onDoubleClick={() => onFocus(group.id)}
        className="group pointer-events-auto absolute inset-x-0 top-0 flex cursor-grab items-center gap-4 rounded-t-[44px] px-8 hover:bg-accent/[0.06] active:cursor-grabbing"
        style={{ height: GROUP_HEAD }}
        title="Click for the group and its orchestrator · drag to move the group · double-click to zoom in"
      >
        {!far && (
          <>
            <GroupIcon className="size-8 text-accent" />
            <span className="truncate text-[30px] font-semibold tracking-tight">{group.name}</span>
            <span className={`flex shrink-0 items-center gap-2 rounded-full border border-line bg-surface px-3.5 py-1.5 text-[15px] shadow-sm ${state.className}`}>
              {orchestrator ? <Dot agent={orchestrator} /> : <span className="size-2.5 rounded-full border-2 border-muted/45" />}
              <span className="font-medium text-text">Orchestrator</span>
              {state.text}
            </span>
            <Workers workers={workers} />
          </>
        )}
      </header>
      {far && (
        <div className="absolute inset-x-0 bottom-full flex justify-center overflow-visible">
          <span
            className="max-w-full truncate rounded-2xl bg-accent/15 font-semibold tracking-tight text-accent"
            style={{
              fontSize: `min(calc(18px / var(--k)), ${(frame.w - 40) / (0.6 * Math.max(4, group.name.length))}px)`,
              padding: "0.15em 0.6em",
              marginBottom: "0.3em",
            }}
          >
            {group.name}
          </span>
        </div>
      )}
    </div>
  );
});

function Workers({ workers }: { workers: Agent[] }) {
  if (workers.length === 0) return <span className="ml-auto shrink-0 text-[15px] text-muted">no workers yet</span>;
  return (
    <span className="ml-auto flex shrink-0 items-center gap-1.5 text-[15px] text-muted">
      {workers.slice(0, 10).map((a) => (
        <Dot key={a.id} agent={a} />
      ))}
      <span className="ml-1">
        {workers.length} worker{workers.length === 1 ? "" : "s"}
      </span>
    </span>
  );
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
