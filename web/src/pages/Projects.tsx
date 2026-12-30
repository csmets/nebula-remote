import { useEffect, useState, type FormEvent } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { ago, api, apiPath, errorText, inBackground, machineById, onMachine, projectsByActivity, setProjectMuted, type Agent, type Tree, type Worktree, type WorktreeCheck } from "../api";
import { field, Segmented } from "../components/form";
import { BackgroundNote, BellIcon, Button, Card, Header, IssueIcon, NotesIcon, PullRequestIcon, StatusDot, useNow } from "../components/ui";
import { machineOutline } from "../map/colors";
import { MachineChip } from "../map/District";
import { openCount, useNotes } from "../notes/Notes";
import { RulesLink } from "../rules/Rules";
import { useLive } from "../tree";

function agentsIn(tree: Tree, worktree: string) {
  return tree.agents.filter((a) => a.worktree_id === worktree).sort((a, b) => b.status_changed_at - a.status_changed_at);
}

export function Projects() {
  const { tree } = useLive();
  const projects = tree ? projectsByActivity(tree) : [];
  return (
    <>
      <Header
        back
        title={<span className="text-lg font-semibold">Projects</span>}
        right={
          <Link to="/projects/add" className="-mr-1 rounded-lg px-3 py-2 text-sm font-medium text-accent active:bg-surface-2">
            Add
          </Link>
        }
      />
      <main className="mx-auto max-w-2xl space-y-2 px-4 py-4">
        {projects.map((p) => {
          const worktrees = tree!.worktrees.filter((w) => w.project_id === p.id);
          const agents = tree!.agents.filter((a) => worktrees.some((w) => w.id === a.worktree_id));
          const waiting = agents.filter((a) => a.status === "needs_feedback").length;
          const working = agents.filter((a) => a.status === "running").length;
          const background = agents.filter(inBackground).length;
          const machine = machineById(tree, p.machine);
          return (
            <Link key={p.id} to={`/p/${p.id}`} className="block rounded-xl border border-line bg-surface p-3 active:bg-surface-2" style={machineOutline(machine)}>
              <div className="flex items-center gap-2">
                <span className="truncate font-medium">{p.name}</span>
                {machine && <MachineChip machine={machine} />}
                <span className="ml-auto flex shrink-0 gap-2 text-xs">
                  {waiting > 0 && <span className="text-red">{waiting} waiting</span>}
                  {working > 0 && <span className="text-amber">{working} working</span>}
                  {background > 0 && <span className="text-green">{background} in background</span>}
                </span>
              </div>
              <div className="mt-1 truncate text-xs text-muted">
                {worktrees.length} worktree{worktrees.length === 1 ? "" : "s"} · {agents.length} session{agents.length === 1 ? "" : "s"}
              </div>
            </Link>
          );
        })}
      </main>
    </>
  );
}

export function ProjectPage() {
  const { id = "" } = useParams();
  const { tree } = useLive();
  const project = tree?.projects.find((p) => p.id === id);
  const [adding, setAdding] = useState(false);

  if (tree && !project)
    return (
      <>
        <Header back title="Project" />
        <p className="p-8 text-center text-sm text-muted">This project was removed.</p>
      </>
    );
  if (!tree || !project) return <Header back title="Project" />;

  const worktrees = tree.worktrees
    .filter((w) => w.project_id === id)
    .sort((a, b) => Number(b.is_main) - Number(a.is_main) || a.branch.localeCompare(b.branch));

  return (
    <>
      <Header
        back
        title={
          <div className="min-w-0">
            <div className="truncate font-semibold">{project.name}</div>
            <div className="truncate font-mono text-xs text-muted">{project.path}</div>
          </div>
        }
        right={<MuteButton projectId={id} muted={project.muted} machine={project.machine} />}
      />
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4 pb-10">
        {project.muted && <p className="text-sm text-muted">Notifications are muted for this project.</p>}
        <div className="flex gap-2">
          <Link to={`/new?project=${id}`} className="flex h-10 flex-1 items-center justify-center rounded-lg bg-accent text-sm font-medium text-white dark:text-bg">
            New session
          </Link>
          <button onClick={() => setAdding(!adding)} className="h-10 flex-1 rounded-lg bg-surface-2 text-sm font-medium active:bg-line">
            New worktree
          </button>
        </div>
        {adding && <NewWorktree projectId={id} onDone={() => setAdding(false)} />}
        <NotesCard projectId={id} />
        <RulesLink projectId={id} />
        <Link to={`/issues?project=${id}`} className="flex items-center gap-3 rounded-xl border border-line bg-surface p-3 active:bg-surface-2">
          <IssueIcon className="size-5 shrink-0 text-muted" />
          <span className="flex-1 text-sm font-medium">Open issues</span>
          <svg viewBox="0 0 24 24" className="size-4 text-muted" fill="none" stroke="currentColor" strokeWidth="2">
            <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </Link>
        <Link to={`/prs?project=${id}`} className="flex items-center gap-3 rounded-xl border border-line bg-surface p-3 active:bg-surface-2">
          <PullRequestIcon className="size-5 shrink-0 text-muted" />
          <span className="flex-1 text-sm font-medium">Open pull requests</span>
          <svg viewBox="0 0 24 24" className="size-4 text-muted" fill="none" stroke="currentColor" strokeWidth="2">
            <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </Link>
        {worktrees.map((w) => (
          <WorktreeCard key={w.id} worktree={w} agents={agentsIn(tree, w.id)} />
        ))}
      </main>
    </>
  );
}

function NotesCard({ projectId }: { projectId: string }) {
  const notes = useNotes(projectId);
  const open = openCount(notes);
  return (
    <Link to={`/p/${projectId}/notes`} className="flex items-center gap-3 rounded-xl border border-line bg-surface p-3 active:bg-surface-2">
      <NotesIcon className="size-5 shrink-0 text-muted" />
      <span className="flex-1 text-sm font-medium">Notes</span>
      {open > 0 && <span className="text-xs text-muted">{open} to do</span>}
      <svg viewBox="0 0 24 24" className="size-4 text-muted" fill="none" stroke="currentColor" strokeWidth="2">
        <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </Link>
  );
}

function MuteButton({ projectId, muted, machine }: { projectId: string; muted: boolean; machine?: string }) {
  const [busy, setBusy] = useState(false);
  const toggle = async () => {
    setBusy(true);
    await setProjectMuted(projectId, !muted, machine).catch(() => {});
    setBusy(false);
  };
  return (
    <button
      onClick={toggle}
      disabled={busy}
      aria-label={muted ? "Unmute notifications" : "Mute notifications"}
      className={`-mr-2 grid size-10 place-items-center rounded-full active:bg-surface-2 ${muted ? "text-muted" : ""}`}
    >
      <BellIcon off={muted} className="size-5" />
    </button>
  );
}

export function NewWorktree({ projectId, onDone }: { projectId: string; onDone: (worktreeId?: string) => void }) {
  const [branch, setBranch] = useState("");
  const [base, setBase] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const made = await api<{ worktree_id: string }>("/api/worktrees", { body: { project_id: projectId, branch, base: base || null } });
      onDone(made?.worktree_id);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Card>
      <form onSubmit={submit} className="space-y-2">
        <input className={`${field} font-mono`} value={branch} onChange={(e) => setBranch(e.target.value)} placeholder="new-branch-name" autoCapitalize="off" autoCorrect="off" autoFocus />
        <input className={`${field} font-mono`} value={base} onChange={(e) => setBase(e.target.value)} placeholder="Start from (default: the base branch)" autoCapitalize="off" autoCorrect="off" />
        {error && <p className="text-sm text-red">{error}</p>}
        <Button type="submit" disabled={busy || !branch.trim()}>
          {busy ? "Creating… (fetching origin)" : "Create worktree"}
        </Button>
      </form>
    </Card>
  );
}

function WorktreeCard({ worktree, agents }: { worktree: Worktree; agents: Agent[] }) {
  const now = useNow();
  const [check, setCheck] = useState<WorktreeCheck | "checking" | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const startDelete = async () => {
    setError(null);
    setCheck("checking");
    try {
      setCheck(await api<WorktreeCheck>(apiPath`/api/worktrees/${worktree.id}/check`));
    } catch (e) {
      setError(errorText(e));
      setCheck(null);
    }
  };

  const remove = async (force: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await api(apiPath`/api/worktrees/${worktree.id}/delete`, { body: { force } });
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  return (
    <Card className="space-y-3 p-3">
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 truncate font-mono text-sm">{worktree.branch}</span>
        {worktree.is_main ? (
          <span className="rounded bg-surface-2 px-1.5 py-0.5 text-xs text-muted">main checkout</span>
        ) : (
          check === null && (
            <button onClick={startDelete} className="text-sm text-muted active:text-red" aria-label="Delete worktree">
              Delete
            </button>
          )
        )}
      </div>
      {agents.length > 0 && (
        <div className="space-y-1">
          {agents.map((a) => (
            <Link key={a.id} to={`/s/${a.id}`} className="flex items-center gap-2 rounded-lg px-1 py-1.5 active:bg-surface-2">
              <StatusDot agent={a} />
              <span className="truncate text-sm">{a.name}</span>
              <span className="ml-auto" />
              <BackgroundNote agent={a} />
              <span className="shrink-0 text-xs text-muted">{ago(a.status_changed_at, now)}</span>
            </Link>
          ))}
        </div>
      )}
      {check !== null && (
        <DeleteConfirm
          check={check}
          sessions={agents.length}
          busy={busy}
          onDelete={remove}
          onCancel={() => setCheck(null)}
        />
      )}
      {error && <p className="text-sm text-red">{error}</p>}
      <Link to={`/new?project=${worktree.project_id}&worktree=${worktree.id}`} className="block text-sm font-medium text-accent">
        New session here
      </Link>
    </Card>
  );
}

/** What deleting would lose, before it's lost. */
export function DeleteConfirm({
  check,
  sessions,
  busy,
  onDelete,
  onCancel,
}: {
  check: WorktreeCheck | "checking";
  sessions: number;
  busy: boolean;
  onDelete: (force: boolean) => void;
  onCancel: () => void;
}) {
  if (check === "checking") return <p className="text-sm text-muted">Checking for unsaved work…</p>;
  const findings = [
    check.changes > 0 && `${check.changes} uncommitted change${check.changes === 1 ? "" : "s"} will be lost`,
    check.ahead > 0 && `${check.ahead} commit${check.ahead === 1 ? "" : "s"} not on ${check.base ?? "the base branch"}`,
    check.processes.length > 0 && `Running here: ${check.processes.map((p) => p.name).join(", ")}`,
    check.git_error && `Git: ${check.git_error}`,
    check.process_error && check.process_error,
    sessions > 0 && `${sessions} session${sessions === 1 ? "" : "s"} will be stopped and removed`,
  ].filter(Boolean) as string[];
  const risky = check.changes > 0 || check.ahead > 0 || check.processes.length > 0 || Boolean(check.git_error);
  return (
    <div className="space-y-2 rounded-lg border border-red/40 bg-red/10 p-3 text-sm">
      <div className="font-medium">Delete this worktree?</div>
      {findings.length ? (
        <ul className="list-disc space-y-0.5 pl-5">
          {findings.map((f) => (
            <li key={f}>{f}</li>
          ))}
        </ul>
      ) : (
        <p className="text-muted">Nothing unsaved: it's clean and fully merged.</p>
      )}
      <div className="flex gap-2 pt-1">
        <button
          disabled={busy}
          onClick={() => onDelete(risky)}
          className="h-9 rounded-lg bg-red px-3 font-medium text-white disabled:opacity-50 dark:text-bg"
        >
          {busy ? "Deleting…" : risky ? "Delete anyway" : "Delete"}
        </button>
        <button onClick={onCancel} className="h-9 rounded-lg bg-surface-2 px-3 active:bg-line">
          Cancel
        </button>
      </div>
    </div>
  );
}

export function AddProject() {
  const navigate = useNavigate();
  return (
    <>
      <Header back title={<span className="text-lg font-semibold">Add a project</span>} />
      <main className="mx-auto max-w-2xl px-4 py-4 pb-10">
        <AddProjectForm onAdded={(id) => navigate(`/p/${id}`, { replace: true })} />
      </main>
    </>
  );
}

/** A new empty project, or a repo already on disk. */
export function AddProjectForm({ onAdded }: { onAdded: (projectId: string) => void }) {
  const { tree } = useLive();
  const machines = tree?.machines ?? [];
  // Which machine it goes on: "" is this one.
  const [machine, setMachine] = useState("");
  const [candidates, setCandidates] = useState<{ dir: string; repos: { name: string; path: string }[] } | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    setCandidates(null);
    setError(null);
    api<{ dir: string; repos: { name: string; path: string }[] }>(`/api/projects/candidates${onMachine(machine)}`).then(
      (c) => current && setCandidates(c),
      (e) => current && setError(errorText(e)),
    );
    return () => {
      current = false;
    };
  }, [machine]);

  const add = async (key: string, body: { path?: string; name?: string }) => {
    setBusy(key);
    setError(null);
    try {
      const { project_id } = await api<{ project_id: string }>(`/api/projects${onMachine(machine)}`, { body });
      onAdded(project_id);
    } catch (e) {
      setError(errorText(e));
      setBusy(null);
    }
  };

  return (
    <>
      <div className="space-y-4">
        {machines.length > 0 && (
          <Segmented<string>
            value={machine}
            onChange={setMachine}
            options={[["", "This machine"], ...machines.map((m): [string, string] => [m.id, m.name])]}
          />
        )}
        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
        <Card>
          <h2 className="font-medium">New empty project</h2>
          <p className="mt-1 text-sm text-muted">
            A new folder in <span className="font-mono">{candidates?.dir ?? "~/projects"}</span>, with git set up.
          </p>
          <form
            className="mt-3 flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              add("new", { name });
            }}
          >
            <input
              className={`${field} font-mono`}
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="folder-name"
              autoCapitalize="off"
              autoCorrect="off"
            />
            <Button type="submit" disabled={!name.trim() || busy !== null}>
              {busy === "new" ? "Creating…" : "Create"}
            </Button>
          </form>
        </Card>
        <Card>
          <h2 className="font-medium">Existing repo</h2>
          <p className="mt-1 text-sm text-muted">Git checkouts in that folder that nebula doesn't know yet.</p>
          <div className="mt-3 divide-y divide-line">
            {candidates?.repos.map((r) => (
              <div key={r.path} className="flex items-center gap-3 py-2.5">
                <span className="min-w-0 flex-1 truncate">{r.name}</span>
                <button
                  disabled={busy !== null}
                  onClick={() => add(r.path, { path: r.path })}
                  className="h-9 rounded-lg bg-surface-2 px-3 text-sm font-medium active:bg-line disabled:opacity-50"
                >
                  {busy === r.path ? "Adding…" : "Add"}
                </button>
              </div>
            ))}
            {candidates && candidates.repos.length === 0 && <p className="py-2 text-sm text-muted">Every repo there is already a project.</p>}
          </div>
        </Card>
      </div>
    </>
  );
}
