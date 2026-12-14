import type { ProjectNode, WorktreeNode } from "./model";

/** World units are CSS pixels at 100% zoom. Sizes never depend on the zoom
 * or on statuses, so nothing moves while you look at it. */
export const CARD_W = 300;
export const CARD_HEAD = 46;
export const ROW_H = 48;
export const CARD_FOOT = 8;
export const GAP = 18;
export const PAD = 22;
export const HEAD = 70;

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface CardBox extends Rect {
  node: WorktreeNode;
}

/** A project's region: its size, and its worktree cards relative to it. */
export interface DistrictBox {
  w: number;
  h: number;
  cards: CardBox[];
}

export function cardHeight(node: WorktreeNode) {
  return CARD_HEAD + Math.max(1, node.agents.length) * ROW_H + CARD_FOOT;
}

/** Cards in up to three columns, each card into the shortest one. */
export function layoutDistrict(node: ProjectNode): DistrictBox {
  const n = Math.max(1, node.worktrees.length);
  const cols = Math.min(3, Math.ceil(Math.sqrt(n)));
  const heights = new Array(cols).fill(0);
  const cards: CardBox[] = [];
  for (const wt of node.worktrees) {
    const col = heights.indexOf(Math.min(...heights));
    const h = cardHeight(wt);
    cards.push({ node: wt, x: PAD + col * (CARD_W + GAP), y: HEAD + heights[col], w: CARD_W, h });
    heights[col] += h + GAP;
  }
  const inner = Math.max(0, Math.max(...heights) - GAP);
  return { w: PAD * 2 + cols * CARD_W + (cols - 1) * GAP, h: HEAD + inner + PAD, cards };
}

export interface Point {
  x: number;
  y: number;
}

/** Where each project sits, by project id. */
export type Positions = Record<string, Point>;

const ROW_WIDTH = 2800;
const SPACING = 90;

/** Places the projects that have no saved spot, busiest first, in rows
 * under whatever is already placed. Returns every position. */
export function placeMissing(nodes: ProjectNode[], boxes: Map<string, DistrictBox>, saved: Positions): Positions {
  const out: Positions = { ...saved };
  const missing = nodes.filter((n) => !out[n.project.id]).sort((a, b) => b.last - a.last);
  if (missing.length === 0) return out;

  const placed = nodes.filter((n) => out[n.project.id]);
  let left = 0;
  let top = 0;
  if (placed.length > 0) {
    left = Math.min(...placed.map((n) => out[n.project.id].x));
    top = Math.max(...placed.map((n) => out[n.project.id].y + (boxes.get(n.project.id)?.h ?? 0))) + SPACING * 2;
  }
  let x = left;
  let rowHeight = 0;
  for (const n of missing) {
    const box = boxes.get(n.project.id)!;
    if (x > left && x + box.w > left + ROW_WIDTH) {
      x = left;
      top += rowHeight + SPACING;
      rowHeight = 0;
    }
    out[n.project.id] = { x, y: top };
    x += box.w + SPACING;
    rowHeight = Math.max(rowHeight, box.h);
  }
  return out;
}

export function bounds(rects: Rect[]): Rect | null {
  if (rects.length === 0) return null;
  const x = Math.min(...rects.map((r) => r.x));
  const y = Math.min(...rects.map((r) => r.y));
  const right = Math.max(...rects.map((r) => r.x + r.w));
  const bottom = Math.max(...rects.map((r) => r.y + r.h));
  return { x, y, w: right - x, h: bottom - y };
}

/** A group's frame: room around its projects, and its header band above. */
export const GROUP_PAD = 36;
export const GROUP_HEAD = 92;

export function groupFrame(members: Rect[]): Rect | null {
  const b = bounds(members);
  if (!b) return null;
  return { x: b.x - GROUP_PAD, y: b.y - GROUP_PAD - GROUP_HEAD, w: b.w + GROUP_PAD * 2, h: b.h + GROUP_PAD * 2 + GROUP_HEAD };
}

/** Lays a new group's projects side by side, under everything else on the
 * map, so its frame holds them and nothing else. */
export function packGroup(members: string[], boxes: Map<string, DistrictBox>, positions: Positions, others: string[]): Positions {
  const out: Positions = { ...positions };
  const placed = members.filter((id) => boxes.has(id));
  if (placed.length === 0) return out;
  const rest = bounds(
    others.filter((id) => out[id] && boxes.has(id)).map((id) => ({ ...out[id], w: boxes.get(id)!.w, h: boxes.get(id)!.h })),
  );
  const first = out[placed[0]];
  let x = rest ? rest.x : (first?.x ?? 0);
  const y = rest ? rest.y + rest.h + SPACING * 2 + GROUP_HEAD + GROUP_PAD : (first?.y ?? 0);
  for (const id of placed) {
    out[id] = { x, y };
    x += boxes.get(id)!.w + SPACING;
  }
  return out;
}

/** A project that joined a group later: to the right of the others. */
export function placeBeside(id: string, members: string[], boxes: Map<string, DistrictBox>, positions: Positions): Positions {
  const box = bounds(
    members.filter((m) => m !== id && positions[m] && boxes.has(m)).map((m) => ({ ...positions[m], w: boxes.get(m)!.w, h: boxes.get(m)!.h })),
  );
  if (!box) return positions;
  return { ...positions, [id]: { x: box.x + box.w + SPACING, y: box.y } };
}

/** After a group's projects change size (a worktree opens, so a project
 * grows a column), moves members that now overlap: each one, left to
 * right, steps away from the one it hits until it clears the ones before
 * it, right if it sits more beside that one than below it, else down.
 * Members that don't overlap stay put. */
export function spreadGroup(members: string[], boxes: Map<string, DistrictBox>, positions: Positions): Positions {
  const rect = (id: string, at: Point) => ({ ...at, w: boxes.get(id)!.w, h: boxes.get(id)!.h });
  const ids = members.filter((id) => positions[id] && boxes.has(id));
  ids.sort((a, b) => positions[a].x - positions[b].x || positions[a].y - positions[b].y);
  const out: Positions = { ...positions };
  const done: Rect[] = [];
  for (const id of ids) {
    let r = rect(id, out[id]);
    for (let hit = done.find((d) => near(d, r)); hit; hit = done.find((d) => near(d, r))) {
      r = r.x - hit.x >= r.y - hit.y ? { ...r, x: hit.x + hit.w + SPACING } : { ...r, y: hit.y + hit.h + SPACING };
    }
    if (r.x !== out[id].x || r.y !== out[id].y) out[id] = { x: r.x, y: r.y };
    done.push(r);
  }
  return out;
}

/** Overlapping, or closer than a card gap. */
function near(a: Rect, b: Rect) {
  return a.x < b.x + b.w + GAP && b.x < a.x + a.w + GAP && a.y < b.y + b.h + GAP && b.y < a.y + a.h + GAP;
}
