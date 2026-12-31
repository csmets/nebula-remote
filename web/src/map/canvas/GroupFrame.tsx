import { memo, type PointerEvent as ReactPointerEvent } from "react";
import type { Agent } from "../../api";
import { heatOf } from "../model";
import { Dot, GroupIcon, orchestratorState } from "../parts";
import type { Detail } from "./camera";
import { GROUP_HEAD, type Rect } from "./layout";
import type { GroupNode } from "./nodes";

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
