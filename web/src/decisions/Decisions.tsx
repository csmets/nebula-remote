import { useCallback, useEffect, useRef, useState, type ReactNode, type TouchEvent } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { api, apiPath, ApiError, errorText, type Agent, type FileDiff, type PrDetail, type Tree, type WorktreeCheck } from "../api";
import { Header, StatusDot, useNow } from "../components/ui";
import { DeleteConfirm } from "../pages/Projects";
import { Badge, Description, RefreshButton, since } from "../pages/PullRequests";
import { useLive } from "../tree";

/** One of your agents' pull requests, to keep, tune or cut. */
export interface Decision {
  project_id: string;
  project: string;
  /** The worktree on its branch. */
  worktree_id: string;
  number: number;
  title: string;
  url: string;
  head: string;
  /** The head commit shown: Keep and Cut act only while it's still this one. */
  head_sha: string;
  base: string;
  /** RFC 3339. */
  created_at: string;
  updated_at: string;
  additions: number;
  deletions: number;
  changed_files: number;
  /** UNKNOWN while GitHub works it out. */
  mergeable: "MERGEABLE" | "CONFLICTING" | "UNKNOWN";
  /** GitHub's merge state: BLOCKED means its rules (a required review, say) aren't met. */
  merge_state: string;
  /** The checks' rollup; null when there are none. */
  checks: "passing" | "failing" | "pending" | null;
  check_counts: { passed: number; failed: number; pending: number };
  review: "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | null;
  /** How Keep merges: the repo's default for you. */
  merge_method: "merge" | "squash" | "rebase";
  /** Why it can't be kept yet; empty when it's ready. */
  blockers: string[];
  /** The session that owns the branch. */
  owner: string | null;
  /** What that session said last. */
  summary: string | null;
  /** An agent's review of it (#18), once there is one. */
  review_summary: string | null;
  /** The checks' evidence, such as before and after images (#19). */
  evidence: { label: string; image: string }[];
}

interface Queue {
  /** In the order to decide them. */
  ready: Decision[];
  /** Your other open pull requests from nebula worktrees, with why. */
  waiting: Decision[];
  errors: { project_id: string; project: string; error: string }[];
}

interface Cleanup {
  worktree_id: string;
  archived: string[];
  deleted: boolean;
  /** What the check found, when the worktree was kept for you to look at. */
  check: WorktreeCheck | null;
  error: string | null;
}

interface Done {
  cleanup: Cleanup;
  /** Why the branch on GitHub is still there after a Keep. */
  branch_error: string | null;
}

// The queue is shared by the page and the inbox's badge, and kept between
// visits: asking GitHub about every project takes a second or two.
let last: Queue | null = null;
let lastAt = 0;
let inflight: Promise<Queue> | null = null;
const listeners = new Set<() => void>();
/** Pull requests just decided, kept out until the server's answer catches up. */
const decided = new Map<string, number>();
const DECIDED_FOR = 3 * 60_000;

const keyOf = (d: Pick<Decision, "project_id" | "number">) => `${d.project_id}/${d.number}`;
const isDecided = (d: Decision) => (decided.get(keyOf(d)) ?? 0) > Date.now() - DECIDED_FOR;

function publish() {
  listeners.forEach((fn) => fn());
}

/** Asks the server for the queue: `fresh` makes it ask GitHub again too. */
function loadQueue(fresh = false): Promise<Queue> {
  if (inflight && !fresh) return inflight;
  const p = api<Queue>(`/api/decisions${fresh ? "?fresh=true" : ""}`)
    .then((q) => {
      last = q;
      lastAt = Date.now();
      return q;
    })
    .finally(() => {
      if (inflight === p) inflight = null;
      publish();
    });
  inflight = p;
  return p;
}

function markDecided(d: Decision) {
  decided.set(keyOf(d), Date.now());
  publish();
}

function useQueue() {
  const [, rerender] = useState(0);
  useEffect(() => {
    const fn = () => rerender((n) => n + 1);
    listeners.add(fn);
    return () => {
      listeners.delete(fn);
    };
  }, []);
  return last;
}

/** How many are ready, asked again every couple of minutes while it's shown. */
export function useDecisionCount() {
  const queue = useQueue();
  useEffect(() => {
    const tick = () => {
      if (document.visibilityState === "visible" && Date.now() - lastAt > 60_000) loadQueue().catch(() => {});
    };
    tick();
    const timer = setInterval(tick, 120_000);
    document.addEventListener("visibilitychange", tick);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", tick);
    };
  }, []);
  return queue?.ready.filter((d) => !isDecided(d)).length ?? 0;
}

export function DecisionsIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <rect x="4" y="4" width="16" height="16" rx="3" />
      <path d="M8.5 12.5l2.5 2.5 5-6" />
    </svg>
  );
}

/** The inbox header's way in, with the number ready. */
export function DecisionsLink() {
  const count = useDecisionCount();
  return (
    <Link to="/decisions" className="relative grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label={count ? `Decisions: ${count} ready` : "Decisions"}>
      <DecisionsIcon className="size-5" />
      {count > 0 && (
        <span className="absolute top-0.5 right-0.5 grid h-4 min-w-4 place-items-center rounded-full bg-accent px-1 text-[10px] leading-none font-semibold text-white dark:text-bg">
          {count}
        </span>
      )}
    </Link>
  );
}

/** The map's toolbar link, with the number ready. */
export function DecisionsMapLink() {
  const count = useDecisionCount();
  return (
    <Link to="/decisions?from=map" className="rounded-lg px-2 py-1 text-sm text-muted hover:bg-surface-2" title="Your agents' pull requests that are ready: keep, tune or cut">
      Decisions{count > 0 && <span className="ml-1 rounded-full bg-accent px-1.5 text-xs font-semibold text-white dark:text-bg">{count}</span>}
    </Link>
  );
}

type Outcome = { decision: Decision; kind: "kept" | "cut"; done: Done };

/** The queue, one pull request per screen: swipe (or ← →) between them. */
export function DecisionsPage() {
  const { tree } = useLive();
  const [params] = useSearchParams();
  const fromMap = params.get("from") === "map";
  const queue = useQueue();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [at, setAt] = useState(0);
  /** A pull request that isn't ready, opened from the list below. */
  const [peek, setPeek] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = useCallback(async (fresh: boolean) => {
    setBusy(true);
    try {
      await loadQueue(fresh);
      setError(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    refresh(false);
  }, [refresh]);

  // GitHub works out whether a pull request merges cleanly only once asked:
  // ask again shortly when it hadn't yet.
  const unknown = Boolean(queue && [...queue.ready, ...queue.waiting].some((d) => d.mergeable === "UNKNOWN"));
  const asksAgain = useRef(0);
  useEffect(() => {
    if (!unknown || asksAgain.current >= 3) return;
    const t = setTimeout(() => {
      asksAgain.current += 1;
      loadQueue(true).catch(() => {});
    }, 5000);
    return () => clearTimeout(t);
  }, [unknown, queue]);

  const ready = queue?.ready.filter((d) => !isDecided(d)) ?? [];
  const waiting = queue?.waiting.filter((d) => !isDecided(d)) ?? [];
  const index = Math.min(at, Math.max(0, ready.length - 1));
  const peeked = peek ? [...ready, ...waiting].find((d) => keyOf(d) === peek) : undefined;
  const shown = outcome ? null : (peeked ?? ready[index] ?? null);

  const go = (step: number) => {
    setPeek(null);
    setNotice(null);
    setAt(Math.max(0, Math.min(ready.length - 1, index + step)));
    window.scrollTo({ top: 0 });
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLElement && e.target.closest("textarea, input, select");
      if (typing || outcome) return;
      if (e.key === "ArrowRight") go(1);
      if (e.key === "ArrowLeft") go(-1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const finished = (decision: Decision, kind: Outcome["kind"], done: Done) => {
    markDecided(decision);
    setPeek(null);
    setOutcome({ decision, kind, done });
    loadQueue(true).catch(() => {});
  };

  const tuned = (decision: Decision, to: string) => {
    markDecided(decision);
    setPeek(null);
    setNotice(`Sent to ${to}. #${decision.number} comes back here once its turn ends.`);
    window.scrollTo({ top: 0 });
  };

  return (
    <>
      <Header
        back={fromMap ? "/map" : true}
        title={
          <div className="min-w-0">
            <div className="truncate text-lg leading-tight font-semibold">Decisions</div>
            {queue && (
              <div className="truncate text-xs text-muted">
                {ready.length === 0 ? "Nothing ready" : peeked && !ready.includes(peeked) ? `${ready.length} ready` : `${index + 1} of ${ready.length} ready`}
              </div>
            )}
          </div>
        }
        right={<RefreshButton busy={busy} onClick={() => refresh(true)} />}
      />
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4 pb-40">
        {notice && (
          <button onClick={() => setNotice(null)} className="w-full rounded-lg bg-accent/10 p-3 text-left text-sm text-accent">
            {notice}
          </button>
        )}
        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {queue?.errors.map((e) => (
          <p key={e.project_id} className="rounded-lg bg-amber/10 p-3 text-sm text-amber">
            Couldn't ask GitHub about {e.project}: {e.error}
          </p>
        ))}
        {!queue && !error && <p className="py-8 text-center text-sm text-muted">Asking GitHub…</p>}

        {outcome && (
          <OutcomeCard
            outcome={outcome}
            more={ready.length > 0}
            onNext={() => {
              setOutcome(null);
              setAt(Math.min(index, Math.max(0, ready.length - 1)));
              window.scrollTo({ top: 0 });
            }}
            fromMap={fromMap}
          />
        )}

        {shown && tree && (
          <>
            {peeked && !ready.includes(peeked) && (
              <button onClick={() => setPeek(null)} className="text-sm font-medium text-accent">
                ← Back to the ready ones
              </button>
            )}
            <Swipe onSwipe={(step) => !peeked && go(step)}>
              <DecisionCard key={`${keyOf(shown)}@${shown.head_sha}`} decision={shown} tree={tree} fromMap={fromMap} onFinished={finished} onTuned={tuned} />
            </Swipe>
            {!peeked && ready.length > 1 && <Pager index={index} count={ready.length} onGo={go} />}
          </>
        )}

        {queue && !outcome && ready.length === 0 && (
          <p className="rounded-xl border border-line bg-surface p-6 text-center text-sm text-muted">
            Nothing to decide. {waiting.length ? "Your agents' other pull requests aren't ready yet:" : "Your agents have no open pull requests."}
          </p>
        )}

        {waiting.length > 0 && <Waiting decisions={waiting} open={peek} onOpen={(d) => {
          setOutcome(null);
          setNotice(null);
          setPeek(keyOf(d));
          window.scrollTo({ top: 0 });
        }} />}
      </main>
    </>
  );
}

/** Left and right swipes, told apart from scrolling. */
function Swipe({ onSwipe, children }: { onSwipe: (step: number) => void; children: ReactNode }) {
  const start = useRef<{ x: number; y: number } | null>(null);
  return (
    <div
      onTouchStart={(e: TouchEvent) => {
        const t = e.touches[0];
        const inField = e.target instanceof HTMLElement && e.target.closest("textarea, input, select, pre, .overflow-x-auto");
        start.current = inField ? null : { x: t.clientX, y: t.clientY };
      }}
      onTouchEnd={(e: TouchEvent) => {
        const from = start.current;
        start.current = null;
        if (!from) return;
        const t = e.changedTouches[0];
        const dx = t.clientX - from.x;
        const dy = t.clientY - from.y;
        if (Math.abs(dx) > 70 && Math.abs(dx) > 2 * Math.abs(dy)) onSwipe(dx < 0 ? 1 : -1);
      }}
    >
      {children}
    </div>
  );
}

function Pager({ index, count, onGo }: { index: number; count: number; onGo: (step: number) => void }) {
  const arrow = "grid size-10 place-items-center rounded-full bg-surface-2 active:bg-line disabled:opacity-30";
  return (
    <div className="flex items-center justify-center gap-4">
      <button className={arrow} onClick={() => onGo(-1)} disabled={index === 0} aria-label="Previous">
        ‹
      </button>
      <div className="flex gap-1.5">
        {Array.from({ length: Math.min(count, 12) }, (_, i) => (
          <span key={i} className={`size-1.5 rounded-full ${i === index ? "bg-accent" : "bg-line"}`} />
        ))}
      </div>
      <button className={arrow} onClick={() => onGo(1)} disabled={index >= count - 1} aria-label="Next">
        ›
      </button>
    </div>
  );
}

function Waiting({ decisions, open, onOpen }: { decisions: Decision[]; open: string | null; onOpen: (d: Decision) => void }) {
  return (
    <section>
      <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">
        Not ready <span className="font-normal">{decisions.length}</span>
      </h2>
      <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
        {decisions.map((d) => (
          <button
            key={keyOf(d)}
            onClick={() => onOpen(d)}
            className={`block w-full px-3 py-2.5 text-left active:bg-surface-2 ${open === keyOf(d) ? "bg-surface-2" : ""}`}
          >
            <div className="flex items-baseline gap-2">
              <span className="shrink-0 font-mono text-xs text-muted">#{d.number}</span>
              <span className="min-w-0 flex-1 truncate text-sm font-medium">{d.title}</span>
              <span className="shrink-0 text-xs text-muted">{d.project}</span>
            </div>
            <div className="mt-0.5 truncate text-xs text-amber">{d.blockers.join(" ")}</div>
          </button>
        ))}
      </div>
    </section>
  );
}

const METHOD: Record<Decision["merge_method"], string> = {
  merge: "a merge commit",
  squash: "squash and merge",
  rebase: "rebase and merge",
};

/** Sessions living in the worktree, the owner first. */
function sessionsOf(tree: Tree, d: Decision) {
  return tree.agents
    .filter((a) => a.worktree_id === d.worktree_id && a.role !== "orchestrator")
    .sort((a, b) => Number(b.id === d.owner) - Number(a.id === d.owner) || b.status_changed_at - a.status_changed_at);
}

// Asking GitHub again for a card swiped back to costs a second: keep them.
const details = new Map<string, PrDetail>();
const diffs = new Map<string, FileDiff[]>();

/** What a decision needs, on one screen. */
function DecisionCard({
  decision: d,
  tree,
  fromMap,
  onFinished,
  onTuned,
}: {
  decision: Decision;
  tree: Tree;
  fromMap: boolean;
  onFinished: (d: Decision, kind: Outcome["kind"], done: Done) => void;
  onTuned: (d: Decision, to: string) => void;
}) {
  const now = useNow();
  const key = `${keyOf(d)}@${d.head_sha}`;
  const [detail, setDetail] = useState<PrDetail | null>(() => details.get(key) ?? null);
  const [files, setFiles] = useState<FileDiff[] | null>(() => diffs.get(key) ?? null);
  const [sheet, setSheet] = useState<"keep" | "tune" | "cut" | null>(null);
  const sessions = sessionsOf(tree, d);
  const owner = sessions.find((a) => a.id === d.owner) ?? sessions[0];
  const sessionHref = (id: string) => (fromMap ? `/map?agent=${id}` : `/s/${id}`);
  const prHref = `/prs/${d.project_id}/${d.number}${fromMap ? "?from=map" : ""}`;

  useEffect(() => {
    let live = true;
    api<PrDetail>(apiPath`/api/projects/${d.project_id}/prs/${d.number}`).then(
      (x) => {
        details.set(key, x);
        if (live) setDetail(x);
      },
      () => {},
    );
    api<FileDiff[]>(apiPath`/api/projects/${d.project_id}/prs/${d.number}/diff`).then(
      (x) => {
        diffs.set(key, x);
        if (live) setFiles(x);
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [d.project_id, d.number, key]);

  return (
    <>
      <article className="space-y-4">
        <section className="rounded-xl border border-line bg-surface p-4">
          <div className="flex items-baseline gap-2 text-xs text-muted">
            <span className="truncate">{d.project}</span>
            <span className="font-mono">#{d.number}</span>
            <span className="ml-auto shrink-0">opened {since(d.created_at, now)}</span>
          </div>
          <h1 className="mt-1.5 text-lg leading-snug font-semibold">{d.title}</h1>
          <div className="mt-1 truncate font-mono text-xs text-muted">
            {d.head} → {d.base}
          </div>
          <Facts d={d} />
        </section>

        {d.blockers.length > 0 && (
          <section className="rounded-xl border border-amber/40 bg-amber/10 p-3 text-sm">
            <div className="font-medium text-amber">Not ready to keep</div>
            <ul className="mt-1 list-disc space-y-0.5 pl-5">
              {d.blockers.map((b) => (
                <li key={b}>{b}</li>
              ))}
            </ul>
          </section>
        )}

        <section className="rounded-xl border border-line bg-surface p-4">
          <h2 className="text-xs font-semibold tracking-wide text-muted uppercase">What the agent says</h2>
          {d.summary ? <p className="mt-1.5 text-[15px] leading-relaxed">{d.summary}</p> : <p className="mt-1.5 text-sm text-muted">No summary from its session.</p>}
          {sessions.length > 0 ? (
            <div className="mt-3 flex flex-wrap gap-1.5">
              {sessions.map((a) => (
                <Link key={a.id} to={sessionHref(a.id)} className="inline-flex items-center gap-1.5 rounded-full bg-surface-2 px-2.5 py-1 text-xs active:bg-line">
                  <StatusDot agent={a} />
                  {a.name}
                </Link>
              ))}
            </div>
          ) : (
            <p className="mt-2 text-xs text-muted">No session is on this branch any more.</p>
          )}
        </section>

        {d.review_summary && (
          <section className="rounded-xl border border-line bg-surface p-4">
            <h2 className="text-xs font-semibold tracking-wide text-muted uppercase">Review</h2>
            <p className="mt-1.5 text-sm whitespace-pre-wrap">{d.review_summary}</p>
          </section>
        )}

        {d.evidence.length > 0 && (
          <section>
            <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">What it looks like</h2>
            <div className="grid grid-cols-2 gap-2">
              {d.evidence.map((e) => (
                <figure key={e.image} className="overflow-hidden rounded-xl border border-line bg-surface">
                  <img src={e.image} alt={e.label} loading="lazy" className="w-full" />
                  <figcaption className="px-2 py-1.5 text-xs text-muted">{e.label}</figcaption>
                </figure>
              ))}
            </div>
          </section>
        )}

        <Files files={files} total={d.changed_files} href={prHref} />

        {detail?.body.trim() && (
          <Description body={detail.body} image={(src) => `${apiPath`/api/projects/${d.project_id}/prs/${d.number}/image`}?src=${encodeURIComponent(src)}`} />
        )}
      </article>

      <ActionBar>
        {sheet === "keep" && <KeepSheet d={d} sessions={sessions.length} onCancel={() => setSheet(null)} onDone={(done) => onFinished(d, "kept", done)} />}
        {sheet === "cut" && <CutSheet d={d} sessions={sessions.length} onCancel={() => setSheet(null)} onDone={(done) => onFinished(d, "cut", done)} />}
        {sheet === "tune" && <TuneSheet d={d} sessions={sessions} preferred={owner} onCancel={() => setSheet(null)} onSent={(to) => onTuned(d, to)} />}
        {sheet === null && (
          <div className="flex gap-2">
            <button onClick={() => setSheet("cut")} className="h-12 flex-1 rounded-xl bg-surface-2 font-medium text-red active:bg-line">
              Cut
            </button>
            <button
              onClick={() => setSheet("tune")}
              disabled={sessions.length === 0}
              className="h-12 flex-1 rounded-xl bg-surface-2 font-medium active:bg-line disabled:opacity-40"
            >
              Tune
            </button>
            <button
              onClick={() => setSheet("keep")}
              disabled={d.blockers.length > 0}
              className="h-12 flex-[1.4] rounded-xl bg-accent font-medium text-white active:opacity-80 disabled:opacity-40 dark:text-bg"
            >
              Keep
            </button>
          </div>
        )}
      </ActionBar>
    </>
  );
}

/** Size, checks, mergeability and review, in a line of badges. */
function Facts({ d }: { d: Decision }) {
  const { passed, failed, pending } = d.check_counts;
  const checks =
    d.checks === null
      ? (["No checks ran", "bg-surface-2 text-muted"] as const)
      : d.checks === "passing"
        ? ([`✓ ${passed || "All"} check${passed === 1 ? "" : "s"} passed`, "bg-green/15 text-green"] as const)
        : d.checks === "failing"
          ? ([`✗ ${failed || "A"} check${failed === 1 ? "" : "s"} failing`, "bg-red/15 text-red"] as const)
          : ([`● ${pending || "Some"} check${pending === 1 ? "" : "s"} running`, "bg-amber/15 text-amber"] as const);
  const merges =
    d.mergeable === "MERGEABLE"
      ? (["Merges cleanly", "bg-green/15 text-green"] as const)
      : d.mergeable === "CONFLICTING"
        ? (["Conflicts", "bg-red/15 text-red"] as const)
        : (["Checking mergeability…", "bg-surface-2 text-muted"] as const);
  return (
    <>
      <div className="mt-2 font-mono text-sm">
        <span className="text-green">+{d.additions}</span> <span className="text-red">−{d.deletions}</span>
        <span className="text-muted">
          {" "}
          · {d.changed_files} file{d.changed_files === 1 ? "" : "s"}
        </span>
      </div>
      <div className="mt-2 flex flex-wrap gap-1.5">
        <Badge look={checks[1]}>{checks[0]}</Badge>
        <Badge look={merges[1]}>{merges[0]}</Badge>
        {d.review === "APPROVED" && <Badge look="bg-green/15 text-green">Approved</Badge>}
        {d.review === "CHANGES_REQUESTED" && <Badge look="bg-red/15 text-red">Changes requested</Badge>}
        {d.review === "REVIEW_REQUIRED" && <Badge look="bg-surface-2 text-muted">Review required</Badge>}
      </div>
      {d.merge_state === "BLOCKED" && d.mergeable === "MERGEABLE" && (
        <p className="mt-2 text-xs text-muted">GitHub says the base branch's rules aren't met yet (a required review?), so it may refuse the merge.</p>
      )}
      {d.merge_state === "BEHIND" && <p className="mt-2 text-xs text-muted">It's behind {d.base}; GitHub may want it brought up to date first.</p>}
    </>
  );
}

const FILES_SHOWN = 12;

function Files({ files, total, href }: { files: FileDiff[] | null; total: number; href: string }) {
  const [all, setAll] = useState(false);
  const shown = files && !all ? files.slice(0, FILES_SHOWN) : files;
  return (
    <section>
      <div className="mb-2 flex items-baseline">
        <h2 className="text-xs font-semibold tracking-wide text-muted uppercase">
          Files <span className="font-normal">{total}</span>
        </h2>
        <Link to={href} className="ml-auto text-xs font-medium text-accent">
          Read the diff
        </Link>
      </div>
      <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
        {!files && <p className="px-3 py-2.5 text-sm text-muted">Loading…</p>}
        {shown?.map((f) => (
          <Link key={f.path} to={href} className="flex items-baseline gap-2 px-3 py-2 active:bg-surface-2">
            <span className="min-w-0 flex-1 truncate font-mono text-xs" title={f.path}>
              {f.path}
            </span>
            <span className="shrink-0 font-mono text-xs">
              {f.binary ? (
                <span className="text-muted">binary</span>
              ) : (
                <>
                  <span className="text-green">+{f.added}</span> <span className="text-red">−{f.removed}</span>
                </>
              )}
            </span>
          </Link>
        ))}
        {files && files.length > FILES_SHOWN && !all && (
          <button onClick={() => setAll(true)} className="w-full px-3 py-2 text-left text-xs font-medium text-accent">
            {files.length - FILES_SHOWN} more
          </button>
        )}
      </div>
    </section>
  );
}

/** Stays at the bottom of the screen, over the card. */
function ActionBar({ children }: { children: ReactNode }) {
  return (
    <div className="fixed inset-x-0 bottom-0 z-20 border-t border-line bg-bg/95 backdrop-blur" style={{ paddingBottom: "env(safe-area-inset-bottom)" }}>
      <div className="mx-auto max-w-2xl px-4 py-3">{children}</div>
    </div>
  );
}

function Sheet({ title, detail, children }: { title: ReactNode; detail?: ReactNode; children: ReactNode }) {
  return (
    <div className="space-y-3">
      <div>
        <div className="font-medium">{title}</div>
        {detail && <div className="mt-0.5 text-sm text-muted">{detail}</div>}
      </div>
      {children}
    </div>
  );
}

function SheetButtons({
  yes,
  busy,
  look,
  disabled,
  onYes,
  onCancel,
}: {
  yes: string;
  busy: boolean;
  look: "accent" | "red";
  disabled?: boolean;
  onYes: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="flex gap-2">
      <button onClick={onCancel} disabled={busy} className="h-11 flex-1 rounded-xl bg-surface-2 font-medium active:bg-line disabled:opacity-40">
        Cancel
      </button>
      <button
        onClick={onYes}
        disabled={busy || disabled}
        className={`flex h-11 flex-[1.4] items-center justify-center gap-2 rounded-xl font-medium text-white active:opacity-80 disabled:opacity-40 dark:text-bg ${look === "red" ? "bg-red" : "bg-accent"}`}
      >
        {busy && <span className="size-4 animate-spin rounded-full border-2 border-current border-t-transparent" />}
        {yes}
      </button>
    </div>
  );
}

const sessionsText = (n: number) => (n === 0 ? "" : n === 1 ? "Its session is archived" : `Its ${n} sessions are archived`);

/** Merging is outward-facing: it's always asked first. */
function KeepSheet({ d, sessions, onCancel, onDone }: { d: Decision; sessions: number; onCancel: () => void; onDone: (done: Done) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      onDone(await api<Done>(apiPath`/api/decisions/${d.project_id}/${d.number}/keep`, { body: { head_sha: d.head_sha } }));
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };
  const after = [sessionsText(sessions), "the worktree is deleted if nothing in it would be lost"].filter(Boolean).join(", and ");
  return (
    <Sheet
      title={
        <>
          Merge #{d.number} into <span className="font-mono">{d.base}</span>?
        </>
      }
      detail={`On GitHub, with ${METHOD[d.merge_method]}, and its branch there is deleted. ${after[0].toUpperCase()}${after.slice(1)}.`}
    >
      {error && <p className="max-h-32 overflow-y-auto rounded-lg bg-red/10 p-2.5 text-sm whitespace-pre-wrap text-red">{error}</p>}
      <SheetButtons yes={busy ? "Merging…" : "Merge"} busy={busy} look="accent" onYes={run} onCancel={onCancel} />
    </Sheet>
  );
}

function CutSheet({ d, sessions, onCancel, onDone }: { d: Decision; sessions: number; onCancel: () => void; onDone: (done: Done) => void }) {
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      onDone(await api<Done>(apiPath`/api/decisions/${d.project_id}/${d.number}/cut`, { body: { head_sha: d.head_sha, reason } }));
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };
  const after = [sessionsText(sessions), "the worktree is deleted after the check"].filter(Boolean).join(", and ");
  return (
    <Sheet title={`Close #${d.number} without merging?`} detail={`Its branch stays on GitHub, so it can be reopened. ${after[0].toUpperCase()}${after.slice(1)}.`}>
      <textarea
        autoFocus
        value={reason}
        onChange={(e) => setReason(e.target.value)}
        rows={2}
        placeholder="Why (optional): posted on the pull request"
        className="w-full resize-none rounded-xl border border-line bg-surface px-3 py-2.5 text-[15px] outline-none [field-sizing:content] focus:border-accent"
      />
      {error && <p className="max-h-32 overflow-y-auto rounded-lg bg-red/10 p-2.5 text-sm whitespace-pre-wrap text-red">{error}</p>}
      <SheetButtons yes={busy ? "Closing…" : `Close #${d.number}`} busy={busy} look="red" onYes={run} onCancel={onCancel} />
    </Sheet>
  );
}

/** A change for the session on the branch, typed as a reply to it. */
function TuneSheet({
  d,
  sessions,
  preferred,
  onCancel,
  onSent,
}: {
  d: Decision;
  sessions: Agent[];
  preferred: Agent | undefined;
  onCancel: () => void;
  onSent: (to: string) => void;
}) {
  const [to, setTo] = useState(preferred?.id ?? sessions[0]?.id ?? "");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The session has a question open: sending again dismisses it first. */
  const [asking, setAsking] = useState(false);
  const agent = sessions.find((a) => a.id === to);
  const send = async (dismiss: boolean) => {
    if (!text.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      await api(apiPath`/api/decisions/${d.project_id}/${d.number}/tune`, { body: { text, agent: to || null, dismiss } });
      onSent(agent?.name ?? "its session");
    } catch (e) {
      setAsking(e instanceof ApiError && e.status === 409 && e.message.includes("question is open"));
      setError(errorText(e));
      setBusy(false);
    }
  };
  return (
    <Sheet title="Tune it" detail={`Goes straight to the session. #${d.number} leaves the queue until its turn ends.`}>
      {sessions.length > 1 && (
        <div className="flex flex-wrap gap-1.5">
          {sessions.map((a) => (
            <button
              key={a.id}
              onClick={() => setTo(a.id)}
              className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs ${a.id === to ? "bg-accent/15 text-accent" : "bg-surface-2"}`}
            >
              <StatusDot agent={a} />
              {a.name}
            </button>
          ))}
        </div>
      )}
      <textarea
        autoFocus
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) send(false);
        }}
        rows={2}
        placeholder={`What to change, for ${agent?.name ?? "the session"}: “darker, 0.6 not 0.4”`}
        className="max-h-48 w-full resize-none rounded-xl border border-line bg-surface px-3 py-2.5 text-[15px] outline-none [field-sizing:content] focus:border-accent"
      />
      {error && <p className="rounded-lg bg-red/10 p-2.5 text-sm text-red">{error}</p>}
      <SheetButtons
        yes={busy ? "Sending…" : asking ? "Dismiss it and send" : `Send to ${agent?.name ?? "session"}`}
        busy={busy}
        look="accent"
        disabled={!text.trim()}
        onYes={() => send(asking)}
        onCancel={onCancel}
      />
    </Sheet>
  );
}

/** What Keep or Cut did, and the worktree's fate when the check found something. */
function OutcomeCard({ outcome, more, onNext, fromMap }: { outcome: Outcome; more: boolean; onNext: () => void; fromMap: boolean }) {
  const { decision: d, kind, done } = outcome;
  const navigate = useNavigate();
  const { cleanup } = done;
  const [deleting, setDeleting] = useState(false);
  const [deleted, setDeleted] = useState(cleanup.deleted);
  const [kept, setKept] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const remove = async (force: boolean) => {
    setDeleting(true);
    setError(null);
    try {
      await api(apiPath`/api/worktrees/${cleanup.worktree_id}/delete`, { body: { force } });
      setDeleted(true);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setDeleting(false);
    }
  };
  const n = cleanup.archived.length;
  return (
    <section className="space-y-3 rounded-xl border border-line bg-surface p-4">
      <div className="flex items-center gap-2">
        <span className={`grid size-8 place-items-center rounded-full ${kind === "kept" ? "bg-green/15 text-green" : "bg-surface-2 text-muted"}`}>
          {kind === "kept" ? "✓" : "✕"}
        </span>
        <div className="min-w-0">
          <div className="font-medium">
            {kind === "kept" ? "Merged" : "Closed"} #{d.number}
            {kind === "kept" && (
              <>
                {" "}
                into <span className="font-mono">{d.base}</span>
              </>
            )}
          </div>
          <div className="truncate text-sm text-muted">{d.title}</div>
        </div>
      </div>
      <ul className="space-y-1 text-sm">
        {deleted ? (
          <li>Deleted the worktree{n > 0 && `, and ${n === 1 ? "its session" : `its ${n} sessions`} with it`}.</li>
        ) : (
          n > 0 && <li>Archived {n === 1 ? "its session" : `its ${n} sessions`}: restore from Archived on the map.</li>
        )}
        {kept && <li>Kept the worktree.</li>}
        {done.branch_error && <li className="text-amber">The branch on GitHub is still there: {done.branch_error}</li>}
        {cleanup.error && <li className="text-red">{cleanup.error}</li>}
      </ul>
      {!deleted && !kept && cleanup.check && (
        <>
          <p className="text-sm text-muted">The check found something in the worktree, so it's still there:</p>
          <DeleteConfirm check={cleanup.check} sessions={0} busy={deleting} onDelete={remove} onCancel={() => setKept(true)} />
        </>
      )}
      {error && <p className="text-sm text-red">{error}</p>}
      <div className="flex gap-2 pt-1">
        {more ? (
          <button onClick={onNext} className="h-11 flex-1 rounded-xl bg-accent font-medium text-white active:opacity-80 dark:text-bg">
            Next decision
          </button>
        ) : (
          <button onClick={() => navigate(fromMap ? "/map" : "/")} className="h-11 flex-1 rounded-xl bg-accent font-medium text-white active:opacity-80 dark:text-bg">
            {fromMap ? "Back to the map" : "Back to the inbox"}
          </button>
        )}
      </div>
    </section>
  );
}
