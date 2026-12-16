import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Agent, FileDiff } from "../api";
import { filesIn, folderTree, foldersIn, type Folder } from "./changetree";
import { baseName, dirName, rankFiles } from "./files";
import { lineLabel, type Review, type ReviewComment } from "./review";

export const STATUS_LOOK: Record<FileDiff["status"], { letter: string; className: string; label: string }> = {
  added: { letter: "A", className: "text-green", label: "Added" },
  untracked: { letter: "U", className: "text-green", label: "New, not committed" },
  modified: { letter: "M", className: "text-amber", label: "Modified" },
  deleted: { letter: "D", className: "text-red", label: "Deleted" },
  renamed: { letter: "R", className: "text-blue", label: "Renamed" },
};

export function Icon({ d, className = "size-4" }: { d: string; className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d={d} />
    </svg>
  );
}

export const ICONS = {
  back: "M15 18l-6-6 6-6",
  search: "M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM21 21l-4.3-4.3",
  refresh: "M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5",
  comment: "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z",
  edit: "M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z",
  up: "M18 15l-6-6-6 6",
  down: "M6 9l6 6 6-6",
  external: "M14 3h7v7M10 14L21 3M21 14v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  file: "M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9zM14 3v6h6",
  chevron: "M9 6l6 6-6 6",
  check: "M20 6L9 17l-5-5",
  trash: "M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14",
  send: "M22 2L11 13M22 2l-7 20-4-9-9-4z",
  thread: "M7 8h10M7 12h6M21 12a9 9 0 0 1-13.5 7.8L3 21l1.2-4.5A9 9 0 1 1 21 12z",
  wrench: "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z",
};

/** A path shown as a dimmed folder and a bold name. */
export function PathLabel({ path, className = "" }: { path: string; className?: string }) {
  const dir = dirName(path);
  return (
    <span className={`flex min-w-0 items-baseline ${className}`} title={path}>
      {dir && (
        <span className="truncate text-muted [direction:rtl]">
          &lrm;{dir}/&lrm;
        </span>
      )}
      <span className="shrink-0 font-medium">{baseName(path)}</span>
    </span>
  );
}

/** A box to tick a file (or a folder's files) reviewed. */
export function ReviewedBox({
  on,
  some = false,
  onChange,
  label,
  className = "",
}: {
  on: boolean;
  /** Some of a folder's files, not all. */
  some?: boolean;
  onChange: (on: boolean) => void;
  label: string;
  className?: string;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={on ? true : some ? "mixed" : false}
      aria-label={label}
      title={label}
      onClick={(e) => {
        e.stopPropagation();
        onChange(!on);
      }}
      className={`grid shrink-0 place-items-center rounded p-1 hover:bg-surface-2 ${className}`}
    >
      <span
        className={`grid size-4 place-items-center rounded border ${
          on ? "border-green bg-green text-white" : some ? "border-green/70 text-green" : "border-muted/60 text-transparent"
        }`}
      >
        {on ? <Icon d={ICONS.check} className="size-3" /> : some ? <span className="h-0.5 w-2 rounded bg-current" /> : null}
      </span>
    </button>
  );
}

/** How far the review has come: reviewed files of all. */
export function ReviewProgress({ done, total, className = "" }: { done: number; total: number; className?: string }) {
  return (
    <div className={`flex items-center gap-2 text-[11px] text-muted ${className}`}>
      <div className="h-1 flex-1 overflow-hidden rounded-full bg-surface-2">
        <div className="h-full rounded-full bg-green transition-[width]" style={{ width: `${total ? (done / total) * 100 : 0}%` }} />
      </div>
      <span className={`shrink-0 tabular-nums ${done === total && total > 0 ? "text-green" : ""}`}>
        {done}/{total} reviewed
      </span>
    </div>
  );
}

/** The folders holding `path`, outermost first. */
export function foldersOf(path: string) {
  const parts = path.split("/");
  return parts.slice(1).map((_, i) => parts.slice(0, i + 1).join("/"));
}

/** The changed files, as folders to fold and files to tick off. */
export function ChangedList({
  files,
  current,
  counts,
  threads,
  dirty,
  reviewed,
  onReviewed,
  onOpen,
}: {
  files: FileDiff[];
  current: string | null;
  counts: Map<string, number>;
  /** Open threads with the agent, by path. */
  threads?: Map<string, number>;
  dirty: Set<string>;
  reviewed: (f: FileDiff) => boolean;
  onReviewed: (files: FileDiff[], on: boolean) => void;
  onOpen: (path: string) => void;
}) {
  const tree = useMemo(() => folderTree(files), [files]);
  const [closed, setClosed] = useState<Set<string>>(() => new Set());
  // The open file's folders unfold.
  useEffect(() => {
    if (!current) return;
    setClosed((prev) => {
      const shut = foldersOf(current).filter((p) => prev.has(p));
      if (shut.length === 0) return prev;
      const next = new Set(prev);
      for (const p of shut) next.delete(p);
      return next;
    });
  }, [current]);

  if (files.length === 0) return <p className="px-4 py-6 text-center text-sm text-muted">No changes here.</p>;

  const done = files.filter(reviewed).length;
  const allFolders = foldersIn(tree);
  const toggle = (path: string) =>
    setClosed((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });

  const fileRow = (f: FileDiff, depth: number) => {
    const look = STATUS_LOOK[f.status];
    const active = f.path === current;
    const seen = reviewed(f);
    return (
      <li key={f.path} className={`flex items-center pr-1.5 ${active ? "bg-accent/15" : "hover:bg-surface-2"}`}>
        <button
          onClick={() => onOpen(f.path)}
          style={{ paddingLeft: 12 + depth * 14 }}
          className="flex min-w-0 flex-1 items-center gap-2 py-1.5 text-left text-[13px]"
          title={f.path}
        >
          <span className={`w-3 shrink-0 text-center font-mono text-[11px] font-bold ${look.className}`} title={look.label}>
            {look.letter}
          </span>
          <span
            className={`min-w-0 flex-1 truncate font-medium ${f.status === "deleted" ? "line-through" : ""} ${seen ? "text-muted" : ""} ${
              f.status === "deleted" || seen ? "opacity-70" : ""
            }`}
          >
            {baseName(f.path)}
          </span>
          {dirty.has(f.path) && <span className="size-2 shrink-0 rounded-full bg-accent" title="Unsaved edit" />}
          {(counts.get(f.path) ?? 0) > 0 && (
            <span className="flex shrink-0 items-center gap-0.5 text-[11px] text-amber" title="Your comments">
              <Icon d={ICONS.comment} className="size-3" />
              {counts.get(f.path)}
            </span>
          )}
          {(threads?.get(f.path) ?? 0) > 0 && (
            <span className="flex shrink-0 items-center gap-0.5 text-[11px] text-accent" title="Open threads with the agent">
              <Icon d={ICONS.thread} className="size-3" />
              {threads?.get(f.path)}
            </span>
          )}
          <span className="shrink-0 font-mono text-[11px] tabular-nums">
            {f.added > 0 && <span className="text-green">+{f.added}</span>}
            {f.removed > 0 && <span className="ml-1 text-red">−{f.removed}</span>}
          </span>
        </button>
        <ReviewedBox on={seen} onChange={(on) => onReviewed([f], on)} label={seen ? "Reviewed: click to undo" : "Mark reviewed"} />
      </li>
    );
  };

  const folderRows = (folder: Folder<FileDiff>, depth: number): ReactNode[] =>
    folder.folders.flatMap((d) => {
      const inside = filesIn(d);
      const seen = inside.filter(reviewed).length;
      const isOpen = !closed.has(d.path);
      return [
        <li key={`d:${d.path}`} className="flex items-center pr-1.5 hover:bg-surface-2">
          <button
            onClick={() => toggle(d.path)}
            style={{ paddingLeft: 12 + depth * 14 }}
            className="flex min-w-0 flex-1 items-center gap-1.5 py-1.5 text-left text-[13px]"
            title={d.path}
            aria-expanded={isOpen}
          >
            <Icon d={ICONS.chevron} className={`size-3 shrink-0 text-muted transition-transform ${isOpen ? "rotate-90" : ""}`} />
            <Icon d={ICONS.folder} className="size-3.5 shrink-0 text-muted" />
            <span className={`min-w-0 flex-1 truncate ${seen === inside.length ? "text-muted" : ""}`}>{d.name}</span>
            <span className={`shrink-0 text-[11px] tabular-nums ${seen === inside.length ? "text-green" : "text-muted"}`}>
              {seen}/{inside.length}
            </span>
          </button>
          <ReviewedBox
            on={seen === inside.length}
            some={seen > 0}
            onChange={(on) => onReviewed(inside, on)}
            label={seen === inside.length ? `Mark ${d.name} not reviewed` : `Mark everything in ${d.name} reviewed`}
          />
        </li>,
        ...(isOpen ? [...folderRows(d, depth + 1), ...d.files.map((f) => fileRow(f, depth + 1))] : []),
      ];
    });

  return (
    <div className="py-1">
      <div className="flex items-center gap-3 px-3 pt-1 pb-1.5">
        <ReviewProgress done={done} total={files.length} className="flex-1" />
        {allFolders.length > 0 && (
          <button
            onClick={() => setClosed(closed.size > 0 ? new Set() : new Set(allFolders))}
            className="shrink-0 text-[11px] font-medium text-accent hover:underline"
          >
            {closed.size > 0 ? "Expand all" : "Collapse all"}
          </button>
        )}
      </div>
      <ul>
        {folderRows(tree, 0)}
        {tree.files.map((f) => fileRow(f, 0))}
      </ul>
    </div>
  );
}

interface Dir {
  name: string;
  path: string;
  dirs: Map<string, Dir>;
  files: string[];
}

function buildTree(files: string[]): Dir {
  const root: Dir = { name: "", path: "", dirs: new Map(), files: [] };
  for (const f of files) {
    const parts = f.split("/");
    let dir = root;
    for (let i = 0; i < parts.length - 1; i++) {
      let next = dir.dirs.get(parts[i]);
      if (!next) {
        next = { name: parts[i], path: parts.slice(0, i + 1).join("/"), dirs: new Map(), files: [] };
        dir.dirs.set(parts[i], next);
      }
      dir = next;
    }
    dir.files.push(f);
  }
  return root;
}

/** Every file in the worktree: a folder tree, or a filtered list. */
export function FileTree({
  files,
  current,
  changed,
  counts,
  threads,
  onOpen,
}: {
  files: string[];
  current: string | null;
  changed: Map<string, FileDiff>;
  counts: Map<string, number>;
  threads?: Map<string, number>;
  onOpen: (path: string) => void;
}) {
  const [filter, setFilter] = useState("");
  const tree = useMemo(() => buildTree(files), [files]);
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  // The open file's folders unfold.
  useEffect(() => {
    if (!current) return;
    setOpen((prev) => {
      const next = new Set(prev);
      const parts = current.split("/");
      for (let i = 1; i < parts.length; i++) next.add(parts.slice(0, i).join("/"));
      return next.size === prev.size ? prev : next;
    });
  }, [current]);
  const matches = useMemo(() => (filter.trim() ? rankFiles(filter, files, 200) : null), [filter, files]);

  const toggle = (path: string) =>
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  const fileRow = (f: string, depth: number, label: ReactNode) => {
    const diff = changed.get(f);
    const look = diff && STATUS_LOOK[diff.status];
    return (
      <button
        key={f}
        onClick={() => onOpen(f)}
        style={{ paddingLeft: 12 + depth * 14 }}
        className={`flex w-full items-center gap-1.5 py-1 pr-3 text-left text-[13px] ${f === current ? "bg-accent/15" : "hover:bg-surface-2"}`}
      >
        <Icon d={ICONS.file} className="size-3.5 shrink-0 text-muted" />
        <span className={`min-w-0 flex-1 truncate ${look ? look.className : ""}`}>{label}</span>
        {(counts.get(f) ?? 0) > 0 && <Icon d={ICONS.comment} className="size-3 shrink-0 text-amber" />}
        {(threads?.get(f) ?? 0) > 0 && <Icon d={ICONS.thread} className="size-3 shrink-0 text-accent" />}
        {look && <span className={`font-mono text-[10px] font-bold ${look.className}`}>{look.letter}</span>}
      </button>
    );
  };

  const renderDir = (dir: Dir, depth: number): ReactNode[] => {
    const out: ReactNode[] = [];
    const dirs = [...dir.dirs.values()].sort((a, b) => a.name.localeCompare(b.name));
    for (const d of dirs) {
      const isOpen = open.has(d.path);
      out.push(
        <button
          key={`d:${d.path}`}
          onClick={() => toggle(d.path)}
          style={{ paddingLeft: 12 + depth * 14 }}
          className="flex w-full items-center gap-1.5 py-1 pr-3 text-left text-[13px] hover:bg-surface-2"
        >
          <Icon d={ICONS.chevron} className={`size-3 shrink-0 text-muted transition-transform ${isOpen ? "rotate-90" : ""}`} />
          <span className="truncate">{d.name}</span>
        </button>,
      );
      if (isOpen) out.push(...renderDir(d, depth + 1));
    }
    for (const f of [...dir.files].sort((a, b) => a.localeCompare(b))) out.push(fileRow(f, depth, baseName(f)));
    return out;
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="border-b border-line p-2">
        <input
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Filter files"
          className="w-full rounded-md border border-line bg-bg px-2.5 py-1.5 text-sm outline-none focus:border-accent"
        />
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {matches
          ? matches.length
            ? matches.map((f) => fileRow(f, 0, <PathLabel path={f} />))
            : <p className="px-4 py-6 text-center text-sm text-muted">No file matches.</p>
          : renderDir(tree, 0)}
      </div>
    </div>
  );
}

/** Ctrl+P: jump to any file by a few of its letters. */
export function QuickOpen({
  files,
  changed,
  onOpen,
  onClose,
}: {
  files: string[];
  changed: Map<string, FileDiff>;
  onOpen: (path: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const list = useRef<HTMLUListElement>(null);
  const results = useMemo(() => {
    if (!query.trim()) return [...changed.keys(), ...files.filter((f) => !changed.has(f))].slice(0, 40);
    return rankFiles(query, files, 40, (p) => (changed.has(p) ? 3 : 0));
  }, [query, files, changed]);
  useEffect(() => setIndex(0), [query]);
  useEffect(() => {
    list.current?.children[index]?.scrollIntoView({ block: "nearest" });
  }, [index]);

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/40 px-4 pt-[12vh]" onMouseDown={onClose}>
      <div className="w-full max-w-xl overflow-hidden rounded-xl border border-line bg-surface shadow-2xl" onMouseDown={(e) => e.stopPropagation()}>
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setIndex((i) => Math.min(i + 1, results.length - 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setIndex((i) => Math.max(i - 1, 0));
            } else if (e.key === "Enter" && results[index]) {
              onOpen(results[index]);
            } else if (e.key === "Escape") {
              onClose();
            }
          }}
          placeholder="Go to file…"
          className="w-full border-b border-line bg-transparent px-4 py-3 text-base outline-none"
        />
        <ul ref={list} className="max-h-[50vh] overflow-y-auto py-1">
          {results.map((f, i) => {
            const diff = changed.get(f);
            return (
              <li key={f}>
                <button
                  onMouseEnter={() => setIndex(i)}
                  onClick={() => onOpen(f)}
                  className={`flex w-full items-center gap-2 px-4 py-1.5 text-left text-sm ${i === index ? "bg-accent/15" : ""}`}
                >
                  <PathLabel path={f} className="flex-1" />
                  {diff && <span className={`font-mono text-[11px] font-bold ${STATUS_LOOK[diff.status].className}`}>{STATUS_LOOK[diff.status].letter}</span>}
                </button>
              </li>
            );
          })}
          {results.length === 0 && <li className="px-4 py-4 text-sm text-muted">No file matches.</li>}
        </ul>
      </div>
    </div>
  );
}

/** The comments so far, the note on the whole, who it goes to, and Send. */
export function ReviewPanel({
  review,
  agents,
  target,
  onTarget,
  onSummary,
  onJump,
  onEdit,
  onRemove,
  onSend,
  sending,
  sendError,
  error,
}: {
  review: Review;
  agents: Agent[];
  target: Agent | undefined;
  onTarget: (id: string) => void;
  onSummary: (text: string) => void;
  onJump: (c: ReviewComment) => void;
  onEdit: (c: ReviewComment) => void;
  onRemove: (c: ReviewComment) => void;
  onSend: (dismiss: boolean) => void;
  sending: boolean;
  sendError: { message: string; question: boolean } | null;
  error: string | null;
}) {
  const groups = useMemo(() => {
    const by = new Map<string, ReviewComment[]>();
    for (const c of [...review.comments].sort((a, b) => a.path.localeCompare(b.path) || a.start - b.start)) {
      by.set(c.path, [...(by.get(c.path) ?? []), c]);
    }
    return [...by.entries()];
  }, [review.comments]);
  const n = review.comments.length;
  const canSend = n > 0 || review.summary.trim().length > 0;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        {n === 0 ? (
          <div className="rounded-xl border border-dashed border-line p-4 text-sm text-muted">
            <p className="font-medium text-text">No comments yet</p>
            <p className="mt-1">
              Select some code and press <kbd className="rounded bg-surface-2 px-1.5 text-xs">C</kbd> (or the Comment button), or click a line number to pick
              that line. Your comments collect here, then go to the agent as one message.
            </p>
          </div>
        ) : (
          <div className="space-y-4">
            {groups.map(([path, comments]) => (
              <section key={path}>
                <PathLabel path={path} className="mb-1.5 text-xs" />
                <ul className="space-y-1.5">
                  {comments.map((c) => (
                    <li key={c.id} className="group rounded-lg border border-line bg-surface hover:border-accent/50">
                      <button onClick={() => onJump(c)} className="block w-full px-3 pt-2 text-left">
                        <div className="flex items-center gap-2 text-[11px] text-muted">
                          <span className="font-semibold">{lineLabel(c)}</span>
                          {c.outdated && <span className="rounded-full bg-amber/15 px-1.5 text-amber">code changed</span>}
                        </div>
                        <p className="line-clamp-4 text-sm whitespace-pre-wrap">{c.body}</p>
                      </button>
                      <div className="flex justify-end gap-1 px-2 pb-1.5 opacity-60 group-hover:opacity-100">
                        <button onClick={() => onEdit(c)} className="rounded px-2 py-0.5 text-xs text-muted hover:bg-surface-2 hover:text-text">
                          Edit
                        </button>
                        <button onClick={() => onRemove(c)} className="rounded px-2 py-0.5 text-xs text-muted hover:bg-surface-2 hover:text-red">
                          Delete
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
        )}
      </div>
      <footer className="space-y-2.5 border-t border-line px-4 pt-3 pb-4">
        <textarea
          value={review.summary}
          onChange={(e) => onSummary(e.target.value)}
          rows={2}
          placeholder="Anything else for the agent? (optional)"
          className="w-full resize-none rounded-lg border border-line bg-bg px-3 py-2 text-sm outline-none focus:border-accent"
        />
        <label className="flex items-center gap-2 text-xs text-muted">
          <span className="shrink-0">Send to</span>
          {agents.length > 0 ? (
            <select
              value={target?.id ?? ""}
              onChange={(e) => onTarget(e.target.value)}
              className="min-w-0 flex-1 truncate rounded-md border border-line bg-bg px-2 py-1.5 text-sm text-text outline-none"
            >
              {agents.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                  {a.status === "running" ? " (working)" : a.status === "needs_feedback" ? " (waiting for you)" : ""}
                </option>
              ))}
            </select>
          ) : (
            <span className="text-text">a new session in this worktree</span>
          )}
        </label>
        {error && <p className="rounded-lg bg-red/10 p-2 text-xs text-red">{error}</p>}
        {sendError && (
          <div className="space-y-2 rounded-lg bg-red/10 p-2.5 text-xs text-red">
            <p>{sendError.message}</p>
            {sendError.question && (
              <button onClick={() => onSend(true)} className="rounded-md bg-red/15 px-2.5 py-1 font-medium hover:bg-red/25">
                Dismiss the question and send
              </button>
            )}
          </div>
        )}
        <button
          onClick={() => onSend(false)}
          disabled={!canSend || sending}
          className="flex w-full items-center justify-center gap-2 rounded-lg bg-accent px-4 py-2.5 text-sm font-semibold text-white hover:brightness-110 disabled:opacity-40"
        >
          <Icon d={ICONS.send} />
          {sending ? "Sending…" : n > 0 ? `Send ${n} comment${n === 1 ? "" : "s"} to the agent` : "Send to the agent"}
        </button>
        {target?.status === "running" && <p className="text-center text-[11px] text-muted">It's working: the review arrives as a new message while it does.</p>}
      </footer>
    </div>
  );
}
