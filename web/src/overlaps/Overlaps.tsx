import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { BaseMoved, Lines, OverlapSide, SharedFile, Tree } from "../api";
import type { Selection } from "../map/District";
import { useEscape } from "../map/panel";

/** One branch's overlap with another, seen from the first. */
export interface Facing {
  other: OverlapSide;
  /** `a` is this branch's side, `b` the other's. */
  files: SharedFile[];
  count: number;
}

/** What a checkout shares with the project's other live checkouts. */
export function overlapsOf(tree: Tree, worktreeId: string): Facing[] {
  const flip = (f: SharedFile): SharedFile => ({ path: f.path, a: f.b, b: f.a });
  return tree.overlaps.flatMap((o) =>
    o.a.worktree_id === worktreeId
      ? [{ other: o.b, files: o.files, count: o.count }]
      : o.b.worktree_id === worktreeId
        ? [{ other: o.a, files: o.files.map(flip), count: o.count }]
        : [],
  );
}

export function baseMovedOf(tree: Tree, worktreeId: string): BaseMoved | undefined {
  return tree.base_moved.find((m) => m.worktree_id === worktreeId);
}

const branchName = (s: Pick<OverlapSide, "branch" | "is_main">) => (s.is_main ? "root" : s.branch);
const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

export function OverlapIcon({ className = "size-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round">
      <circle cx="9" cy="12" r="6" />
      <circle cx="15" cy="12" r="6" />
    </svg>
  );
}

/** A branch card's badge: it changes files another branch (or the base)
 * changes too. Amber for another branch, muted for the base alone. */
export function OverlapBadge({
  files,
  withBranches,
  large,
  onOpen,
}: {
  /** Files shared, with branches and the base together. */
  files: number;
  /** Whether another branch shares any, not just the base. */
  withBranches: boolean;
  large?: boolean;
  onOpen: (x: number, y: number) => void;
}) {
  const label = withBranches
    ? `${plural(files, "file")} another branch changes too`
    : `${plural(files, "file")} the base changed since this branched`;
  return (
    <button
      onClick={(e) => {
        e.stopPropagation();
        const r = e.currentTarget.getBoundingClientRect();
        onOpen(r.left, r.bottom + 4);
      }}
      title={`${label}: tap for which`}
      aria-label={label}
      aria-haspopup="dialog"
      className={`mr-1 flex shrink-0 items-center gap-1 rounded-full border font-medium ${
        withBranches ? "border-amber/50 bg-amber/15 text-amber" : "border-line bg-surface-2 text-muted"
      } ${large ? "px-2.5 py-1 text-[16px]" : "px-1.5 py-0.5 text-[11px]"} hover:brightness-110`}
    >
      <OverlapIcon className={large ? "size-4.5" : "size-3"} />
      {files}
    </button>
  );
}

function Count({ l, className = "" }: { l: Lines; className?: string }) {
  return (
    <span className={`shrink-0 font-mono text-[11px] tabular-nums ${className}`}>
      <span className="text-green">+{l.added}</span> <span className="text-red">−{l.removed}</span>
    </span>
  );
}

/** Shared files, with each side's lines. */
function FileRows({ files, count, a, b }: { files: SharedFile[]; count: number; a: string; b: string }) {
  return (
    <ul className="mt-1 space-y-0.5">
      {files.map((f) => (
        <li key={f.path} className="flex items-center gap-2 text-xs">
          <span className="min-w-0 flex-1 truncate font-mono" title={f.path}>
            {f.path}
          </span>
          <span className="flex shrink-0 items-center gap-1 text-muted" title={`${a}: +${f.a.added} −${f.a.removed} · ${b}: +${f.b.added} −${f.b.removed}`}>
            <Count l={f.a} />
            <span>·</span>
            <Count l={f.b} />
          </span>
        </li>
      ))}
      {count > files.length && <li className="text-xs text-muted">and {count - files.length} more</li>}
    </ul>
  );
}

function BranchLink({ side, onSelect }: { side: Pick<OverlapSide, "branch" | "is_main" | "worktree_id">; onSelect: (sel: Selection) => void }) {
  return (
    <button
      onClick={() => onSelect({ kind: "worktree", id: side.worktree_id })}
      className="min-w-0 truncate rounded font-mono text-sm font-medium text-accent hover:underline"
      title={`Open ${branchName(side)}`}
    >
      {branchName(side)}
    </button>
  );
}

/** Which files a checkout shares, and with which branch, and what its base
 * changed under it. */
export function OverlapDetail({ tree, worktreeId, onSelect }: { tree: Tree; worktreeId: string; onSelect: (sel: Selection) => void }) {
  const facing = overlapsOf(tree, worktreeId);
  const moved = baseMovedOf(tree, worktreeId);
  if (facing.length === 0 && !moved) return <p className="text-sm text-muted">No other branch changes the same files.</p>;
  return (
    <div className="space-y-3">
      {facing.map((f) => (
        <section key={f.other.worktree_id}>
          <div className="flex items-baseline gap-1.5 text-sm">
            <span className="shrink-0 text-muted">With</span>
            <BranchLink side={f.other} onSelect={onSelect} />
            <span className="ml-auto shrink-0 text-xs text-muted">{plural(f.count, "file")}</span>
          </div>
          <FileRows files={f.files} count={f.count} a="here" b={branchName(f.other)} />
        </section>
      ))}
      {moved && (
        <section>
          <div className="flex items-baseline gap-1.5 text-sm">
            <span className="min-w-0 truncate">
              <span className="font-mono">{moved.base}</span> <span className="text-muted">changed since this branched</span>
            </span>
            <span className="ml-auto shrink-0 text-xs text-muted">{plural(moved.count, "file")}</span>
          </div>
          <FileRows files={moved.files} count={moved.count} a="here" b={moved.base} />
        </section>
      )}
      <p className="text-[11px] text-muted">Lines: this branch · the other side.</p>
    </div>
  );
}

/** A project's overlaps: each pair of branches, the files they share and
 * how many lines each side changed there. */
export function ProjectOverlaps({ tree, projectId, onSelect }: { tree: Tree; projectId: string; onSelect: (sel: Selection) => void }) {
  const pairs = tree.overlaps.filter((o) => o.project_id === projectId);
  const moved = tree.base_moved.filter((m) => m.project_id === projectId);
  if (pairs.length === 0 && moved.length === 0) return null;
  return (
    <section className="mx-4 mb-3 rounded-xl border border-amber/40 bg-amber/5 px-3 py-2.5">
      <h3 className="flex items-center gap-1.5 text-xs font-semibold tracking-wide text-amber uppercase">
        <OverlapIcon className="size-3.5" /> Overlaps
      </h3>
      <ul className="mt-2 space-y-3">
        {pairs.map((o) => (
          <li key={`${o.a.worktree_id}:${o.b.worktree_id}`}>
            <div className="flex items-baseline gap-1.5">
              <BranchLink side={o.a} onSelect={onSelect} />
              <span className="shrink-0 text-muted">↔</span>
              <BranchLink side={o.b} onSelect={onSelect} />
              <span className="ml-auto shrink-0 text-xs text-muted">{plural(o.count, "file")}</span>
            </div>
            <FileRows files={o.files} count={o.count} a={branchName(o.a)} b={branchName(o.b)} />
          </li>
        ))}
        {moved.map((m) => (
          <li key={`moved:${m.worktree_id}`}>
            <div className="flex items-baseline gap-1.5 text-sm">
              <span className="shrink-0 font-mono text-muted">{m.base}</span>
              <span className="shrink-0 text-muted">moved under</span>
              <BranchLink side={{ branch: m.branch, is_main: false, worktree_id: m.worktree_id }} onSelect={onSelect} />
              <span className="ml-auto shrink-0 text-xs text-muted">{plural(m.count, "file")}</span>
            </div>
            <FileRows files={m.files} count={m.count} a={m.branch} b={m.base} />
          </li>
        ))}
      </ul>
      <p className="mt-2 text-[11px] text-muted">Lines are shown left side · right side. Keep edits to these files narrow, or finish one branch first.</p>
    </section>
  );
}

/** The badge's popup, floating at a point on screen like the map's menu. */
export function OverlapPopup({
  tree,
  worktreeId,
  x,
  y,
  onSelect,
  onClose,
}: {
  tree: Tree;
  worktreeId: string;
  x: number;
  y: number;
  onSelect: (sel: Selection) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const worktree = tree.worktrees.find((w) => w.id === worktreeId);
  const [pos, setPos] = useState({ left: x, top: y });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const left = Math.max(8, Math.min(x, window.innerWidth - width - 8));
    const top = y + height + 8 > window.innerHeight ? Math.max(8, window.innerHeight - height - 8) : y;
    setPos({ left, top });
  }, [x, y, tree]);
  useEffect(() => {
    const outside = (e: Event) => ref.current?.contains(e.target as Node) || onClose();
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", outside, { passive: true });
    window.addEventListener("resize", onClose);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("wheel", outside);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);
  useEscape(true, onClose);
  if (!worktree) return null;
  const pick = (sel: Selection) => {
    onClose();
    onSelect(sel);
  };
  return (
    <div
      ref={ref}
      role="dialog"
      aria-label={`Overlaps of ${branchName(worktree)}`}
      className="fixed z-50 max-h-[70vh] w-[min(26rem,calc(100vw-16px))] overflow-y-auto rounded-xl border border-line bg-surface p-3 shadow-xl"
      style={pos}
    >
      <div className="mb-2 flex items-center gap-1.5 text-xs font-semibold tracking-wide text-muted uppercase">
        <OverlapIcon className="size-3.5" />
        <span className="min-w-0 truncate normal-case">
          <span className="font-mono">{branchName(worktree)}</span> shares files
        </span>
      </div>
      <OverlapDetail tree={tree} worktreeId={worktreeId} onSelect={pick} />
      <button
        onClick={() => pick({ kind: "project", id: worktree.project_id })}
        className="mt-3 text-xs font-medium text-accent hover:underline"
      >
        Every overlap in the project
      </button>
    </div>
  );
}
