import type { Agent, Group, Tree } from "../../api";
import { heatOf } from "../model";
import { CARD_HEAD, GROUP_HEAD, ROW_H, type Point, type Rect } from "./layout";

/** One end of a line, and the way the line leaves it. */
interface End extends Point {
  dx: number;
  dy: number;
}

/** A line on the map, from whoever leads a task or a group to one of its
 * workers. */
export interface Link {
  key: string;
  group: string;
  color: string | null;
  /** The curve, as an SVG path. */
  path: string;
  /** Its arrow's tip, and the way it points, in degrees. */
  tip: Point;
  angle: number;
  /** The worker is mid-turn: the line moves. */
  running: boolean;
}

/** A task whose leader has no card on the map: a sign of its own, for its
 * lines to start at. */
export interface Hub extends Point {
  group: Group;
  leader: Agent | null;
}

export const HUB_W = 240;
export const HUB_H = 44;
/** How far under a project its hub sits: inside the space between projects. */
const HUB_DROP = 22;

/** Where things are on the map; null when they aren't on it. */
export interface Places {
  card: (worktreeId: string) => Rect | null;
  /** The region of the project a worktree is in. */
  district: (worktreeId: string) => Rect | null;
  /** A group's frame. */
  frame: (groupId: string) => Rect | null;
}

const middle = (r: Rect) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
const side = (r: Rect, right: boolean): End => ({ x: right ? r.x + r.w : r.x, y: r.y + r.h / 2, dx: right ? 1 : -1, dy: 0 });

/** Which sides of two rows a line joins: the ones facing each other, or
 * both right ones when one is above the other. */
function facing(a: Rect, b: Rect): [End, End] {
  if (b.x >= a.x + a.w) return [side(a, true), side(b, false)];
  if (b.x + b.w <= a.x) return [side(a, false), side(b, true)];
  return [side(a, true), side(b, true)];
}

/** The curve between two ends, and the way it arrives, in degrees. A line
 * between level rows arcs over what's in between, the further the higher:
 * straight, it would strike through the names there, and lie on the lines
 * to nearer workers. */
function curve(a: End, b: End): { path: string; angle: number } {
  const [w, h] = [Math.abs(b.x - a.x), Math.abs(b.y - a.y)];
  const reach = Math.min(360, Math.max(40, Math.hypot(w, h) * 0.4));
  const across = a.dx !== 0 && a.dx === -b.dx;
  const rise = across ? Math.min(600, 0.3 * Math.max(0, w - 1.5 * h)) : 0;
  const pull = (e: End) => ({ x: Math.round(e.x + e.dx * reach), y: Math.round(e.y + e.dy * reach - rise) });
  const [p, q] = [pull(a), pull(b)];
  return {
    path: `M${Math.round(a.x)} ${Math.round(a.y)}C${p.x} ${p.y} ${q.x} ${q.y} ${Math.round(b.x)} ${Math.round(b.y)}`,
    angle: Math.round((Math.atan2(b.y - q.y, b.x - q.x) * 180) / Math.PI),
  };
}

/** Every line on the map, and the hubs some start at. */
export function buildLinks(tree: Tree, at: Places): { links: Link[]; hubs: Hub[] } {
  const agents = new Map(tree.agents.map((a) => [a.id, a]));
  // Rows are drawn in the order the sessions were made.
  const rows = new Map<string, string[]>();
  for (const a of [...tree.agents].sort((x, y) => x.id.localeCompare(y.id))) {
    const list = rows.get(a.worktree_id);
    if (list) list.push(a.id);
    else rows.set(a.worktree_id, [a.id]);
  }
  const rowOf = (a: Agent): Rect | null => {
    const card = at.card(a.worktree_id);
    if (!card) return null;
    return { x: card.x, y: card.y + CARD_HEAD + rows.get(a.worktree_id)!.indexOf(a.id) * ROW_H, w: card.w, h: ROW_H };
  };

  const links: Link[] = [];
  const hubs: Hub[] = [];
  /** How many hubs each project has under it already, by its corner. */
  const under = new Map<string, number>();
  for (const group of tree.groups) {
    const leader = (group.orchestrator && agents.get(group.orchestrator)) || null;
    const workers = group.workers.flatMap((id) => {
      const agent = agents.get(id);
      const row = agent && agent !== leader ? rowOf(agent) : null;
      return agent && row ? [{ agent, row }] : [];
    });
    if (workers.length === 0) continue;

    const own = leader && rowOf(leader);
    const frame = own || group.kind === "task" ? null : at.frame(group.id);
    let hub: Hub | null = null;
    if (!own && !frame) {
      // Under its first worker's project, so it stays put as others come.
      const d = at.district(workers[0].agent.worktree_id);
      if (!d) continue;
      const spot = `${d.x},${d.y}`;
      const n = under.get(spot) ?? 0;
      under.set(spot, n + 1);
      hub = { group, leader, x: d.x + 20 + n * (HUB_W + 16), y: d.y + d.h + HUB_DROP };
      hubs.push(hub);
    }
    for (const { agent, row } of workers) {
      let ends: [End, End];
      if (own) {
        ends = facing(own, row);
      } else if (frame) {
        // Down from the group's header, just outside the card.
        ends = [{ x: row.x - 9, y: frame.y + GROUP_HEAD, dx: 0, dy: 1 }, side(row, false)];
      } else {
        const x = hub!.x + HUB_W / 2;
        const above = row.y < hub!.y;
        ends = [{ x, y: hub!.y + (above ? 4 : HUB_H - 4), dx: 0, dy: above ? -1 : 1 }, side(row, middle(row).x < x)];
      }
      const [from, to] = ends;
      links.push({
        key: `${group.id}:${agent.id}`,
        group: group.id,
        color: group.color,
        ...curve(from, to),
        tip: { x: to.x, y: to.y },
        running: heatOf(agent) === "running",
      });
    }
  }
  return { links, hubs };
}
