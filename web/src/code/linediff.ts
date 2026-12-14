import { Change, diff } from "@codemirror/merge";

/** Past this many changed lines, the whole thing is one change. */
const MAX_EDITS = 6000;
/** Changed blocks up to this size get character-level highlights. */
const REFINE_CHARS = 20_000;

/** Lines as numbers, equal lines equal numbers. */
function intern(lines: string[], ids: Map<string, number>) {
  return lines.map((l) => {
    let id = ids.get(l);
    if (id === undefined) ids.set(l, (id = ids.size));
    return id;
  });
}

/** Where each line starts; one more, past the end, as if the text ended
 * in a newline. */
function starts(lines: string[]) {
  const out = new Array<number>(lines.length + 1);
  let at = 0;
  for (let i = 0; i < lines.length; i++) {
    out[i] = at;
    at += lines[i].length + 1;
  }
  out[lines.length] = at;
  return out;
}

type Block = [aFrom: number, aTo: number, bFrom: number, bTo: number];

/** Myers' diff over lines: the blocks of lines that differ. Null when it
 * would take too long. */
function lineBlocks(a: number[], b: number[]): Block[] | null {
  let lo = 0;
  while (lo < a.length && lo < b.length && a[lo] === b[lo]) lo++;
  let endA = a.length;
  let endB = b.length;
  while (endA > lo && endB > lo && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }
  const A = a.slice(lo, endA);
  const B = b.slice(lo, endB);
  const n = A.length;
  const m = B.length;
  if (n === 0 && m === 0) return [];
  if (n === 0 || m === 0) return [[lo, endA, lo, endB]];

  const max = n + m;
  const off = max + 1;
  const v = new Int32Array(2 * max + 3);
  // trace[d]: v's diagonals -(d-1)..(d-1) as step d began.
  const trace: Int32Array[] = [];
  let done = -1;
  for (let d = 0; d <= max && done < 0; d++) {
    if (d > MAX_EDITS) return null;
    trace.push(d === 0 ? new Int32Array(0) : v.slice(off - (d - 1), off + d));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[off + k - 1] < v[off + k + 1]) ? v[off + k + 1] : v[off + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && A[x] === B[y]) {
        x++;
        y++;
      }
      v[off + k] = x;
      if (x >= n && y >= m) {
        done = d;
        break;
      }
    }
  }

  // Walk back to the start, collecting single-line edits.
  const edits: { del: boolean; a: number; b: number }[] = [];
  let x = n;
  let y = m;
  for (let d = done; d > 0; d--) {
    const t = trace[d];
    const at = (k: number) => t[k + (d - 1)];
    const k = x - y;
    const prevK = k === -d || (k !== d && at(k - 1) < at(k + 1)) ? k + 1 : k - 1;
    const prevX = at(prevK);
    const prevY = prevX - prevK;
    x = prevX;
    y = prevY;
    edits.push({ del: prevK === k - 1, a: prevX, b: prevY });
  }
  edits.reverse();

  const blocks: Block[] = [];
  for (const e of edits) {
    const last = blocks[blocks.length - 1];
    const a = e.a + lo;
    const b = e.b + lo;
    if (last && last[1] === a && last[3] === b) {
      if (e.del) last[1]++;
      else last[3]++;
    } else {
      blocks.push(e.del ? [a, a + 1, b, b] : [a, a, b, b + 1]);
    }
  }
  return blocks;
}

/** A diff as git draws one: whole lines added and removed, with the
 * characters that changed inside each block picked out. For the merge
 * view's `diffConfig.override`. */
export function lineDiff(a: string, b: string): readonly Change[] {
  const linesA = a.split("\n");
  const linesB = b.split("\n");
  const ids = new Map<string, number>();
  const blocks = lineBlocks(intern(linesA, ids), intern(linesB, ids));
  if (!blocks) return diff(a, b, { scanLimit: 500 });
  const sa = starts(linesA);
  const sb = starts(linesB);
  const out: Change[] = [];
  for (const [aFrom, aTo, bFrom, bTo] of blocks) {
    let fromA = sa[aFrom];
    let toA = sa[aTo];
    let fromB = sb[bFrom];
    let toB = sb[bTo];
    // A block at the end (on both sides, as the rest is shared) takes the
    // newline neither text has. Drop it; or, when one side is empty, take
    // the newline before the block instead.
    if (toA > a.length) {
      if ((fromA === toA || fromB === toB) && fromA > 0 && fromB > 0) {
        fromA--;
        fromB--;
      }
      toA = a.length;
      toB = b.length;
      fromA = Math.min(fromA, toA);
      fromB = Math.min(fromB, toB);
    }
    if (fromA === toA && fromB === toB) continue;
    if (fromA < toA && fromB < toB && toA - fromA + toB - fromB < REFINE_CHARS) {
      const inner = diff(a.slice(fromA, toA), b.slice(fromB, toB), { scanLimit: 2000 });
      if (inner.length) {
        for (const c of inner) out.push(new Change(fromA + c.fromA, fromA + c.toA, fromB + c.fromB, fromB + c.toB));
        continue;
      }
    }
    out.push(new Change(fromA, toA, fromB, toB));
  }
  return out;
}
