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
