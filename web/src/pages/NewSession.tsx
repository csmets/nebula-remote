import { useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { api, errorText, projectsByActivity, type Harness, type LaunchOptions } from "../api";
import { field, Label, Segmented } from "../components/form";
import { Header } from "../components/ui";
import { useLive } from "../tree";

type Where = "main" | "existing" | "new";
const OTHER = "\u0000other";

export function NewSession() {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  return (
    <>
      <Header back title={<span className="text-lg font-semibold">New session</span>} />
      <div className="mx-auto max-w-2xl px-4 py-4 pb-10">
        <NewSessionForm
          initialProject={params.get("project") ?? undefined}
          initialWorktree={params.get("worktree") ?? undefined}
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
}: {
  initialProject?: string;
  initialWorktree?: string;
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
  const [options, setOptions] = useState<LaunchOptions | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const projects = useMemo(() => (tree ? projectsByActivity(tree) : []), [tree]);
  const startIn = tree?.worktrees.find((w) => w.id === initialWorktree);
  const [projectId, setProjectId] = useState(initialProject ?? startIn?.project_id ?? "");
  const [where, setWhere] = useState<Where>(startIn ? (startIn.is_main ? "main" : "existing") : "main");
  const [worktreeId, setWorktreeId] = useState(startIn && !startIn.is_main ? startIn.id : "");
  const [branch, setBranch] = useState("");
  const [base, setBase] = useState("");
  const [preset, setPreset] = useState("");
  const [harnessId, setHarnessId] = useState("");
  const [model, setModel] = useState("");
  const [customModel, setCustomModel] = useState("");
  const [effort, setEffort] = useState("");
  const [prompt, setPrompt] = useState("");
  const [name, setName] = useState("");

  useEffect(() => {
    api<LaunchOptions>("/api/launch").then(
      (o) => {
        setOptions(o);
        pickHarness(o.harnesses.find((h) => h.id === o.default_harness) ?? o.harnesses[0]);
      },
      (e) => setError(errorText(e)),
    );
    // Runs once; pickHarness only sets state.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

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
  const harness = options?.harnesses.find((h) => h.id === harnessId);
  const chosenPreset = options?.presets.find((p) => p.name === preset);

  function pickHarness(h: Harness | undefined, m?: string | null, e?: string | null) {
    if (!h) return;
    setHarnessId(h.id);
    const wanted = m ?? h.default_model ?? "";
    setModel(wanted && !h.models.includes(wanted) ? OTHER : wanted);
    setCustomModel(wanted && !h.models.includes(wanted) ? wanted : "");
    setEffort(e ?? h.default_effort ?? "");
  }

  function applyPreset(name: string) {
    setPreset(name);
    const p = options?.presets.find((x) => x.name === name);
    if (p) pickHarness(options?.harnesses.find((h) => h.id === p.harness), p.model, p.effort);
  }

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
          harness: harnessId,
          model: (model === OTHER ? customModel : model) || null,
          effort: effort || null,
          prompt,
          name,
          preset: preset || null,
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
        {tree && projects.length === 0 && (
          <p className="text-sm text-muted">
            No projects yet. {addProject("Add one")}.
          </p>
        )}
        <Label title="Project" hint={addProject("Add a project…")}>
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
                {p.name}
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

        {options && options.presets.length > 0 && (
          <Label title="Preset">
            <select className={field} value={preset} onChange={(e) => applyPreset(e.target.value)}>
              <option value="">None</option>
              {options.presets.map((p) => (
                <option key={p.name} value={p.name}>
                  {p.name}
                </option>
              ))}
            </select>
          </Label>
        )}

        <div className="grid grid-cols-2 gap-3">
          <Label title="Agent">
            <select className={field} value={harnessId} onChange={(e) => pickHarness(options?.harnesses.find((h) => h.id === e.target.value))}>
              {options?.harnesses.map((h) => (
                <option key={h.id} value={h.id}>
                  {h.label}
                </option>
              ))}
            </select>
          </Label>
          <Label title="Model">
            <select className={field} value={model} onChange={(e) => setModel(e.target.value)}>
              <option value="">Default</option>
              {harness?.models.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
              <option value={OTHER}>Other…</option>
            </select>
          </Label>
          {model === OTHER && (
            <input
              className={`${field} col-span-2 font-mono`}
              value={customModel}
              onChange={(e) => setCustomModel(e.target.value)}
              placeholder="model id"
              autoCapitalize="off"
              autoCorrect="off"
            />
          )}
          {harness && harness.efforts.length > 0 && (
            <Label title="Effort">
              <select className={field} value={effort} onChange={(e) => setEffort(e.target.value)}>
                <option value="">Default</option>
                {harness.efforts.map((x) => (
                  <option key={x} value={x}>
                    {x}
                  </option>
                ))}
              </select>
            </Label>
          )}
        </div>

        <Label title="Task" hint={chosenPreset?.skip_task ? "Optional with this preset." : "Leave empty to start an idle session."}>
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

        {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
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
