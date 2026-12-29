import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { api, errorText, machineById, projectsByActivity } from "../api";
import { AgentFields, useAgentChoice } from "../components/agent";
import { field, Label, Segmented } from "../components/form";
import { Header } from "../components/ui";
import { issueBranch, issueTask, type FromIssue } from "../issues/Issues";
import type { FromNote } from "../notes/Notes";
import { tint } from "../map/colors";
import { useLive } from "../tree";

type Where = "main" | "existing" | "new";

export function NewSession() {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const { fromNote, fromIssue } = (useLocation().state as { fromNote?: FromNote; fromIssue?: FromIssue } | null) ?? {};
  return (
    <>
      <Header back title={<span className="text-lg font-semibold">New session</span>} />
      <div className="mx-auto max-w-2xl px-4 py-4 pb-10">
        <NewSessionForm
          initialProject={params.get("project") ?? undefined}
          initialWorktree={params.get("worktree") ?? undefined}
          fromNote={fromNote}
          fromIssue={fromIssue}
          onStarted={(id) => navigate(`/s/${id}`, { replace: true })}
        />
      </div>
    </>
  );
}

/** Where and how to start a session, and its task. Used by the page above
 * and by the map's side panel. */
export function NewSessionForm({
  initialProject,
  initialWorktree,
  onStarted,
  onAddProject,
  autoFocus,
  fromNote,
  fromIssue,
  task: taskId,
}: {
  initialProject?: string;
  initialWorktree?: string;
  /** Started from a project's note: its text is the task, and the
   * session is kept on the note. */
  fromNote?: FromNote;
  /** Started for a GitHub issue: the issue is the task, on a branch of its
   * own, and nebula tells the agent which issue it's fixing. */
  fromIssue?: FromIssue;
  /** A task orchestrator's id: the session is one of its workers, in its
   * projects, and its worktree gets the task's color. */
  task?: string;
  onStarted: (agentId: string) => void;
  /** Adding a project in place, rather than on its own page. */
  onAddProject?: () => void;
  autoFocus?: boolean;
}) {
  const addProject = (text: string) =>
    onAddProject ? (
      <button type="button" onClick={onAddProject} className="text-accent underline">
        {text}
      </button>
    ) : (
      <Link to="/projects/add" className="text-accent underline">
        {text}
      </Link>
    );
  const { tree } = useLive();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const task = tree?.groups.find((g) => g.id === taskId && g.kind === "task");
  // A task kept to some projects starts sessions in those alone, and any
  // task on its own machine: its orchestrator runs there.
  const keepTo = task?.projects.join(" ") ?? "";
  const keeps = Boolean(task && (task.projects.length > 0 || task.remote?.length));
  const taskMachine = task ? (task.machine ?? "") : null;
  const projects = useMemo(
    () =>
      tree
        ? projectsByActivity(tree).filter(
            (p) => (!keeps || keepTo.split(" ").includes(p.id)) && (taskMachine === null || (p.machine ?? "") === taskMachine),
          )
        : [],
    [tree, keeps, keepTo, taskMachine],
  );
  const startIn = tree?.worktrees.find((w) => w.id === initialWorktree);
  const [projectId, setProjectId] = useState(initialProject ?? startIn?.project_id ?? "");
  // The machine it starts on: its agents, models and presets.
  const machine = tree?.projects.find((p) => p.id === projectId)?.machine;
  const choice = useAgentChoice(machine);
  const { options, harness, preset: chosenPreset } = choice;
  // A task's sessions work on branches of their own, in its color.
  const [where, setWhere] = useState<Where>(startIn ? (startIn.is_main ? "main" : "existing") : fromIssue || taskId ? "new" : "main");
  const [worktreeId, setWorktreeId] = useState(startIn && !startIn.is_main ? startIn.id : "");
  const [branch, setBranch] = useState(() =>
    fromIssue ? issueBranch(fromIssue.number, fromIssue.title, tree?.worktrees.filter((w) => w.project_id === fromIssue.project).map((w) => w.branch) ?? []) : "",
  );
  const [base, setBase] = useState("");
  const [prompt, setPrompt] = useState(fromNote?.prompt ?? (fromIssue ? issueTask(fromIssue) : ""));
  const forIssue = fromIssue && fromIssue.project === projectId ? fromIssue : undefined;
  const [name, setName] = useState("");

  // Opened before the live tree arrived: place it once it does.
  const placed = useRef(Boolean(startIn) || !initialWorktree);
  useEffect(() => {
    if (placed.current || !tree) return;
    placed.current = true;
    const w = tree.worktrees.find((x) => x.id === initialWorktree);
    if (!w) return;
    setProjectId(w.project_id);
    setWhere(w.is_main ? "main" : "existing");
    setWorktreeId(w.is_main ? "" : w.id);
  }, [tree, initialWorktree]);

  // Default to the most recently active project.
  useEffect(() => {
    if (!projectId && projects.length) setProjectId(projects[0].id);
  }, [projects, projectId]);

  const worktrees = tree?.worktrees.filter((w) => w.project_id === projectId) ?? [];
  const main = worktrees.find((w) => w.is_main);
  const others = worktrees.filter((w) => !w.is_main).sort((a, b) => a.branch.localeCompare(b.branch));

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!ready || busy !== null) return;
    setError(null);
    const place =
      where === "new"
        ? { kind: "new_worktree", branch, base: base || null }
        : { kind: "worktree", id: where === "main" ? main?.id : worktreeId };
    setBusy(where === "new" ? "Creating the worktree…" : "Starting…");
    try {
      const started = await api<{ agent_id: string }>("/api/sessions", {
        body: {
          project_id: projectId,
          place,
          ...choice.request,
          prompt,
          name,
          // Only a note of the project it starts in.
          note: fromNote && fromNote.project === projectId ? fromNote.note : undefined,
          issue: forIssue?.number,
          task: task?.id,
        },
      });
      onStarted(started.agent_id);
    } catch (err) {
      setError(errorText(err));
      setBusy(null);
    }
  };

  const ready =
    projectId &&
    harness &&
    (where === "main" ? main : where === "existing" ? worktreeId : branch.trim()) &&
    (prompt.trim() || !chosenPreset || chosenPreset.skip_task);

  return (
    <>
      <form onSubmit={submit} className="space-y-5">
        {tree && projects.length === 0 && task && (
          <p className="text-sm text-muted">This task's projects are on another machine: its orchestrator starts its workers there.</p>
        )}
        {tree && projects.length === 0 && !task && (
          <p className="text-sm text-muted">
            No projects yet. {addProject("Add one")}.
          </p>
        )}
        {task && (
          <p className="rounded-lg px-3 py-2.5 text-sm" style={task.color ? { background: tint(task.color, 14) } : undefined}>
            For the task <span className="font-medium">{task.name}</span>: its orchestrator hears when this session finishes
            {where === "main" ? "." : ", and its worktree gets the task's color."}
          </p>
        )}
        <Label title="Project" hint={task ? undefined : addProject("Add a project…")}>
          <select
            className={field}
            value={projectId}
            onChange={(e) => {
              setProjectId(e.target.value);
              setWorktreeId("");
              if (where === "existing") setWhere("main");
            }}
          >
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.machine ? `${p.name} — on ${machineById(tree, p.machine)?.name ?? "another machine"}` : p.name}
              </option>
            ))}
          </select>
        </Label>

        <div className="space-y-2">
          <span className="text-xs font-semibold tracking-wide text-muted uppercase">Where</span>
          <Segmented<Where>
            value={where}
            onChange={setWhere}
            options={[
              ["main", main ? main.branch : "Main"],
              ["existing", `Worktree${others.length ? ` (${others.length})` : ""}`],
              ["new", "New worktree"],
            ]}
          />
          {where === "existing" &&
            (others.length ? (
              <select className={field} value={worktreeId} onChange={(e) => setWorktreeId(e.target.value)}>
                <option value="" disabled>
                  Pick a worktree
                </option>
                {others.map((w) => (
                  <option key={w.id} value={w.id}>
                    {w.branch}
                  </option>
                ))}
              </select>
            ) : (
              <p className="text-sm text-muted">This project has no other worktrees yet.</p>
            ))}
          {where === "new" && (
            <div className="space-y-2">
              <input
                className={`${field} font-mono`}
                value={branch}
                onChange={(e) => setBranch(e.target.value)}
                placeholder="new-branch-name"
                autoCapitalize="off"
                autoCorrect="off"
              />
              <input
                className={`${field} font-mono`}
                value={base}
                onChange={(e) => setBase(e.target.value)}
                placeholder={`Start from: ${options?.base_branch ?? "origin's default branch"}`}
                autoCapitalize="off"
                autoCorrect="off"
              />
            </div>
          )}
        </div>

        <AgentFields choice={choice} />

        <Label
          title="Task"
          hint={
            forIssue
              ? `For issue #${forIssue.number}: nebula tells the agent which issue it's fixing.`
              : fromNote && fromNote.project === projectId
              ? "From a note: the session will be listed on it."
              : chosenPreset?.skip_task
                ? "Optional with this preset."
                : "Leave empty to start an idle session."
          }
        >
          <textarea
            className="min-h-36 w-full rounded-lg border border-line bg-surface px-3 py-2.5 text-[15px] outline-none focus:border-accent"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                submit();
              }
            }}
            autoFocus={autoFocus}
            placeholder="What should it work on? (Ctrl+Enter to start)"
          />
        </Label>

        <Label title="Name" hint="Optional — left empty, the agent names the session itself.">
          <input className={field} value={name} onChange={(e) => setName(e.target.value)} placeholder="agent-1" />
        </Label>

        {(error ?? choice.error) && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error ?? choice.error}</p>}
        <button
          type="submit"
          disabled={!ready || busy !== null}
          className="flex h-12 w-full items-center justify-center gap-2 rounded-xl bg-accent font-medium text-white disabled:opacity-40 dark:text-bg"
        >
          {busy && <span className="size-4 animate-spin rounded-full border-2 border-current border-t-transparent" />}
          {busy ?? "Start session"}
        </button>
      </form>
    </>
  );
}
