import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { Team } from "./cards";

interface Drawn {
  id: string;
  color: string;
  /** To workers on the leader's own machine. */
  solid: string;
  /** To the ones work was sent to another machine for. */
  dashed: string;
  tips: string;
}

type Point = [number, number];

/** How many lines run beside each other in a gap before they share a lane. */
const LANES = 4;

/** Straight runs with rounded corners. */
function route(points: Point[]) {
  const p = points.map(([x, y]): Point => [Math.round(x), Math.round(y)]).filter((a, i, all) => i === 0 || a[0] !== all[i - 1][0] || a[1] !== all[i - 1][1]);
  const toward = (from: Point, to: Point): Point => {
    const length = Math.hypot(to[0] - from[0], to[1] - from[1]);
    const by = Math.min(6, length / 2) / length;
    return [from[0] + (to[0] - from[0]) * by, from[1] + (to[1] - from[1]) * by];
  };
  let d = `M${p[0].join(" ")}`;
  for (let i = 1; i < p.length - 1; i++) d += `L${toward(p[i], p[i - 1]).join(" ")}Q${p[i].join(" ")} ${toward(p[i], p[i + 1]).join(" ")}`;
  return `${d}L${p[p.length - 1].join(" ")}`;
}

/** Lines from an orchestrator to its workers, down the gaps between the
 * cards: behind them, so nothing is crossed out. `root` holds both, the
 * orchestrators marked `data-team` in a `data-strip`, the sessions `data-row`
 * on a `data-card`. */
export function Links({ root, teams }: { root: RefObject<HTMLDivElement | null>; teams: Team[] }) {
  const [drawn, setDrawn] = useState<Drawn[]>([]);
  const last = useRef("[]");

  const measure = () => {
    const el = root.current;
    const out: Drawn[] = [];
    const strip = el?.querySelector("[data-strip]");
    if (el && strip && teams.length > 0) {
      const from = el.getBoundingClientRect();
      const box = (e: Element) => {
        const r = e.getBoundingClientRect();
        return { x: r.left - from.left, y: r.top - from.top, w: r.width, h: r.height };
      };
      const under = box(strip);
      teams.forEach((team, i) => {
        const chip = el.querySelector(`[data-team="${CSS.escape(team.id)}"]`);
        if (!chip) return;
        const c = box(chip);
        const lane = i % LANES;
        const across = under.y + under.h + 7 + lane * 5;
        const solid: string[] = [];
        const dashed: string[] = [];
        const tips = new Set<string>();
        for (const post of team.posts) {
          for (const { agent } of post.rows) {
            const row = el.querySelector(`[data-row="${CSS.escape(agent.id)}"]`);
            const card = row?.closest("[data-card]");
            if (!row || !card) continue;
            const r = box(row);
            const edge = box(card).x;
            const y = r.y + Math.min(r.h / 2, 18);
            const down = edge - 6 - lane * 4;
            (post.sent ? dashed : solid).push(
              route([
                [c.x, c.y + c.h / 2],
                [c.x - 6, c.y + c.h / 2],
                [c.x - 6, across],
                [down, across],
                [down, y],
                [edge - 5, y],
              ]),
            );
            tips.add(`M${Math.round(edge)} ${Math.round(y)}l-7 -4.5v9z`);
          }
        }
        if (tips.size > 0) out.push({ id: team.id, color: team.color, solid: solid.join(""), dashed: dashed.join(""), tips: [...tips].join("") });
      });
    }
    const key = JSON.stringify(out);
    if (key === last.current) return;
    last.current = key;
    setDrawn(out);
  };
  const again = useRef(measure);
  again.current = measure;

  // Any change to the page can move a card, so look after each; and once
  // more when the room changes size without one.
  useLayoutEffect(() => again.current());
  useEffect(() => {
    if (!root.current) return;
    const watch = new ResizeObserver(() => again.current());
    watch.observe(root.current);
    return () => watch.disconnect();
  }, [root]);

  if (drawn.length === 0) return null;
  return (
    <svg aria-hidden className="pointer-events-none absolute inset-0 -z-10 size-full overflow-visible" fill="none" strokeWidth="2">
      {drawn.map((d) => (
        <g key={d.id} stroke={d.color}>
          {d.solid && <path d={d.solid} />}
          {d.dashed && <path d={d.dashed} strokeDasharray="6 4" />}
          <path d={d.tips} fill={d.color} stroke="none" />
        </g>
      ))}
    </svg>
  );
}
