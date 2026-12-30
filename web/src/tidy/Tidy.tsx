import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link, useSearchParams } from "react-router";
import { ago, errorText } from "../api";
import { Segmented, Switch } from "../components/form";
import { Card, Header, useNow } from "../components/ui";
import { RefreshButton } from "../pages/PullRequests";
import {
  deletes,
  pickedFirst,
  saveTidySettings,
  tidyApply,
  tidyNow,
  tidyReport,
  tidySettings,
  tidyUndo,
  type Candidate,
  type TidyEntry,
  type TidyKind,
  type TidyReport,
  type TidyResult,
  type TidySettings,
} from "./report";

const DAYS: [string, string][] = [
  ["1", "1 day"],
  ["3", "3 days"],
  ["7", "a week"],
  ["14", "2 weeks"],
];

/** To the Tidy page, beside the inbox's Idle list. */
export function TidyLink() {
  return (
    <Link to="/tidy" className="float-right font-medium tracking-normal text-accent normal-case">
      Tidy
    </Link>
  );
}

/** What happens without asking: both off until you turn them on. */
function AutoSwitches({ settings, onChange }: { settings: TidySettings; onChange: (change: Partial<TidySettings>) => void }) {
  return (
    <div className="space-y-3">
      <div className="flex items-start gap-3">
        <div className="flex-1">
          <div className="text-sm font-medium">Clean up merged worktrees</div>
          <p className="mt-0.5 text-sm text-muted">
            Once a branch's pull request merges, archive its sessions and remove the worktree. nebula checks first that it's clean,
            still on the merged commit, and nothing runs in it.
          </p>
        </div>
        <Switch label="Clean up merged worktrees" checked={settings.auto_merged} onChange={(on) => onChange({ auto_merged: on })} />
      </div>
      <div className="flex items-start gap-3">
        <div className="flex-1">
          <div className="text-sm font-medium">Archive stale sessions</div>
          <p className="mt-0.5 text-sm text-muted">
            Sessions you've read, with no pull request open, untouched for {daysText(settings.stale_days)}. Restore them from Tidy or
            Archived.
          </p>
        </div>
        <Switch label="Archive stale sessions" checked={settings.auto_stale} onChange={(on) => onChange({ auto_stale: on })} />
      </div>
      <div>
        <div className="mb-1.5 text-xs font-semibold tracking-wide text-muted uppercase">Stale after</div>
        <Segmented
          value={String(settings.stale_days)}
          options={DAYS.some(([d]) => Number(d) === settings.stale_days) ? DAYS : [...DAYS, [String(settings.stale_days), daysText(settings.stale_days)]]}
          onChange={(days) => onChange({ stale_days: Number(days) })}
        />
      </div>
    </div>
  );
}

function daysText(days: number) {
  return days === 1 ? "a day" : days === 7 ? "a week" : `${days} days`;
}

/** The Settings page's card. */
export function TidySettingsCard() {
  const [settings, setSettings] = useState<TidySettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    tidySettings().then(setSettings).catch(() => {});
  }, []);
  if (!settings) return null;
  const save = async (change: Partial<TidySettings>) => {
    setError(null);
    try {
      setSettings(await saveTidySettings({ ...settings, ...change }));
    } catch (e) {
      setError(errorText(e));
    }
  };
  return (
    <Card>
      <div className="flex items-baseline gap-2">
        <h2 className="flex-1 font-medium">Tidy on its own</h2>
        <Link to="/tidy" className="text-sm font-medium text-accent">
          Open Tidy
        </Link>
      </div>
      <p className="mt-1 mb-3 text-sm text-muted">Checked every hour while either is on. Everything else waits for you on the Tidy page.</p>
      <AutoSwitches settings={settings} onChange={save} />
      {error && <p className="mt-2 text-sm text-red">{error}</p>}
    </Card>
  );
}

/** What there is to tidy, and what's been tidied. */
export function TidyPage() {
  const [params] = useSearchParams();
  const fromMap = params.get("from") === "map";
  const [report, setReport] = useState<TidyReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const offered = useRef(new Set<string>());
  const [confirming, setConfirming] = useState(false);
  const [working, setWorking] = useState(false);
  const [results, setResults] = useState<TidyResult[]>([]);

  const take = useCallback((r: TidyReport) => {
    setReport(r);
    // Tick what's new as it first shows; what you unticked stays unticked.
    const fresh = r.candidates.filter((c) => !offered.current.has(c.id));
    for (const c of fresh) offered.current.add(c.id);
    const tick = fresh.filter(pickedFirst).map((c) => c.id);
    if (tick.length) setPicked((p) => new Set([...p, ...tick]));
  }, []);

  const load = useCallback(() => {
    tidyReport()
      .then((r) => {
        take(r);
        setError(null);
      })
      .catch((e) => setError(errorText(e)));
  }, [take]);

  useEffect(() => {
    load();
    const wake = () => document.visibilityState === "visible" && load();
    document.addEventListener("visibilitychange", wake);
    return () => document.removeEventListener("visibilitychange", wake);
  }, [load]);

  // Asked again while a sweep runs.
  useEffect(() => {
    if (!report?.sweeping) return;
    const t = setTimeout(load, 1500);
    return () => clearTimeout(t);
  }, [report, load]);

  const run = async (what: () => Promise<TidyReport>) => {
    setError(null);
    try {
      take(await what());
    } catch (e) {
      setError(errorText(e));
    }
  };

  const ready = useMemo(() => report?.candidates.filter((c) => !c.blocked && picked.has(c.id)) ?? [], [report, picked]);

  const tidy = async () => {
    setConfirming(false);
    setWorking(true);
    setError(null);
    try {
      const { results, report } = await tidyApply(ready.map((c) => c.id));
      setResults(results.filter((r) => !r.ok));
      take(report);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setWorking(false);
    }
  };

  const byProject = useMemo(() => {
    const groups = new Map<string, Candidate[]>();
    for (const c of report?.candidates ?? []) groups.set(c.project, [...(groups.get(c.project) ?? []), c]);
    return [...groups.entries()];
  }, [report]);

  const toggle = (ids: string[], on: boolean) =>
    setPicked((p) => {
      const next = new Set(p);
      for (const id of ids) if (on) next.add(id);
      else next.delete(id);
      return next;
    });

  const now = useNow();
  const settings = report?.settings;
  const names = new Map(report?.candidates.map((c) => [c.id, title(c)]) ?? []);

  return (
    <>
      <Header
        back={fromMap ? "/map" : true}
        title={<span className="text-lg font-semibold">Tidy</span>}
        right={<RefreshButton busy={!report || report.sweeping} onClick={() => run(tidyNow)} />}
      />
      <main className={`mx-auto max-w-2xl space-y-4 px-4 py-4 ${ready.length ? "pb-28" : "pb-10"}`}>
        {report && settings && (
          <Card>
            <AutoSwitches settings={settings} onChange={(change) => run(async () => (await saveTidySettings({ ...settings, ...change }), tidyReport()))} />
            <p className="mt-3 text-xs text-muted">
              {report.sweeping
                ? "Looking everything over…"
                : report.swept_at
                  ? `Looked everything over ${ago(report.swept_at, now) === "now" ? "just now" : `${ago(report.swept_at, now)} ago`}.`
                  : ""}{" "}
              {settings.auto_merged || settings.auto_stale ? "It looks again every hour." : "Nothing happens on its own: tick below and tidy."}
            </p>
          </Card>
        )}

        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {results.length > 0 && (
          <button onClick={() => setResults([])} className="block w-full rounded-lg bg-amber/10 p-3 text-left text-sm">
            <div className="font-medium text-amber">{results.length === 1 ? "One stayed" : `${results.length} stayed`}</div>
            <ul className="mt-1 space-y-0.5">
              {results.map((r) => (
                <li key={r.id}>
                  <span className="font-medium">{names.get(r.id) ?? r.id}</span>: {r.message}
                </li>
              ))}
            </ul>
          </button>
        )}
        {report?.problems.map((p) => (
          <p key={p.project} className="text-xs text-muted">
            {p.project ? `Couldn't ask GitHub about ${p.project}: ` : ""}
            {p.message}
          </p>
        ))}

        {report && report.candidates.length === 0 && !report.sweeping && (
          <p className="py-6 text-center text-sm text-muted">Nothing to tidy.</p>
        )}
        {byProject.map(([project, candidates]) => (
          <ProjectGroup key={project} project={project} candidates={candidates} picked={picked} now={now} onToggle={toggle} />
        ))}

        {report && report.log.length > 0 && <Log log={report.log} now={now} onUndo={(id) => run(() => tidyUndo(id))} />}
      </main>

      {ready.length > 0 && (
        <div
          className="fixed inset-x-0 bottom-0 z-10 border-t border-line bg-bg/95 px-4 pt-3 backdrop-blur"
          style={{ paddingBottom: "calc(0.75rem + env(safe-area-inset-bottom))" }}
        >
          <div className="mx-auto max-w-2xl">
            {confirming ? (
              <Confirm ready={ready} onGo={tidy} onCancel={() => setConfirming(false)} />
            ) : (
              <button
                disabled={working}
                onClick={() => (ready.some(deletes) ? setConfirming(true) : tidy())}
                className="h-11 w-full rounded-lg bg-accent text-sm font-medium text-white disabled:opacity-60 dark:text-bg"
              >
                {working ? "Tidying…" : `Tidy ${ready.length}`}
              </button>
            )}
          </div>
        </div>
      )}
    </>
  );
}

function plural(n: number, one: string, many = `${one}s`) {
  return `${n} ${n === 1 ? one : many}`;
}

/** Deleting worktrees: what goes, said once more before it goes. */
function Confirm({ ready, onGo, onCancel }: { ready: Candidate[]; onGo: () => void; onCancel: () => void }) {
  const worktrees = ready.filter(deletes);
  const sessions = ready.reduce((n, c) => n + c.sessions.length, 0);
  const lost = worktrees.flatMap((c) =>
    c.check && c.kind === "closed"
      ? [
          c.check.changes > 0 && `${plural(c.check.changes, "uncommitted change")} in ${c.branch}`,
          c.check.ahead > 0 && `${plural(c.check.ahead, "commit")} only on ${c.branch} (the branch stays)`,
        ].filter((x): x is string => Boolean(x))
      : [],
  );
  return (
    <div className="space-y-2 text-sm">
      <p>
        Removes {plural(worktrees.length, "worktree")}
        {sessions > 0 && `, archives ${plural(sessions, "session")}`}. A removed worktree's sessions leave nebula with it.
      </p>
      {lost.length > 0 && (
        <ul className="list-disc space-y-0.5 pl-5 text-red">
          {lost.map((l) => (
            <li key={l}>{l}</li>
          ))}
        </ul>
      )}
      <div className="flex gap-2">
        <button onClick={onGo} className="h-11 flex-1 rounded-lg bg-red text-sm font-medium text-white dark:text-bg">
          Tidy {ready.length}
        </button>
        <button onClick={onCancel} className="h-11 rounded-lg bg-surface-2 px-4 text-sm active:bg-line">
          Cancel
        </button>
      </div>
    </div>
  );
}

function ProjectGroup({
  project,
  candidates,
  picked,
  now,
  onToggle,
}: {
  project: string;
  candidates: Candidate[];
  picked: Set<string>;
  now: number;
  onToggle: (ids: string[], on: boolean) => void;
}) {
  const open = candidates.filter((c) => !c.blocked).map((c) => c.id);
  const all = open.length > 0 && open.every((id) => picked.has(id));
  return (
    <section>
      <h2 className="mb-2 flex items-center gap-2 text-xs font-semibold tracking-wide text-muted uppercase">
        <span className="flex-1">
          {project} <span className="font-normal">{candidates.length}</span>
        </span>
        {open.length > 1 && (
          <button onClick={() => onToggle(open, !all)} className="font-medium tracking-normal text-accent normal-case">
            {all ? "None" : "All"}
          </button>
        )}
      </h2>
      <ul className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
        {candidates.map((c) => (
          <Row key={c.id} candidate={c} picked={picked.has(c.id)} now={now} onToggle={(on) => onToggle([c.id], on)} />
        ))}
      </ul>
    </section>
  );
}

const KIND_LOOK: Record<TidyKind, { label: string; look: string }> = {
  merged: { label: "Merged", look: "bg-green/15 text-green" },
  closed: { label: "Closed", look: "bg-red/10 text-red" },
  stale: { label: "Stale", look: "bg-surface-2 text-muted" },
  empty: { label: "Empty", look: "bg-surface-2 text-muted" },
};

function title(c: Candidate) {
  return c.kind === "stale" ? (c.sessions[0]?.name ?? "session") : c.branch;
}

function since(iso: string, now: number) {
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return "";
  const a = ago(ms, now);
  return a === "now" ? "just now" : `${a} ago`;
}

function detail(c: Candidate, now: number): ReactNode[] {
  const parts: ReactNode[] = [];
  if (c.pr) {
    parts.push(
      <Link key="pr" to={`/prs/${c.project_id}/${c.pr.number}`} className="underline decoration-line underline-offset-2">
        PR #{c.pr.number}
      </Link>,
    );
    parts.push(`${c.kind === "merged" ? "merged" : "closed"} ${since(c.pr.at, now)}`);
  }
  switch (c.kind) {
    case "stale":
      parts.push(`finished ${ago(c.since, now)} ago`, c.is_main ? "main checkout" : <span className="font-mono">{c.branch}</span>);
      break;
    case "closed":
      if (c.check?.ahead) parts.push(`${plural(c.check.ahead, "commit")} only here`);
      if (c.check?.changes) parts.push(<span className="text-red">{plural(c.check.changes, "uncommitted change")} lost</span>);
      break;
    case "empty":
      parts.push("no sessions, nothing beyond its base");
      break;
  }
  if (c.kind !== "stale" && c.sessions.length) parts.push(`archives ${plural(c.sessions.length, "session")}`);
  if (c.archived) parts.push(`${plural(c.archived, "archived session")} go${c.archived === 1 ? "es" : ""} with it`);
  return parts;
}

function Row({ candidate: c, picked, now, onToggle }: { candidate: Candidate; picked: boolean; now: number; onToggle: (on: boolean) => void }) {
  const look = KIND_LOOK[c.kind];
  const parts = detail(c, now);
  return (
    <li>
      <label className={`flex gap-3 px-3 py-3 ${c.blocked ? "" : "cursor-pointer active:bg-surface-2"}`}>
        <input
          type="checkbox"
          className="mt-1 size-4 shrink-0 accent-[var(--accent)]"
          checked={picked && !c.blocked}
          disabled={Boolean(c.blocked)}
          onChange={(e) => onToggle(e.target.checked)}
        />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className={`shrink-0 rounded px-1.5 py-0.5 text-[11px] font-semibold ${look.look}`}>{look.label}</span>
            <span className={`truncate font-medium ${c.kind === "stale" ? "" : "font-mono text-sm"}`}>{title(c)}</span>
            {c.auto && <span className="ml-auto shrink-0 text-xs text-muted">on its own</span>}
          </div>
          <div className="mt-1 text-xs text-muted">
            {parts.map((p, i) => (
              <span key={i}>
                {i > 0 && " · "}
                {p}
              </span>
            ))}
          </div>
          {c.kind === "stale" && c.last_prompt && <div className="mt-1 line-clamp-2 text-sm text-muted">{c.last_prompt}</div>}
          {c.blocked && <div className="mt-1 text-xs text-amber">Stays for now: {c.blocked}</div>}
          {!c.blocked && c.tried && <div className="mt-1 text-xs text-amber">nebula kept it last time: {c.tried}</div>}
        </div>
      </label>
    </li>
  );
}

const LOG_SHOWN = 30;

function Log({ log, now, onUndo }: { log: TidyEntry[]; now: number; onUndo: (id: string) => void }) {
  const [all, setAll] = useState(false);
  const shown = all ? log : log.slice(0, LOG_SHOWN);
  return (
    <section className="pt-2">
      <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">What it did</h2>
      <ul className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
        {shown.map((e) => (
          <LogRow key={e.id} entry={e} now={now} onUndo={() => onUndo(e.id)} />
        ))}
      </ul>
      {log.length > LOG_SHOWN && !all && (
        <button onClick={() => setAll(true)} className="mt-2 text-sm font-medium text-accent">
          Show all {log.length}
        </button>
      )}
    </section>
  );
}

function said(e: TidyEntry): ReactNode {
  const branch = e.branch && <span className="font-mono">{e.branch}</span>;
  if (!e.ok)
    return (
      <>
        Kept {branch}: {e.message}
      </>
    );
  switch (e.kind) {
    case "stale":
      return `Archived ${plural(e.sessions.length, "stale session")}`;
    case "merged":
      return <>Cleaned up {branch}{e.pr && `, PR #${e.pr.number} merged`}</>;
    case "closed":
      return <>Removed {branch}{e.pr && `, PR #${e.pr.number} closed`}</>;
    case "empty":
      return <>Removed {branch}, which was empty</>;
  }
}

function LogRow({ entry: e, now, onUndo }: { entry: TidyEntry; now: number; onUndo: () => void }) {
  const when = ago(e.at, now);
  return (
    <li className="flex items-start gap-3 px-3 py-2.5">
      <span className={`mt-1.5 size-2 shrink-0 rounded-full ${e.ok ? "bg-green" : "bg-amber"}`} />
      <div className="min-w-0 flex-1">
        <div className={`text-sm ${e.ok ? "" : "text-amber"}`}>{said(e)}</div>
        <div className="mt-0.5 text-xs text-muted">
          {e.project}
          {e.kind === "stale" && e.sessions.length > 0 && ` · ${e.sessions.map((s) => s.name).join(", ")}`}
          {e.kind !== "stale" && e.ok && e.sessions.length > 0 && ` · ${plural(e.sessions.length, "session")} archived and removed`}
          {` · ${when === "now" ? "just now" : `${when} ago`}`}
          {e.auto && " · on its own"}
        </div>
      </div>
      {e.undo.length > 0 &&
        (e.undone ? (
          <span className="shrink-0 pt-0.5 text-xs text-muted">Undone</span>
        ) : (
          <button onClick={onUndo} className="h-8 shrink-0 rounded-lg bg-surface-2 px-2.5 text-xs font-medium hover:bg-line">
            Undo
          </button>
        ))}
    </li>
  );
}
