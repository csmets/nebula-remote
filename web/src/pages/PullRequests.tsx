import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import Markdown from "react-markdown";
import rehypeRaw from "rehype-raw";
import rehypeSanitize from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { ago, api, apiPath, errorText, machineOfProject, projectsByActivity, type Agent, type Changes, type FileDiff, type OpenPr, type PrDetail, type PrList, type Tree } from "../api";
import { AgentFields, useAgentChoice } from "../components/agent";
import { field, Label, Segmented } from "../components/form";
import { Header, StatusDot, useNow } from "../components/ui";
import { codeUrl } from "../code/url";
import { ChangeList } from "./Changes";
import { useLive } from "../tree";

// Asking GitHub takes a second or two, so the last answers are kept for the
// page to show at once while it asks again.
const lists = new Map<string, PrList>();
const details = new Map<string, PrDetail>();
const LAST_PROJECT = "prs.project";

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

/** The sessions in the project's worktree on a pull request's branch. */
function sessionsOn(tree: Tree | null, projectId: string, head: string) {
  const worktree = tree?.worktrees.find((w) => w.project_id === projectId && w.branch === head);
  const agents = worktree ? tree!.agents.filter((a) => a.worktree_id === worktree.id) : [];
  return { worktree, agents: agents.sort((a, b) => b.status_changed_at - a.status_changed_at) };
}

/** "3d ago", or "just now". */
export function since(iso: string, now: number) {
  const a = ago(Date.parse(iso), now);
  return a === "now" ? "just now" : `${a} ago`;
}

type Filter = "asked" | "all" | "mine";

/** Opened from the map (`?from=map`): back goes there, and a new session
 * opens there. Carried along as a query so a reload keeps it. */
function useFromMap() {
  const [params] = useSearchParams();
  const fromMap = params.get("from") === "map";
  return { fromMap, suffix: (sep: "?" | "&") => (fromMap ? `${sep}from=map` : "") };
}

/** The open pull requests on a project's GitHub repo. */
export function PullRequests() {
  const { tree } = useLive();
  const [params, setParams] = useSearchParams();
  const projects = useMemo(() => (tree ? projectsByActivity(tree) : []), [tree]);
  const asked = params.get("project") ?? remembered();
  const projectId = projects.find((p) => p.id === asked)?.id ?? projects[0]?.id ?? "";

  const { fromMap, suffix } = useFromMap();
  const [list, setList] = useState<PrList | null>(() => lists.get(projectId) ?? null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState<Filter | null>(null);

  const load = useCallback(async () => {
    if (!projectId) return;
    setBusy(true);
    try {
      const fresh = await api<PrList>(apiPath`/api/projects/${projectId}/prs`);
      lists.set(projectId, fresh);
      setList(fresh);
      setError(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }, [projectId]);

  useEffect(() => {
    if (!projectId) return;
    remember(projectId);
    setList(lists.get(projectId) ?? null);
    setError(null);
    load();
  }, [projectId, load]);

  const asksYou = list?.prs.filter((p) => p.requested && !p.mine) ?? [];
  const yours = list?.prs.filter((p) => p.mine) ?? [];
  // Start on what's waiting for you, when anything is.
  const shown = filter ?? (asksYou.length ? "asked" : "all");
  const prs = shown === "asked" ? asksYou : shown === "mine" ? yours : (list?.prs ?? []);

  return (
    <>
      <Header
        back={fromMap ? "/map" : true}
        title={<span className="text-lg font-semibold">Pull requests</span>}
        right={<RefreshButton busy={busy} onClick={load} />}
      />
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4 pb-10">
        {tree && projects.length === 0 && <p className="py-8 text-center text-sm text-muted">No projects yet.</p>}
        {projects.length > 0 && (
          <select
            className={field}
            value={projectId}
            onChange={(e) => {
              setFilter(null);
              setParams({ project: e.target.value, ...(fromMap ? { from: "map" } : {}) }, { replace: true });
            }}
            aria-label="Project"
          >
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        )}
        {list && (
          <Segmented<Filter>
            value={shown}
            onChange={setFilter}
            options={[
              ["asked", `For you (${asksYou.length})`],
              ["all", `All (${list.prs.length})`],
              ["mine", `Yours (${yours.length})`],
            ]}
          />
        )}
        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {!list && !error && projectId && <p className="py-8 text-center text-sm text-muted">Asking GitHub…</p>}
        {list && prs.length === 0 && (
          <p className="rounded-xl border border-line bg-surface p-6 text-center text-sm text-muted">
            {shown === "asked" ? "No reviews are waiting on you." : shown === "mine" ? "You have no open pull requests here." : "No open pull requests."}
          </p>
        )}
        {list && (
          <div className="space-y-2">
            {prs.map((pr) => (
              <PrRow key={pr.number} pr={pr} projectId={projectId} tree={tree} href={`/prs/${projectId}/${pr.number}${suffix("?")}`} />
            ))}
          </div>
        )}
        {list && shown === "all" && list.total > list.prs.length && (
          <p className="text-center text-xs text-muted">
            The {list.prs.length} most recently active of {list.total}.
          </p>
        )}
      </main>
    </>
  );
}

export function RefreshButton({ busy, onClick }: { busy: boolean; onClick: () => void }) {
  return (
    <button onClick={onClick} disabled={busy} aria-label="Refresh" className="-mr-2 grid size-10 place-items-center rounded-full active:bg-surface-2 disabled:opacity-60">
      <svg viewBox="0 0 24 24" className={`size-5 ${busy ? "animate-spin" : ""}`} fill="none" stroke="currentColor" strokeWidth="2">
        <path d="M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </button>
  );
}

function PrRow({ pr, projectId, tree, href }: { pr: OpenPr; projectId: string; tree: Tree | null; href: string }) {
  const now = useNow();
  const { agents } = sessionsOn(tree, projectId, pr.head);
  return (
    <Link
      to={href}
      className={`block rounded-xl border border-l-4 border-line bg-surface p-3 active:bg-surface-2 ${pr.requested === "you" && !pr.mine ? "border-l-accent" : ""}`}
    >
      <div className="flex items-baseline gap-2">
        <span className="shrink-0 font-mono text-xs text-muted">#{pr.number}</span>
        <span className="min-w-0 flex-1 font-medium">{pr.title}</span>
        <span className="shrink-0 text-xs text-muted">{ago(Date.parse(pr.updated_at), now)}</span>
      </div>
      <div className="mt-1 flex flex-wrap items-center gap-x-2 text-xs text-muted">
        <span>{pr.author || "ghost"}</span>
        <Size pr={pr} />
      </div>
      <Badges pr={pr} agents={agents} />
    </Link>
  );
}

function Size({ pr }: { pr: OpenPr }) {
  return (
    <span className="font-mono">
      <span className="text-green">+{pr.additions}</span> <span className="text-red">−{pr.deletions}</span>
      <span className="text-muted"> · {pr.changed_files} file{pr.changed_files === 1 ? "" : "s"}</span>
    </span>
  );
}

export function Badge({ look, children }: { look: string; children: ReactNode }) {
  return <span className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-semibold ${look}`}>{children}</span>;
}

const CHECKS: Record<NonNullable<OpenPr["checks"]>, [string, string]> = {
  passing: ["✓ Checks", "bg-green/15 text-green"],
  failing: ["✗ Checks", "bg-red/15 text-red"],
  pending: ["● Checks", "bg-amber/15 text-amber"],
};

const DECISION: Record<NonNullable<OpenPr["review"]>, [string, string] | null> = {
  APPROVED: ["Approved", "bg-green/15 text-green"],
  CHANGES_REQUESTED: ["Changes requested", "bg-red/15 text-red"],
  REVIEW_REQUIRED: null,
};

const YOUR_REVIEW: Record<NonNullable<OpenPr["reviewed"]>, string> = {
  APPROVED: "You approved",
  CHANGES_REQUESTED: "You asked for changes",
  COMMENTED: "You commented",
  DISMISSED: "Your review was dismissed",
  PENDING: "Your review is unsent",
};

/** Where the pull request stands, and the sessions already on it. */
function Badges({ pr, agents }: { pr: OpenPr; agents: Agent[] }) {
  const decision = pr.review && DECISION[pr.review];
  const urgent = agents.find((a) => a.status === "needs_feedback") ?? agents.find((a) => a.status === "running") ?? agents[0];
  return (
    <div className="mt-2 flex flex-wrap gap-1.5">
      {pr.state === "draft" && <Badge look="bg-surface-2 text-muted">Draft</Badge>}
      {pr.state === "merged" && <Badge look="bg-accent/15 text-accent">Merged</Badge>}
      {pr.state === "closed" && <Badge look="bg-red/15 text-red">Closed</Badge>}
      {pr.requested && !pr.mine && (
        <Badge look="bg-accent/15 text-accent">{pr.requested === "you" ? "Review requested" : "Team review"}</Badge>
      )}
      {pr.reviewed && <Badge look="bg-surface-2 text-muted">{YOUR_REVIEW[pr.reviewed]}</Badge>}
      {decision && <Badge look={decision[1]}>{decision[0]}</Badge>}
      {pr.checks && <Badge look={CHECKS[pr.checks][1]}>{CHECKS[pr.checks][0]}</Badge>}
      {urgent && (
        <Badge look="bg-surface-2 text-text">
          <StatusDot agent={urgent} />
          {agents.length} session{agents.length === 1 ? "" : "s"}
        </Badge>
      )}
    </div>
  );
}

type Template = "review" | "explain" | "empty";

/** The first prompt each kind of session starts with. nebula tells the
 * agent which pull request and worktree it's on as well. */
function templateText(template: Template, pr: OpenPr) {
  const who = `#${pr.number} "${pr.title}"${pr.author ? ` by @${pr.author}` : ""}`;
  switch (template) {
    case "review":
      return [
        `Review pull request ${who}, into ${pr.base}.`,
        `Read its description and the whole diff (gh pr view ${pr.number}, gh pr diff ${pr.number}), and open the code around each change wherever the diff alone doesn't tell you enough. Look for bugs, unhandled edge cases, security problems, missing or weak tests, and anything that goes against this codebase's conventions.`,
        "File each finding in nebula-remote's code view, under the lines it's about, so I can read it beside the code and talk it through with you there. One command per finding:",
        [
          "nebula-remote review comment --file path/to/file.ts --line 42-48 --severity high --title \"One-line summary\" <<'EOF'",
          "Why it matters, and a suggested fix (Markdown).",
          "EOF",
        ].join("\n"),
        "Line numbers are for the files as they are in this worktree, which is the pull request's head: comment on the new code, or leave out --line for a file as a whole. Severity is high, medium, low, nit or question. Once you've filed them all, give me a short summary here: how many of each severity, and your overall take.",
        "When I reply in a thread, a message starting with [code review] tells you which; answer with `nebula-remote review reply <thread>` as it says. Don't change any code, push, or post anything to GitHub unless I ask.",
      ].join("\n\n");
    case "explain":
      return `Walk me through pull request ${who}, into ${pr.base}: what it changes and why, how the pieces fit together, and the order to read the files in. Point out anything that looks risky or that you'd question. Don't change any code or post to GitHub.`;
    case "empty":
      return "";
  }
}

/** One pull request: where it stands, its sessions, a review to start, and
 * its description and diff. */
export function PullRequestPage() {
  const { projectId = "", number = "" } = useParams();
  const { tree } = useLive();
  const navigate = useNavigate();
  const now = useNow();
  const { fromMap, suffix } = useFromMap();
  const key = `${projectId}/${number}`;
  const project = tree?.projects.find((p) => p.id === projectId);
  // The list's row shows at once; the full answer fills in behind it.
  const [detail, setDetail] = useState<PrDetail | null>(() => details.get(key) ?? null);
  const row = lists.get(projectId)?.prs.find((p) => String(p.number) === number);
  const pr: OpenPr | null = detail ?? row ?? null;
  const [error, setError] = useState<string | null>(null);
  const [files, setFiles] = useState<FileDiff[] | null>(null);
  const [diffError, setDiffError] = useState<string | null>(null);

  useEffect(() => {
    api<PrDetail>(apiPath`/api/projects/${projectId}/prs/${number}`).then(
      (d) => {
        details.set(key, d);
        setDetail(d);
        setError(null);
      },
      (e) => setError(errorText(e)),
    );
    api<FileDiff[]>(apiPath`/api/projects/${projectId}/prs/${number}/diff`).then(setFiles, (e) => setDiffError(errorText(e)));
  }, [projectId, number, key]);

  const changes: Changes | null =
    files && pr
      ? {
          base: pr.base,
          from: "",
          // Newest first, as a branch's commits are shown.
          commits: (detail?.commits ?? []).map((c) => ({ sha: c.sha, subject: c.subject, at: Date.parse(c.at) })).reverse(),
          files,
        }
      : null;
  const { worktree, agents } = pr ? sessionsOn(tree, projectId, pr.head) : { worktree: undefined, agents: [] };
  const threads = useOpenThreads(worktree?.id, agents.map((a) => `${a.status}${a.status_changed_at}`).join());

  return (
    <>
      <Header
        back={`/prs?project=${projectId}${suffix("&")}`}
        title={
          <div className="min-w-0">
            <div className="truncate font-semibold">#{number}</div>
            <div className="truncate text-xs text-muted">{project?.name}</div>
          </div>
        }
        right={
          pr && (
            <a href={pr.url} target="_blank" rel="noreferrer" aria-label="Open on GitHub" className="-mr-2 grid size-10 place-items-center rounded-full active:bg-surface-2">
              <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="2">
                <path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
            </a>
          )
        }
      />
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4 pb-10">
        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        {!pr && !error && <p className="py-8 text-center text-sm text-muted">Asking GitHub…</p>}
        {pr && (
          <>
            <section className="rounded-xl border border-line bg-surface p-4">
              <h1 className="text-lg leading-snug font-semibold">{pr.title}</h1>
              <div className="mt-1.5 text-xs text-muted">
                {pr.author || "ghost"} · opened {since(pr.created_at, now)} · updated {since(pr.updated_at, now)}
              </div>
              <div className="mt-1.5 truncate font-mono text-xs text-muted">
                {pr.head} → {pr.base}
              </div>
              <div className="mt-1.5 text-xs">
                <Size pr={pr} />
                {detail && (
                  <span className="text-muted">
                    {" "}
                    · {detail.commit_count} commit{detail.commit_count === 1 ? "" : "s"}
                  </span>
                )}
              </div>
              <Badges pr={pr} agents={[]} />
            </section>

            {agents.length > 0 && worktree && (
              <section>
                <div className="mb-2 flex items-baseline">
                  <h2 className="text-xs font-semibold tracking-wide text-muted uppercase">
                    Sessions on it <span className="font-normal">{agents.length}</span>
                  </h2>
                  <Link to={codeUrl(worktree.id)} className="ml-auto text-xs font-medium text-accent">
                    {threads ? `Browse the code · ${threads} open thread${threads === 1 ? "" : "s"}` : "Browse the code"}
                  </Link>
                </div>
                <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
                  {agents.map((a) => (
                    <Link key={a.id} to={fromMap ? `/map?agent=${a.id}` : `/s/${a.id}`} className="flex items-center gap-2 px-3 py-2.5 active:bg-surface-2">
                      <StatusDot agent={a} />
                      <span className="min-w-0 flex-1 truncate text-sm">{a.name}</span>
                      <span className="shrink-0 text-xs text-muted">{ago(a.status_changed_at, now)}</span>
                    </Link>
                  ))}
                </div>
              </section>
            )}

            <StartReview pr={pr} projectId={projectId} taken={agents.map((a) => a.name)} onStarted={(id) => navigate(fromMap ? `/map?agent=${id}` : `/s/${id}`)} />

            {detail?.body.trim() && <Description body={detail.body} image={(src) => `${apiPath`/api/projects/${projectId}/prs/${pr.number}/image`}?src=${encodeURIComponent(src)}`} />}

            {diffError && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">Couldn't get the diff: {diffError}</p>}
            {!files && !diffError && <p className="py-4 text-center text-sm text-muted">Loading the diff…</p>}
            {changes && <ChangeList changes={changes} scope="branch" />}
          </>
        )}
      </main>
    </>
  );
}

/** How many review threads are open on a worktree, asked again as its
 * sessions move. */
function useOpenThreads(worktreeId: string | undefined, activity: string) {
  const [open, setOpen] = useState(0);
  useEffect(() => {
    if (!worktreeId) return setOpen(0);
    let live = true;
    api<{ threads: { resolved: boolean }[] }>(apiPath`/api/worktrees/${worktreeId}/discussion`).then(
      (d) => live && setOpen((d.threads ?? []).filter((t) => !t.resolved).length),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [worktreeId, activity]);
  return open;
}

function StartReview({
  pr,
  projectId,
  taken,
  onStarted,
}: {
  pr: OpenPr;
  projectId: string;
  /** Session names already in the pull request's worktree. */
  taken: string[];
  onStarted: (agentId: string) => void;
}) {
  const { tree } = useLive();
  const choice = useAgentChoice(machineOfProject(tree, projectId));
  const again = taken.length > 0;
  // The name the server gives an unnamed session.
  let free = 1;
  while (taken.includes(`agent-${free}`)) free++;
  const [template, setTemplate] = useState<Template>("review");
  const [prompt, setPrompt] = useState(() => templateText("review", pr));
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const pick = (t: Template) => {
    setTemplate(t);
    setPrompt(templateText(t, pr));
  };

  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      const { agent_id } = await api<{ agent_id: string }>(apiPath`/api/projects/${projectId}/prs/${pr.number}/session`, {
        body: { ...choice.request, prompt, name },
      });
      onStarted(agent_id);
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const ready = Boolean(choice.harness) && (prompt.trim() || !choice.preset || choice.preset.skip_task);
  return (
    <section className="space-y-3 rounded-xl border border-line bg-surface p-4">
      <div>
        <h2 className="font-medium">{again ? "Start another session" : "Review it with an agent"}</h2>
        <p className="mt-0.5 text-xs text-muted">
          In a worktree on <span className="font-mono">{pr.head}</span>, shared by every session on this pull request.
        </p>
      </div>
      <Segmented<Template>
        value={template}
        onChange={pick}
        options={[
          ["review", "Review"],
          ["explain", "Walk through"],
          ["empty", "Blank"],
        ]}
      />
      <textarea
        className="min-h-40 w-full rounded-lg border border-line bg-bg px-3 py-2.5 text-[15px] outline-none focus:border-accent"
        value={prompt}
        onChange={(e) => setPrompt(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && ready && !busy) {
            e.preventDefault();
            start();
          }
        }}
        placeholder="Left empty, the session starts idle on the pull request."
      />
      <details className="group">
        <summary className="flex cursor-pointer list-none items-center gap-2 text-sm text-muted">
          <svg viewBox="0 0 24 24" className="size-4 transition group-open:rotate-90" fill="none" stroke="currentColor" strokeWidth="2">
            <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          <span className="truncate">{choice.summary || "Agent"}</span>
        </summary>
        <div className="mt-3 space-y-4">
          <AgentFields choice={choice} />
          <Label title="Name" hint="Optional — left empty, the agent names the session itself.">
            <input className={field} value={name} onChange={(e) => setName(e.target.value)} placeholder={`agent-${free}`} />
          </Label>
        </div>
      </details>
      {(error ?? choice.error) && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error ?? choice.error}</p>}
      <button
        onClick={start}
        disabled={!ready || busy}
        className="flex h-12 w-full items-center justify-center gap-2 rounded-xl bg-accent font-medium text-white disabled:opacity-40 dark:text-bg"
      >
        {busy && <span className="size-4 animate-spin rounded-full border-2 border-current border-t-transparent" />}
        {busy ? "Checking out the branch…" : template === "empty" && !prompt.trim() ? "Start session" : "Start review"}
      </button>
    </section>
  );
}

// GitHub's own hosts: on a private repo they serve images only to someone
// signed in to GitHub, so the server fetches them with the PC's login.
const GITHUB_IMAGE = /^https:\/\/(github\.com|raw\.githubusercontent\.com)\//;

/** Markdown as GitHub writes it: its HTML (GitHub's editor writes `<img>`
 * tags) kept, sanitized as GitHub does, and its own images fetched through
 * the PC. */
export function GitHubText({ body, image }: { body: string; image: (src: string) => string }) {
  return (
    <Markdown
      remarkPlugins={[remarkGfm]}
      rehypePlugins={[rehypeRaw, rehypeSanitize]}
      components={{
        a: ({ node: _, ...props }) => <a {...props} target="_blank" rel="noreferrer" />,
        img: ({ node: _, src, ...props }) => (
          <img {...props} src={typeof src === "string" && GITHUB_IMAGE.test(src) ? image(src) : src} loading="lazy" />
        ),
      }}
    >
      {body}
    </Markdown>
  );
}

/** A pull request's or issue's description, folded when long. */
export function Description({ body, image }: { body: string; image: (src: string) => string }) {
  const long = body.length > 600 || body.split("\n").length > 14;
  const [open, setOpen] = useState(false);
  return (
    <section>
      <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">Description</h2>
      <div className="relative overflow-hidden rounded-xl border border-line bg-surface">
        <div className={`md overflow-x-auto p-4 text-sm ${long && !open ? "max-h-72 overflow-y-hidden" : ""}`}>
          <GitHubText body={body} image={image} />
        </div>
        {long && (
          <button
            onClick={() => setOpen(!open)}
            className={`w-full py-2.5 text-sm font-medium text-accent ${open ? "border-t border-line" : "absolute inset-x-0 bottom-0 bg-gradient-to-t from-surface via-surface/95 to-transparent pt-10"}`}
          >
            {open ? "Show less" : "Show more"}
          </button>
        )}
      </div>
    </section>
  );
}
