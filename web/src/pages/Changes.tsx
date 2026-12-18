import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useParams } from "react-router";
import { ago, api, apiPath, errorText, type Changes, type FileDiff, type PullRequest } from "../api";
import { Segmented } from "../components/form";
import { SessionMenu, SessionTabs, SessionTitle } from "../components/session";
import { Header, useNow } from "../components/ui";
import { DiagramCard } from "../code/Diagram";
import { filesIn, folderTree, foldersIn, type Folder } from "../code/changetree";
import { Icon, ICONS, ReviewedBox, ReviewProgress } from "../code/parts";
import { isReviewed, markReviewed, useReview } from "../code/review";
import { codeUrl } from "../code/url";
import { useLive } from "../tree";

export type Scope = "branch" | "uncommitted";

/** What the session's worktree has changed, and the pull request for its branch. */
export function ChangesPage() {
  const { id = "" } = useParams();
  const { tree } = useLive();
  const navigate = useNavigate();
  const agent = tree?.agents.find((a) => a.id === id);
  const worktree = tree?.worktrees.find((w) => w.id === agent?.worktree_id);
  const [scope, setScope] = useState<Scope | null>(null);
  const { changes, error, busy, load, onPr, base } = useWorktreeChanges(worktree?.id, scope);

  // A feature worktree is about its whole branch; the main checkout, about
  // what's not committed yet.
  useEffect(() => {
    if (worktree && scope === null) setScope(worktree.is_main ? "uncommitted" : "branch");
  }, [worktree, scope]);

  // Re-read when the session's turn ends: that's when there's something new.
  useEffect(() => {
    load();
  }, [load, agent?.status]);

  const openFile: OpenFile = (path, line) => worktree && navigate(codeUrl(worktree.id, { file: path, line, agent: id }));

  if (tree && !agent) {
    return (
      <>
        <Header back title="Session" />
        <p className="p-8 text-center text-sm text-muted">This session was archived or removed.</p>
      </>
    );
  }

  return (
    <>
      <Header
        back
        title={agent && <SessionTitle agent={agent} />}
        right={agent && <SessionMenu agent={agent} />}
        below={<SessionTabs id={id} />}
      />
      <main className="mx-auto max-w-2xl space-y-4 px-4 pt-4 pb-10">
        {worktree && !worktree.is_main && (
          <PrCard worktreeId={worktree.id} onPr={onPr} />
        )}
        {scope && (
          <div className="flex items-center gap-2">
            <div className="flex-1">
              <Segmented<Scope>
                value={scope}
                options={[
                  ["branch", "Whole branch"],
                  ["uncommitted", "Uncommitted"],
                ]}
                onChange={setScope}
              />
            </div>
            <button
              onClick={load}
              disabled={busy}
              aria-label="Refresh"
              className="grid size-11 place-items-center rounded-lg bg-surface-2 active:bg-line disabled:opacity-50"
            >
              <svg viewBox="0 0 24 24" className={`size-5 ${busy ? "animate-spin" : ""}`} fill="none" stroke="currentColor" strokeWidth="2">
                <path d="M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
            </button>
          </div>
        )}
        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {changes && worktree && scope && <DiagramCard worktreeId={worktree.id} scope={scope} base={base} changes={changes} onOpenFile={openFile} />}
        {changes && worktree && (
          <ChangeList worktreeId={worktree.id} changes={changes} scope={scope!} onOpenFile={openFile} />
        )}
        {!changes && !error && <p className="py-8 text-center text-sm text-muted">Loading…</p>}
      </main>
    </>
  );
}

/** A worktree's changes in a scope. Once its pull request is known
 * (`onPr`), the branch is measured against that pull request's base, as
 * GitHub measures it, rather than nebula's. */
export function useWorktreeChanges(worktreeId: string | undefined, scope: Scope | null) {
  const [changes, setChanges] = useState<Changes | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [prBase, setPrBase] = useState<string | null>(null);
  // The latest ask wins: the first answer can land after the one with the
  // pull request's base.
  const asked = useRef(0);

  const load = useCallback(async () => {
    if (!worktreeId || !scope) return;
    const ask = ++asked.current;
    setBusy(true);
    const base = scope === "branch" && prBase ? `&base=${encodeURIComponent(prBase)}` : "";
    try {
      const answer = await api<Changes>(`${apiPath`/api/worktrees/${worktreeId}/changes`}?scope=${scope}${base}`);
      if (ask !== asked.current) return;
      setChanges(answer);
      setError(null);
    } catch (e) {
      if (ask !== asked.current) return;
      setChanges(null);
      setError(errorText(e));
    } finally {
      if (ask === asked.current) setBusy(false);
    }
  }, [worktreeId, scope, prBase]);

  const onPr = useCallback((pr: PullRequest | null) => {
    setPrBase(pr && (pr.state === "open" || pr.state === "draft") ? pr.base : null);
  }, []);

  return { changes, error, busy, load, onPr, base: prBase };
}

export function PrCard({ worktreeId, onPr }: { worktreeId: string; onPr?: (pr: PullRequest | null) => void }) {
  const [view, setView] = useState<{ pr: PullRequest | null; error: string | null } | null>(null);
  const report = useRef(onPr);
  report.current = onPr;
  useEffect(() => {
    api<{ pr: PullRequest | null; error: string | null }>(apiPath`/api/worktrees/${worktreeId}/pr`)
      .then((v) => {
        setView(v);
        report.current?.(v.pr);
      })
      .catch((e) => setView({ pr: null, error: errorText(e) }));
  }, [worktreeId]);

  if (!view) return <p className="text-sm text-muted">Checking GitHub…</p>;
  if (view.error) return <p className="text-sm text-muted">Couldn't check GitHub: {view.error}</p>;
  if (!view.pr) return <p className="text-sm text-muted">No pull request for this branch yet.</p>;

  const pr = view.pr;
  const { passed, failed, pending } = pr.checks;
  return (
    <a href={pr.url} target="_blank" rel="noreferrer" className="block rounded-xl border border-line bg-surface p-4 active:bg-surface-2">
      <div className="flex items-center gap-2 text-xs">
        <span className={`rounded-full px-2 py-0.5 font-semibold ${PR_STATE[pr.state]}`}>{pr.state}</span>
        <span className="text-muted">
          #{pr.number} into <span className="font-mono">{pr.base}</span>
        </span>
        <svg viewBox="0 0 24 24" className="ml-auto size-4 text-muted" fill="none" stroke="currentColor" strokeWidth="2">
          <path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </div>
      <div className="mt-1.5 font-medium">{pr.title}</div>
      <div className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-xs">
        {failed > 0 && <span className="text-red">✗ {failed} failing</span>}
        {pending > 0 && <span className="text-amber">● {pending} running</span>}
        {passed > 0 && <span className="text-green">✓ {passed} passed</span>}
        {passed + failed + pending === 0 && <span className="text-muted">No checks</span>}
        {pr.review && <span className={REVIEW[pr.review][1]}>{REVIEW[pr.review][0]}</span>}
      </div>
    </a>
  );
}

const PR_STATE: Record<PullRequest["state"], string> = {
  open: "bg-green/15 text-green",
  draft: "bg-surface-2 text-muted",
  merged: "bg-accent/15 text-accent",
  closed: "bg-red/15 text-red",
};

const REVIEW: Record<NonNullable<PullRequest["review"]>, [string, string]> = {
  APPROVED: ["Approved", "text-green"],
  CHANGES_REQUESTED: ["Changes requested", "text-red"],
  REVIEW_REQUIRED: ["Review required", "text-muted"],
};

/** Opens a changed file in the editor on the PC, at a line when given. */
export type OpenFile = (path: string, line?: number) => void;

export function ChangeList({
  worktreeId,
  changes,
  scope,
  onOpenFile,
}: {
  /** Where reviewed marks are kept; without one, there are none. */
  worktreeId?: string;
  changes: Changes;
  scope: Scope;
  onOpenFile?: OpenFile;
}) {
  const now = useNow();
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [closed, setClosed] = useState<Set<string>>(new Set());
  // A new answer (another scope, a refresh) starts folded.
  useEffect(() => setOpen(new Set()), [changes]);
  const tree = useMemo(() => folderTree(changes.files), [changes]);
  // Reviewed marks live with the review drafted in the code view.
  const { review, update } = useReview(worktreeId);
  const reviewed = (f: FileDiff) => isReviewed(review, f);
  const setReviewed = (files: FileDiff[], on: boolean) => {
    update((r) => markReviewed(r, files, on));
    // A file ticked off folds away.
    if (on) setOpen((prev) => new Set([...prev].filter((p) => !files.some((f) => f.path === p))));
  };

  const added = changes.files.reduce((n, f) => n + f.added, 0);
  const removed = changes.files.reduce((n, f) => n + f.removed, 0);
  const allOpen = changes.files.length > 0 && open.size === changes.files.length;
  const toggle = (path: string) => {
    const next = new Set(open);
    if (!next.delete(path)) next.add(path);
    setOpen(next);
  };
  const toggleFolder = (path: string) => {
    const next = new Set(closed);
    if (!next.delete(path)) next.add(path);
    setClosed(next);
  };

  const card = (f: FileDiff) => (
    <FileCard
      key={f.path}
      file={f}
      open={open.has(f.path)}
      onToggle={() => toggle(f.path)}
      reviewed={reviewed(f)}
      onReviewed={worktreeId ? (on) => setReviewed([f], on) : undefined}
      onOpenFile={onOpenFile}
    />
  );
  const folderGroup = (d: Folder<FileDiff>) => {
    const inside = filesIn(d);
    const seen = inside.filter(reviewed).length;
    const all = seen === inside.length;
    const isOpen = !closed.has(d.path);
    return (
      <div key={d.path}>
        <div className="flex items-center rounded-lg active:bg-surface-2">
          <button
            onClick={() => toggleFolder(d.path)}
            aria-expanded={isOpen}
            className="flex min-w-0 flex-1 items-center gap-1.5 py-1.5 pl-1 text-left text-sm"
            title={d.path}
          >
            <Icon d={ICONS.chevron} className={`size-3.5 shrink-0 text-muted transition-transform ${isOpen ? "rotate-90" : ""}`} />
            <Icon d={ICONS.folder} className="size-4 shrink-0 text-muted" />
            <span className={`min-w-0 flex-1 truncate font-mono text-[13px] ${all ? "text-muted" : ""}`}>{d.name}</span>
            {worktreeId && (
              <span className={`shrink-0 text-xs tabular-nums ${all ? "text-green" : "text-muted"}`}>
                {seen}/{inside.length}
              </span>
            )}
          </button>
          {worktreeId && (
            <ReviewedBox
              on={all}
              some={seen > 0}
              onChange={(on) => setReviewed(inside, on)}
              label={all ? `Mark ${d.name} not reviewed` : `Mark everything in ${d.name} reviewed`}
              className="mx-1.5"
            />
          )}
        </div>
        {isOpen && (
          <div className="mt-1 ml-2.5 space-y-2 border-l border-line pl-2.5">
            {d.folders.map(folderGroup)}
            {d.files.map(card)}
          </div>
        )}
      </div>
    );
  };
  const allFolders = foldersIn(tree);

  return (
    <>
      {scope === "branch" && changes.commits.length > 0 && (
        <section>
          <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">
            Commits <span className="font-normal">{changes.commits.length}</span>
          </h2>
          <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface text-sm">
            {changes.commits.map((c) => (
              <div key={c.sha} className="flex items-baseline gap-2 px-3 py-2">
                <span className="shrink-0 font-mono text-xs text-muted">{c.sha}</span>
                <span className="min-w-0 flex-1 truncate">{c.subject}</span>
                <span className="shrink-0 text-xs text-muted">{ago(c.at, now)}</span>
              </div>
            ))}
          </div>
        </section>
      )}

      <section>
        <div className="mb-2 flex items-baseline gap-2">
          <h2 className="text-xs font-semibold tracking-wide text-muted uppercase">
            Files <span className="font-normal">{changes.files.length}</span>
          </h2>
          {changes.files.length > 0 && (
            <span className="text-xs">
              <span className="text-green">+{added}</span> <span className="text-red">−{removed}</span>
            </span>
          )}
          <span className="truncate text-xs text-muted">
            vs <span className="font-mono">{changes.base}</span>
          </span>
          {changes.files.length > 1 && (
            <button
              onClick={() => setOpen(allOpen ? new Set() : new Set(changes.files.map((f) => f.path)))}
              className="ml-auto shrink-0 text-xs font-medium text-accent"
            >
              {allOpen ? "Collapse all" : "Expand all"}
            </button>
          )}
        </div>
        {changes.files.length > 0 && (
          <div className="mb-2 flex items-center gap-3">
            {worktreeId ? (
              <ReviewProgress done={changes.files.filter(reviewed).length} total={changes.files.length} className="flex-1" />
            ) : (
              <div className="flex-1" />
            )}
            {allFolders.length > 0 && (
              <button
                onClick={() => setClosed(closed.size > 0 ? new Set() : new Set(allFolders))}
                className="shrink-0 text-[11px] font-medium text-accent"
              >
                {closed.size > 0 ? "Open folders" : "Fold folders"}
              </button>
            )}
          </div>
        )}
        {changes.files.length === 0 ? (
          <p className="rounded-xl border border-line bg-surface p-6 text-center text-sm text-muted">
            {scope === "uncommitted" ? "Nothing uncommitted." : "No changes on this branch yet."}
          </p>
        ) : (
          <div className="space-y-2">
            {tree.folders.map(folderGroup)}
            {tree.files.map(card)}
          </div>
        )}
      </section>
    </>
  );
}

const STATUS: Record<FileDiff["status"], [string, string]> = {
  added: ["A", "bg-green/15 text-green"],
  untracked: ["U", "bg-green/15 text-green"],
  modified: ["M", "bg-amber/15 text-amber"],
  renamed: ["R", "bg-blue/15 text-blue"],
  deleted: ["D", "bg-red/15 text-red"],
};

function FileCard({
  file,
  open,
  onToggle,
  reviewed,
  onReviewed,
  onOpenFile,
}: {
  file: FileDiff;
  open: boolean;
  onToggle: () => void;
  reviewed: boolean;
  /** Without it, there's no box to tick. */
  onReviewed?: (on: boolean) => void;
  onOpenFile?: OpenFile;
}) {
  const name = file.path.slice(file.path.lastIndexOf("/") + 1);
  const [letter, look] = STATUS[file.status];
  const openable = Boolean(onOpenFile);
  return (
    <div className={`overflow-hidden rounded-xl border border-line bg-surface ${reviewed && !open ? "opacity-70" : ""}`}>
      <div className="flex items-center">
        <button onClick={onToggle} className="flex min-w-0 flex-1 items-center gap-2 px-3 py-2.5 text-left active:bg-surface-2">
          <span className={`grid size-5 shrink-0 place-items-center rounded font-mono text-[11px] font-bold ${look}`} title={file.status}>
            {letter}
          </span>
          <span className={`min-w-0 flex-1 truncate text-sm font-medium ${reviewed ? "text-muted" : ""}`} title={file.path}>
            {name}
          </span>
          <span className="shrink-0 font-mono text-xs">
            {file.added > 0 && <span className="text-green">+{file.added}</span>}{" "}
            {file.removed > 0 && <span className="text-red">−{file.removed}</span>}
          </span>
        </button>
        {onReviewed && (
          <ReviewedBox on={reviewed} onChange={onReviewed} label={reviewed ? "Reviewed: click to undo" : "Mark reviewed"} className={openable ? "" : "mr-1.5"} />
        )}
        {openable && (
          <button
            onClick={() => onOpenFile!(file.path)}
            title="Read the whole file, and comment on it"
            className="mr-1.5 shrink-0 rounded-md px-2 py-1 text-xs font-medium text-accent hover:bg-surface-2"
          >
            Open
          </button>
        )}
      </div>
      {open && <FileBody file={file} onOpenLine={openable && !file.binary ? (line) => onOpenFile!(file.path, line) : undefined} />}
    </div>
  );
}

function FileBody({ file, onOpenLine }: { file: FileDiff; onOpenLine?: (line: number) => void }) {
  const note = (text: string) => <p className="border-t border-line px-3 py-3 text-sm text-muted">{text}</p>;
  return (
    <>
      {file.old_path && note(`Renamed from ${file.old_path}`)}
      {file.binary
        ? note("Binary file.")
        : file.patch
          ? <Patch text={file.patch} onOpenLine={onOpenLine} />
          : file.truncated
            ? note("Too big to show here.")
            : !file.old_path && note("No content changes.")}
      {file.truncated && file.patch && note("Cut short — the rest is too long to show here.")}
    </>
  );
}

/** A unified diff's hunks, with the line number each line has in its file.
 * With `onOpenLine`, a click on a line opens the file there (a removed line:
 * where it was). */
function Patch({ text, onOpenLine }: { text: string; onOpenLine?: (line: number) => void }) {
  const rows: { line: string; number: number | null; look: string; at?: number }[] = [];
  let oldLine = 0;
  let newLine = 0;
  for (const line of text.replace(/\n$/, "").split("\n")) {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line);
    if (hunk) {
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      rows.push({ line, number: null, look: "bg-blue/10 text-blue", at: newLine });
    } else if (line.startsWith("+")) {
      rows.push({ line, number: newLine, look: "bg-green/12", at: newLine++ });
    } else if (line.startsWith("-")) {
      rows.push({ line, number: oldLine++, look: "bg-red/12", at: Math.max(1, newLine) });
    } else if (line.startsWith("\\")) {
      rows.push({ line, number: null, look: "text-muted" });
    } else {
      oldLine++;
      rows.push({ line, number: newLine, look: "", at: newLine++ });
    }
  }
  return (
    <div className="border-t border-line font-mono text-[12px] leading-[1.5]">
      {rows.map((row, i) => (
        <div
          key={i}
          className={`flex ${row.look} ${onOpenLine && row.at ? "cursor-pointer hover:outline hover:outline-1 hover:-outline-offset-1 hover:outline-accent/60" : ""}`}
          onClick={onOpenLine && row.at ? () => onOpenLine(row.at!) : undefined}
          title={onOpenLine && row.at ? `Open at line ${row.at}` : undefined}
        >
          <span className="w-10 shrink-0 pr-2 text-right text-muted/70 select-none">{row.number ?? ""}</span>
          <span className="min-w-0 flex-1 pr-3 break-all whitespace-pre-wrap">{row.line || " "}</span>
        </div>
      ))}
    </div>
  );
}
