import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { ago, api, apiPath, errorText, projectsByActivity, type Agent, type Issue, type IssueDetail, type IssueList as Listed, type Tree } from "../api";
import { field, Segmented } from "../components/form";
import { Header, StatusDot, useNow } from "../components/ui";
import { Badge, Description, GitHubText, RefreshButton, since } from "../pages/PullRequests";
import { useLive } from "../tree";

/** A new session for a GitHub issue: nebula's ISSUE SESSION, told which
 * issue it's fixing every time it starts. */
export type FromIssue = { project: string; number: number; title: string; url: string };

// Asking GitHub takes a second or two, so the last answers are kept for the
// next screen to show at once while it asks again.
const lists = new Map<string, Listed>();
const details = new Map<string, IssueDetail>();
const LAST_PROJECT = "nebula-remote.issues.project";

function remembered() {
  try {
    return localStorage.getItem(LAST_PROJECT);
  } catch {
    return null;
  }
}

function remember(projectId: string) {
  try {
    localStorage.setItem(LAST_PROJECT, projectId);
  } catch {
    // Private mode: the page just won't remember.
  }
}

/** The task an issue session starts with, as nebula's ISSUES MODAL words it. */
export function issueTask(issue: { number: number; title: string; url: string }) {
  const title = issue.title.trim();
  return title ? `Fix GitHub issue #${issue.number}: ${title} (${issue.url})` : `Fix GitHub issue #${issue.number} (${issue.url})`;
}

/** The branch nebula cuts for an issue session: `issue-15-fix-login-redirect`,
 * whole words up to 40 characters, with `-2`, `-3`… when it's taken. */
export function issueBranch(number: number, title: string, taken: string[]) {
  const MAX = 40;
  let slug = "";
  for (const word of title.split(/[^A-Za-z0-9]+/).filter(Boolean)) {
    const w = word.toLowerCase();
    if (slug.length + (slug ? w.length + 1 : w.length) > MAX) {
      if (!slug) slug = w.slice(0, MAX);
      break;
    }
    slug = slug ? `${slug}-${w}` : w;
  }
  const base = slug ? `issue-${number}-${slug}` : `issue-${number}`;
  if (!taken.includes(base)) return base;
  let n = 2;
  while (taken.includes(`${base}-${n}`)) n++;
  return `${base}-${n}`;
}

/** The number in an issue's address: `…/issues/15` is 15. */
export function issueNumber(url: string | null | undefined) {
  const n = url?.match(/\/issues\/(\d+)/)?.[1];
  return n ? Number(n) : null;
}

const sameIssue = (a: string, b: string) => a.replace(/\/+$/, "") === b.replace(/\/+$/, "");

/** The sessions started for an issue, the most recently active first. */
export function sessionsFor(tree: Tree | null, url: string): Agent[] {
  return (tree?.agents ?? []).filter((a) => a.issue_url && sameIssue(a.issue_url, url)).sort((a, b) => b.status_changed_at - a.status_changed_at);
}

export type IssuesState = { list: Listed | null; error: string | null; busy: boolean; reload: () => void };

/** A project's open issues: the last answer at once, then GitHub's. */
export function useIssues(projectId: string): IssuesState {
  const [list, setList] = useState<Listed | null>(() => lists.get(projectId) ?? null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    async (live: () => boolean = () => true) => {
      if (!projectId) return;
      setBusy(true);
      try {
        const fresh = await api<Listed>(apiPath`/api/projects/${projectId}/issues`);
        lists.set(projectId, fresh);
        if (!live()) return;
        setList(fresh);
        setError(null);
      } catch (e) {
        if (live()) setError(errorText(e));
      } finally {
        if (live()) setBusy(false);
      }
    },
    [projectId],
  );

  useEffect(() => {
    let live = true;
    setList(lists.get(projectId) ?? null);
    setError(null);
    load(() => live);
    return () => {
      live = false;
    };
  }, [projectId, load]);

  return { list, error, busy, reload: () => load() };
}

/** How many open issues a project's list holds, once it's known. */
export function openIssues(state: IssuesState) {
  return state.list?.total ?? 0;
}

type Filter = "all" | "assigned";

/** A project's open issues, to search and pick one from. */
export function IssueList({
  state,
  tree,
  onOpen,
  href,
}: {
  state: IssuesState;
  tree: Tree | null;
  /** In place (the map's panel)… */
  onOpen?: (number: number) => void;
  /** …or as a link (the phone's pages). */
  href?: (number: number) => string;
}) {
  const { list, error } = state;
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const assigned = list?.issues.filter((i) => i.assigned) ?? [];
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = (filter === "assigned" ? assigned : (list?.issues ?? [])).filter((i) => {
    const hay = `#${i.number} ${i.title} ${i.author} ${i.labels.map((l) => l.name).join(" ")}`.toLowerCase();
    return words.every((w) => hay.includes(w));
  });

  return (
    <div className="space-y-3">
      {list && list.issues.length > 0 && (
        <input className={field} value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter: #15, words, a label…" type="search" />
      )}
      {list && assigned.length > 0 && (
        <Segmented<Filter>
          value={filter}
          onChange={setFilter}
          options={[
            ["all", `All (${list.issues.length})`],
            ["assigned", `Assigned to you (${assigned.length})`],
          ]}
        />
      )}
      {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
      {!list && !error && <p className="py-8 text-center text-sm text-muted">Asking GitHub…</p>}
      {list && list.issues.length === 0 && (
        <p className="rounded-xl border border-line bg-surface p-6 text-center text-sm text-muted">No open issues.</p>
      )}
      {list && list.issues.length > 0 && shown.length === 0 && <p className="py-4 text-center text-sm text-muted">No open issue matches.</p>}
      {shown.length > 0 && (
        <ul className="space-y-2">
          {shown.map((issue) => (
            <li key={issue.number}>
              <IssueRow issue={issue} agents={sessionsFor(tree, issue.url)} onOpen={onOpen} href={href} />
            </li>
          ))}
        </ul>
      )}
      {list && !query && filter === "all" && list.total > list.issues.length && (
        <p className="text-center text-xs text-muted">
          The newest {list.issues.length} of {list.total}.
        </p>
      )}
    </div>
  );
}

function IssueRow({
  issue,
  agents,
  onOpen,
  href,
}: {
  issue: Issue;
  agents: Agent[];
  onOpen?: (number: number) => void;
  href?: (number: number) => string;
}) {
  const now = useNow();
  const body = (
    <>
      <div className="flex items-baseline gap-2">
        <span className="shrink-0 font-mono text-xs text-muted">#{issue.number}</span>
        <span className="min-w-0 flex-1 font-medium">{issue.title}</span>
        <span className="shrink-0 text-xs text-muted">{ago(Date.parse(issue.created_at), now)}</span>
      </div>
      <div className="mt-1 flex flex-wrap items-center gap-x-2 text-xs text-muted">
        <span>{issue.author || "ghost"}</span>
        {issue.comments > 0 && (
          <span className="inline-flex items-center gap-1">
            <CommentIcon /> {issue.comments}
          </span>
        )}
        {issue.assigned && <span className="text-accent">Assigned to you</span>}
      </div>
      {(issue.labels.length > 0 || agents.length > 0) && (
        <div className="mt-2 flex flex-wrap gap-1.5">
          <SessionsBadge agents={agents} />
          {issue.labels.map((l) => (
            <IssueLabel key={l.name} label={l} />
          ))}
        </div>
      )}
    </>
  );
  const look = `block w-full rounded-xl border border-l-4 border-line bg-surface p-3 text-left hover:bg-surface-2 active:bg-surface-2 ${agents.length ? "border-l-accent" : ""}`;
  return href ? (
    <Link to={href(issue.number)} className={look}>
      {body}
    </Link>
  ) : (
    <button type="button" onClick={() => onOpen?.(issue.number)} className={look}>
      {body}
    </button>
  );
}

function SessionsBadge({ agents }: { agents: Agent[] }) {
  if (!agents.length) return null;
  const urgent = agents.find((a) => a.status === "needs_feedback") ?? agents.find((a) => a.status === "running") ?? agents[0];
  return (
    <Badge look="bg-surface-2 text-text">
      <StatusDot agent={urgent} />
      {agents.length} session{agents.length === 1 ? "" : "s"}
    </Badge>
  );
}

function IssueLabel({ label }: { label: { name: string; color: string } }) {
  const color = /^[0-9a-f]{6}$/i.test(label.color) ? `#${label.color}` : "currentColor";
  return (
    <span className="inline-flex items-center gap-1 rounded-full border border-line px-2 py-0.5 text-[11px] text-muted">
      <span className="size-2 rounded-full" style={{ background: color }} />
      {label.name}
    </span>
  );
}

function CommentIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round">
      <path d="M4 5h16v11H9l-5 4z" />
    </svg>
  );
}

/** One issue: where it stands, its sessions, one to start, and what's been
 * said on it. */
export function IssueView({
  projectId,
  number,
  tree,
  onStart,
  openSession,
}: {
  projectId: string;
  number: number;
  tree: Tree | null;
  onStart: (from: FromIssue) => void;
  openSession: (agentId: string) => void;
}) {
  const now = useNow();
  const key = `${projectId}/${number}`;
  // The list's row shows at once; the full answer fills in behind it.
  const [detail, setDetail] = useState<IssueDetail | null>(() => details.get(key) ?? null);
  const [error, setError] = useState<string | null>(null);
  const row = lists.get(projectId)?.issues.find((i) => i.number === number);
  const issue: Issue | null = detail ?? row ?? null;

  useEffect(() => {
    let live = true;
    setDetail(details.get(key) ?? null);
    setError(null);
    api<IssueDetail>(apiPath`/api/projects/${projectId}/issues/${number}`).then(
      (d) => {
        details.set(key, d);
        if (live) setDetail(d);
      },
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [projectId, number, key]);

  const agents = issue ? sessionsFor(tree, issue.url) : [];
  const image = (src: string) => `${apiPath`/api/projects/${projectId}/issues/${number}/image`}?src=${encodeURIComponent(src)}`;
  const closed = detail?.state === "closed";

  if (!issue) return error ? <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p> : <p className="py-8 text-center text-sm text-muted">Asking GitHub…</p>;
  return (
    <div className="space-y-4">
      {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
      <section className="rounded-xl border border-line bg-surface p-4">
        <h1 className="text-lg leading-snug font-semibold">
          {issue.title} <span className="font-normal text-muted">#{issue.number}</span>
        </h1>
        <div className="mt-1.5 text-xs text-muted">
          {issue.author || "ghost"} · opened {since(issue.created_at, now)} · updated {since(issue.updated_at, now)}
        </div>
        {issue.assignees.length > 0 && <div className="mt-1 text-xs text-muted">Assigned to {issue.assignees.join(", ")}</div>}
        <div className="mt-2 flex flex-wrap gap-1.5">
          {closed && <Badge look="bg-red/15 text-red">Closed</Badge>}
          {issue.labels.map((l) => (
            <IssueLabel key={l.name} label={l} />
          ))}
          <a href={issue.url} target="_blank" rel="noreferrer" className="ml-auto text-xs font-medium text-accent">
            On GitHub ↗
          </a>
        </div>
      </section>

      {agents.length > 0 && (
        <section>
          <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">
            Sessions on it <span className="font-normal">{agents.length}</span>
          </h2>
          <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
            {agents.map((a) => {
              const w = tree?.worktrees.find((x) => x.id === a.worktree_id);
              return (
                <button key={a.id} type="button" onClick={() => openSession(a.id)} className="flex w-full items-center gap-2 px-3 py-2.5 text-left hover:bg-surface-2 active:bg-surface-2">
                  <StatusDot agent={a} />
                  <span className="min-w-0 flex-1 truncate text-sm">{a.name}</span>
                  {w && <span className="max-w-[40%] shrink-0 truncate font-mono text-xs text-muted">{w.is_main ? "root" : w.branch}</span>}
                  <span className="shrink-0 text-xs text-muted">{ago(a.status_changed_at, now)}</span>
                </button>
              );
            })}
          </div>
        </section>
      )}

      {!closed && (
        <button
          type="button"
          onClick={() => onStart({ project: projectId, number: issue.number, title: issue.title, url: issue.url })}
          className="flex h-12 w-full items-center justify-center gap-2 rounded-xl bg-accent font-medium text-white dark:text-bg"
        >
          {agents.length ? "Start another session on it" : "Start a session on it"}
        </button>
      )}

      {issue.body.trim() ? (
        <Description body={issue.body} image={image} />
      ) : (
        <p className="text-sm text-muted">No description.</p>
      )}

      {detail && detail.thread.length > 0 && (
        <section>
          <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">
            Comments <span className="font-normal">{issue.comments}</span>
          </h2>
          <ul className="space-y-2">
            {detail.thread.map((c, i) => (
              <li key={i} className="overflow-hidden rounded-xl border border-line bg-surface">
                <div className="border-b border-line px-4 py-2 text-xs text-muted">
                  <span className="font-medium text-text">{c.author || "ghost"}</span> · {since(c.at, now)}
                </div>
                <div className="md overflow-x-auto px-4 py-3 text-sm">
                  <GitHubText body={c.body} image={image} />
                </div>
              </li>
            ))}
          </ul>
          {issue.comments > detail.thread.length && (
            <p className="mt-2 text-center text-xs text-muted">
              The newest {detail.thread.length} of {issue.comments}.{" "}
              <a href={issue.url} target="_blank" rel="noreferrer" className="text-accent">
                All on GitHub
              </a>
            </p>
          )}
        </section>
      )}
    </div>
  );
}

/** Opened from the map (`?from=map`): back goes there, and sessions open
 * there. Carried along as a query so a reload keeps it. */
function useFromMap() {
  const [params] = useSearchParams();
  const fromMap = params.get("from") === "map";
  return { fromMap, suffix: (sep: "?" | "&") => (fromMap ? `${sep}from=map` : "") };
}

/** The open issues on a project's GitHub repo. */
export function IssuesPage() {
  const { tree } = useLive();
  const [params, setParams] = useSearchParams();
  const projects = useMemo(() => (tree ? projectsByActivity(tree) : []), [tree]);
  const asked = params.get("project") ?? remembered();
  const projectId = projects.find((p) => p.id === asked)?.id ?? projects[0]?.id ?? "";
  const { fromMap, suffix } = useFromMap();
  const state = useIssues(projectId);

  useEffect(() => {
    if (projectId) remember(projectId);
  }, [projectId]);

  return (
    <>
      <Header
        back={fromMap ? "/map" : true}
        title={<span className="text-lg font-semibold">Issues</span>}
        right={<RefreshButton busy={state.busy} onClick={state.reload} />}
      />
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4 pb-10">
        {tree && projects.length === 0 && <p className="py-8 text-center text-sm text-muted">No projects yet.</p>}
        {projects.length > 0 && (
          <select
            className={field}
            value={projectId}
            onChange={(e) => setParams({ project: e.target.value, ...(fromMap ? { from: "map" } : {}) }, { replace: true })}
            aria-label="Project"
          >
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        )}
        {projectId && <IssueList key={projectId} state={state} tree={tree} href={(n) => `/issues/${projectId}/${n}${suffix("?")}`} />}
      </main>
    </>
  );
}

/** One issue, on its own page. */
export function IssuePage() {
  const { projectId = "", number = "" } = useParams();
  const { tree } = useLive();
  const navigate = useNavigate();
  const { fromMap, suffix } = useFromMap();
  const project = tree?.projects.find((p) => p.id === projectId);
  return (
    <>
      <Header
        back={`/issues?project=${projectId}${suffix("&")}`}
        title={
          <div className="min-w-0">
            <div className="truncate font-semibold">Issue #{number}</div>
            <div className="truncate text-xs text-muted">{project?.name}</div>
          </div>
        }
      />
      <main className="mx-auto max-w-2xl px-4 py-4 pb-10">
        <IssueView
          projectId={projectId}
          number={Number(number)}
          tree={tree}
          onStart={(fromIssue) => navigate(`/new?project=${projectId}`, { state: { fromIssue } })}
          openSession={(id) => navigate(fromMap ? `/map?agent=${id}` : `/s/${id}`)}
        />
      </main>
    </>
  );
}
