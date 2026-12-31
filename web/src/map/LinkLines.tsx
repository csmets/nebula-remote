import { memo, type CSSProperties } from "react";
import { Dot } from "./District";
import { GroupIcon, orchestratorState } from "./GroupFrame";
import { HUB_H, HUB_W, type Hub, type Link } from "./links";
import { tint } from "./colors";

/** The lines from each task's or group's leader to its workers, over the
 * projects, in the task's color. With something selected, the lines it's part
 * of (`focus`) stand out and the rest fade. Widths divide by the zoom
 * (`--k`), so a line is as easy to follow zoomed out. */
export const LinkLines = memo(function LinkLines({
  links,
  hubs,
  focus,
  onSelect,
}: {
  links: Link[];
  hubs: Hub[];
  focus: Set<string>;
  onSelect: (groupId: string) => void;
}) {
  const look = (group: string) => (focus.size === 0 ? 0.6 : focus.has(group) ? 1 : 0.15);
  return (
    <>
      <svg className="pointer-events-none absolute top-0 left-0 size-px overflow-visible" fill="none" aria-hidden>
        {links.map((l) => (
          <g key={l.key} opacity={look(l.group)} style={{ color: l.color ?? "var(--accent)" }}>
            <path d={l.path} stroke="currentColor" strokeLinecap="round" className={l.running ? "map-link map-link-flow" : "map-link"} />
            <path
              d="M0 0L-10 -5.5L-10 5.5Z"
              fill="currentColor"
              style={{ transform: `translate(${l.tip.x}px, ${l.tip.y}px) rotate(${l.angle}deg) scale(calc(1 / var(--k)))` }}
            />
          </g>
        ))}
      </svg>
      {hubs.map((h) => (
        <HubSign key={h.group.id} hub={h} opacity={focus.size > 0 && !focus.has(h.group.id) ? 0.4 : 1} onSelect={onSelect} />
      ))}
    </>
  );
});

/** A task on the map whose leader isn't: what its lines start at. */
function HubSign({ hub, opacity, onSelect }: { hub: Hub; opacity: number; onSelect: (groupId: string) => void }) {
  const { group, leader } = hub;
  const color = group.color ?? "var(--accent)";
  const state = orchestratorState(leader);
  return (
    <button
      onClick={() => onSelect(group.id)}
      title={`${group.name}: ${group.lead ? "led by a session" : "orchestrator"} ${state.text}`}
      className="absolute flex items-center gap-2 rounded-full border-2 bg-surface px-4 text-left shadow-md"
      style={
        {
          left: hub.x,
          top: hub.y,
          width: HUB_W,
          height: HUB_H,
          opacity,
          borderColor: color,
          backgroundImage: `linear-gradient(${tint(color, 12)}, ${tint(color, 12)})`,
          // Zoomed out it grows to stay legible, up to a point.
          transform: "scale(clamp(1, calc(0.5 / var(--k)), 2.5))",
          transformOrigin: "50% 0",
        } as CSSProperties
      }
    >
      <span className="flex" style={{ color }}>
        <GroupIcon className="size-5" />
      </span>
      <span className="min-w-0 flex-1 truncate text-base font-medium">{group.name}</span>
      {leader ? <Dot agent={leader} /> : <span className="size-2.5 shrink-0 rounded-full border-2 border-muted/45" />}
    </button>
  );
}
