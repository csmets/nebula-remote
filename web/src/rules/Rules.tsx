import { useCallback, useEffect, useRef, useState } from "react";
import { Link, useParams } from "react-router";
import { api, apiPath, ApiError, errorText, machineOfProject, onMachine, type Rule, type RuleCheck, type Rules, type RulesOutcome, type SharedRules } from "../api";
import { Header } from "../components/ui";
import { GrowingText } from "../notes/Notes";
import { useLive } from "../tree";

/** A project's rules, kept fresh while they're on screen. */
export function useRules(projectId: string) {
  const { tree } = useLive();
  const machine = machineOfProject(tree, projectId);
  const [data, setData] = useState<Rules | null>(null);
  const [error, setError] = useState<string | null>(null);
  // A load that started before a change would bring back the rules as they
  // were: it's dropped, and the one after the change counts.
  const changes = useRef(0);

  const load = useCallback(async () => {
    const at = changes.current;
    try {
      const fresh = await api<Rules>(apiPath`/api/projects/${projectId}/rules`);
      if (changes.current === at) setData(fresh);
      setError(null);
    } catch (e) {
      setError(errorText(e));
    }
  }, [projectId]);

  useEffect(() => {
    setData(null);
    load();
    const visible = () => document.visibilityState === "visible" && load();
    const t = setInterval(visible, 15_000);
    document.addEventListener("visibilitychange", visible);
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [load]);

  const change = useCallback(
    async <T,>(request: () => Promise<T>, local: (rules: Rule[], result: T) => Rule[]) => {
      changes.current++;
      try {
        const result = await request();
        setData((d) => d && { ...d, rules: local(d.rules, result) });
        return result;
      } finally {
        load();
      }
    },
    [load],
  );

  const add = (text: string) =>
    change(
      () => api<Rule>(apiPath`/api/projects/${projectId}/rules`, { body: { text } }),
      (rules, rule) => [...rules, rule],
    );
  const edit = (id: string, body: RuleEdit) =>
    change(
      () => api<Rule>(apiPath`/api/projects/${projectId}/rules/${id}`, { body }),
      (rules, rule) => rules.map((r) => (r.id === rule.id ? rule : r)),
    );
  const remove = (id: string) =>
    change(
      () => api(apiPath`/api/projects/${projectId}/rules/${id}/delete`, { method: "POST" }),
      (rules) => rules.filter((r) => r.id !== id),
    );
  const installHooks = async () => {
    await api(`/api/rules/hooks${onMachine(machine)}`, { method: "POST" });
    await load();
  };

  /** A rule's text as it is now, for an edit that was refused. */
  const current = async (id: string) => {
    const fresh = await api<Rules>(apiPath`/api/projects/${projectId}/rules`).catch(() => null);
    return [...(fresh?.rules ?? []), ...(fresh?.shared ?? []).flatMap((s) => s.rules)].find((r) => r.id === id);
  };

  // Shared sets are kept by the project's machine.
  const on = onMachine(machine);
  const shared = async <T,>(path: string, body?: unknown) => {
    changes.current++;
    try {
      return await api<T>(path, { method: "POST", body });
    } finally {
      changes.current++;
      await load();
    }
  };
  const sets = {
    create: (name: string) => shared<SharedRules>(apiPath`/api/projects/${projectId}/rule-sets`, { name }),
    use: (set: string, use: boolean) => shared(apiPath`/api/projects/${projectId}/rule-sets/${set}`, { on: use }),
    rename: (set: string, name: string) => shared(apiPath`/api/rule-sets/${set}` + on, { name }),
    remove: (set: string) => shared(apiPath`/api/rule-sets/${set}/delete` + on),
    addRule: (set: string, text: string) => shared<Rule>(apiPath`/api/rule-sets/${set}/rules` + on, { text }),
    editRule: (set: string, id: string, body: RuleEdit) => shared<Rule>(apiPath`/api/rule-sets/${set}/rules/${id}` + on, body),
    removeRule: (set: string, id: string) => shared(apiPath`/api/rule-sets/${set}/rules/${id}/delete` + on),
  };

  return { projectId, data, rules: data?.rules ?? null, error, add, edit, remove, current, sets, installHooks, reload: load };
}

type RuleEdit = { text?: string; base?: number; enabled?: boolean };

export type RulesState = ReturnType<typeof useRules>;

/** The shared sets the project uses, in the order it took them on. */
const usedSets = (data: Rules | null) =>
  (data?.sets ?? []).map((id) => data?.shared?.find((s) => s.id === id)).filter((s): s is SharedRules => Boolean(s));

/** How many rules agents are held to now, shared ones too. */
export const activeCount = (state: RulesState) =>
  [...(state.rules ?? []), ...usedSets(state.data).flatMap((s) => s.rules)].filter((r) => r.enabled).length;

/** A project's rules: what they do, a box to add one, each rule to edit,
 * switch off or delete, and the sets it shares with other projects. */
export function RuleList({ state }: { state: RulesState }) {
  const { data, rules, error } = state;
  const hooks = data?.hooks;
  const active = activeCount(state);
  return (
    <div className="space-y-3">
      <p className="px-1 text-sm text-muted">
        Every Claude session in this project is given these when it starts (and again if its memory is compacted), and can't finish a turn that changed
        code until it has checked its work against each one. What it found shows on the session's card. They're kept on the PC, not in the repo.
      </p>
      {hooks && active > 0 && !hooks.installed && <HooksMissing hooks={hooks} onInstall={state.installHooks} />}
      <NewRule onAdd={state.add} />
      {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
      {rules && rules.length === 0 && (
        <p className="px-1 py-4 text-center text-sm text-muted">
          No rules of its own yet. Add what every change here must meet: “Account for thousands of users”, “No new dependencies without saying why”.
        </p>
      )}
      {rules && rules.length > 0 && (
        <ul className="space-y-2">
          {rules.map((r) => (
            <RuleCard
              key={r.id}
              rule={r}
              onEdit={(body) => state.edit(r.id, body)}
              onRemove={() => state.remove(r.id)}
              current={() => state.current(r.id)}
            />
          ))}
        </ul>
      )}
      {data?.shared && <SharedSets state={state} all={data.shared} />}
    </div>
  );
}

/** The shared sets the project uses, the others it could, and a new one. */
function SharedSets({ state, all }: { state: RulesState; all: SharedRules[] }) {
  const used = usedSets(state.data);
  const others = all.filter((s) => !used.includes(s));
  const [naming, setNaming] = useState(false);
  const { tree } = useLive();
  const machine = machineOfProject(tree, state.projectId);
  const synced = (tree?.machines ?? []).filter((m) => m.rules && (!machine || m.id === machine));
  return (
    <section className="space-y-3 border-t border-line pt-4">
      <div className="px-1">
        <h2 className="text-sm font-semibold">Shared rules</h2>
        <p className="text-sm text-muted">Sets written once and used by several projects. A change to one reaches every project that uses it.
          {synced.length > 0 && ` Kept in sync with ${machine ? "this machine" : synced.map((m) => m.name).join(", ")}.`}
        </p>
      </div>
      {used.map((s) => (
        <SharedSet key={s.id} set={s} state={state} />
      ))}
      {others.length > 0 && (
        <ul className="space-y-2">
          {others.map((s) => (
            <OtherSet key={s.id} set={s} state={state} />
          ))}
        </ul>
      )}
      {naming ? (
        <SetName
          label="Create"
          onSave={async (name) => {
            await state.sets.create(name);
            setNaming(false);
          }}
          onCancel={() => setNaming(false)}
        />
      ) : (
        <button type="button" onClick={() => setNaming(true)} className="h-9 rounded-lg bg-surface-2 px-3 text-sm hover:bg-line">
          New shared set
        </button>
      )}
    </section>
  );
}

/** Runs one change at a time, keeping what went wrong. */
function useAct() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const act = async (run: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await run();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, act, setBusy, setError };
}

function SetName({ initial = "", label, onSave, onCancel }: { initial?: string; label: string; onSave: (name: string) => Promise<unknown>; onCancel: () => void }) {
  const [name, setName] = useState(initial);
  const { busy, error, act } = useAct();
  return (
    <form
      className="space-y-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (name.trim() && !busy) act(() => onSave(name));
      }}
    >
      <div className="flex gap-2">
        <input
          autoFocus
          value={name}
          maxLength={60}
          onChange={(e) => setName(e.target.value)}
          placeholder="Production web apps"
          aria-label="Name of the shared set"
          className="h-9 min-w-0 flex-1 rounded-lg border border-line bg-surface px-3 text-base outline-none focus:border-accent md:text-sm"
        />
        <button type="submit" disabled={busy || !name.trim()} className="h-9 rounded-lg bg-accent px-3 text-sm font-medium text-white disabled:opacity-50 dark:text-bg">
          {label}
        </button>
        <button type="button" onClick={onCancel} className="h-9 rounded-lg bg-surface-2 px-3 text-sm hover:bg-line">
          Cancel
        </button>
      </div>
      {error && <p className="text-sm text-red">{error}</p>}
    </form>
  );
}

/** The names of the other projects that use a set. */
function useOthers(set: SharedRules, projectId: string) {
  const { tree } = useLive();
  return set.projects.filter((id) => id !== projectId).flatMap((id) => tree?.projects.find((p) => p.id === id)?.name ?? []);
}

function SharedSet({ set, state }: { set: SharedRules; state: RulesState }) {
  const [mode, setMode] = useState<"rename" | "delete" | null>(null);
  const { busy, error, act } = useAct();
  const others = useOthers(set, state.projectId);
  const small = "h-8 rounded-lg px-2 hover:bg-surface-2 hover:text-text disabled:opacity-50";
  return (
    <div className="space-y-2 rounded-xl border border-line p-3">
      {mode === "rename" ? (
        <SetName
          initial={set.name}
          label="Save"
          onSave={async (name) => {
            await state.sets.rename(set.id, name);
            setMode(null);
          }}
          onCancel={() => setMode(null)}
        />
      ) : (
        <div>
          <h3 className="font-medium break-words">{set.name}</h3>
          <p className="text-xs text-muted">{others.length > 0 ? `Also used by ${others.join(", ")}` : "Only this project uses it so far"}</p>
        </div>
      )}
      {set.rules.length > 0 && (
        <ul className="space-y-2">
          {set.rules.map((r) => (
            <RuleCard
              key={r.id}
              rule={r}
              everywhere={others.length > 0}
              onEdit={(body) => state.sets.editRule(set.id, r.id, body)}
              onRemove={() => state.sets.removeRule(set.id, r.id)}
              current={() => state.current(r.id)}
            />
          ))}
        </ul>
      )}
      <NewRule onAdd={(text) => state.sets.addRule(set.id, text)} placeholder={`Add a rule to ${set.name}…`} />
      {mode === "delete" ? (
        <div className="flex items-center gap-2 text-sm">
          <span className="flex-1">
            Delete this set{others.length > 0 ? ` for ${others.length + 1} projects` : ""}
            {set.rules.length > 0 ? ", with its rules" : ""}? Machines it's synced with lose it too.
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={() => act(() => state.sets.remove(set.id))}
            className="h-8 rounded-lg bg-red px-3 font-medium text-white disabled:opacity-50 dark:text-bg"
          >
            Delete
          </button>
          <button type="button" onClick={() => setMode(null)} className="h-8 rounded-lg bg-surface-2 px-3 hover:bg-line">
            Keep
          </button>
        </div>
      ) : (
        <div className="flex justify-end gap-1 text-xs text-muted">
          <button type="button" disabled={busy} onClick={() => act(() => state.sets.use(set.id, false))} className={`${small} font-medium`}>
            Stop using here
          </button>
          <button type="button" onClick={() => setMode("rename")} className={small}>
            Rename
          </button>
          <button type="button" onClick={() => setMode("delete")} className={`${small} hover:text-red`}>
            Delete
          </button>
        </div>
      )}
      {error && <p className="text-sm text-red">{error}</p>}
    </div>
  );
}

/** A set the project doesn't use: what's in it, and a way to use it. */
function OtherSet({ set, state }: { set: SharedRules; state: RulesState }) {
  const [open, setOpen] = useState(false);
  const { busy, error, act } = useAct();
  const others = useOthers(set, state.projectId);
  return (
    <li className="rounded-xl border border-line bg-surface p-3">
      <div className="flex items-center gap-2">
        <button type="button" onClick={() => setOpen(!open)} aria-expanded={open} className="min-w-0 flex-1 text-left">
          <span className="block truncate text-sm font-medium">{set.name}</span>
          <span className="block truncate text-xs text-muted">
            {set.rules.length} rule{set.rules.length === 1 ? "" : "s"} · {others.length > 0 ? `used by ${others.join(", ")}` : "not used"}
          </span>
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => act(() => state.sets.use(set.id, true))}
          className="h-8 shrink-0 rounded-lg bg-surface-2 px-3 text-xs font-medium hover:bg-line disabled:opacity-50"
        >
          Use here
        </button>
      </div>
      {open && set.rules.length > 0 && (
        <ul className="mt-2 list-disc space-y-1 pl-5 text-sm text-muted">
          {set.rules.map((r) => (
            <li key={r.id} className="break-words whitespace-pre-wrap">
              {r.text}
              {!r.enabled && " (off)"}
            </li>
          ))}
        </ul>
      )}
      {error && <p className="mt-1 text-sm text-red">{error}</p>}
    </li>
  );
}

function HooksMissing({ hooks, onInstall }: { hooks: NonNullable<Rules["hooks"]>; onInstall: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <div className="space-y-2 rounded-lg border border-amber/40 bg-amber/10 p-3 text-sm">
      <p>
        <span className="font-medium">Not enforced:</span> the hooks that hold agents to these aren't in <span className="font-mono">{hooks.settings}</span>.
        {hooks.error && <span className="text-muted"> {hooks.error}</span>}
      </p>
      {error && <p className="text-red">{error}</p>}
      <button
        type="button"
        disabled={busy}
        onClick={async () => {
          setBusy(true);
          setError(null);
          try {
            await onInstall();
          } catch (e) {
            setError(errorText(e));
          } finally {
            setBusy(false);
          }
        }}
        className="h-8 rounded-lg bg-accent px-3 text-xs font-medium text-white disabled:opacity-50 dark:text-bg"
      >
        {busy ? "Putting them in…" : "Put them in"}
      </button>
    </div>
  );
}

function NewRule({ onAdd, placeholder = "Add a rule…" }: { onAdd: (text: string) => Promise<Rule>; placeholder?: string }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const add = async () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      await onAdd(text);
      setText("");
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="space-y-2">
      <GrowingText value={text} onChange={setText} onSubmit={add} placeholder={`${placeholder} (Ctrl+Enter to add)`} />
      {error && <p className="text-sm text-red">{error}</p>}
      {text.trim() && (
        <div className="flex justify-end">
          <button
            type="button"
            onClick={add}
            disabled={busy}
            className="h-9 rounded-lg bg-accent px-4 text-sm font-medium text-white disabled:opacity-50 dark:text-bg"
          >
            {busy ? "Adding…" : "Add rule"}
          </button>
        </div>
      )}
    </div>
  );
}

function RuleCard({
  rule,
  everywhere,
  onEdit,
  onRemove,
  current: readCurrent,
}: {
  rule: Rule;
  /** Other projects are held to it too. */
  everywhere?: boolean;
  onEdit: (body: RuleEdit) => Promise<unknown>;
  onRemove: () => Promise<unknown>;
  current: () => Promise<Rule | undefined>;
}) {
  const [editing, setEditing] = useState<{ draft: string; base: number; theirs?: string } | null>(null);
  const [deleting, setDeleting] = useState(false);
  const { busy, error, act, setBusy, setError } = useAct();

  const save = async () => {
    if (!editing || !editing.draft.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await onEdit({ text: editing.draft, base: editing.base });
      setEditing(null);
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        // Changed on the other screen meanwhile: keep this draft, show
        // theirs, and let a second save put this one over it.
        const current = await readCurrent();
        if (current) {
          setEditing({ ...editing, base: current.updated_at, theirs: current.text });
          setError("Changed on another screen while you were editing. Save again to keep yours.");
        } else setError(errorText(e));
      } else setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <li className={`rounded-xl border border-line bg-surface ${rule.enabled ? "" : "opacity-70"}`}>
      <div className="flex gap-3 p-3">
        <span className="mt-0.5 shrink-0 self-start rounded-md bg-surface-2 px-1.5 py-0.5 font-mono text-xs text-muted">{rule.id}</span>
        <div className="min-w-0 flex-1">
          {editing ? (
            <div className="space-y-2">
              <GrowingText
                value={editing.draft}
                onChange={(draft) => setEditing({ ...editing, draft })}
                onSubmit={save}
                onCancel={() => {
                  setEditing(null);
                  setError(null);
                }}
                autoFocus
              />
              {editing.theirs !== undefined && (
                <div className="rounded-lg border border-line bg-surface-2 p-2.5 text-sm">
                  <div className="mb-1 text-xs font-semibold tracking-wide text-muted uppercase">It now reads</div>
                  <div className="break-words whitespace-pre-wrap">{editing.theirs}</div>
                </div>
              )}
              {error && <p className="text-sm text-red">{error}</p>}
              <div className="flex gap-2">
                <button
                  type="button"
                  onClick={save}
                  disabled={busy || !editing.draft.trim()}
                  className="h-9 rounded-lg bg-accent px-4 text-sm font-medium text-white disabled:opacity-50 dark:text-bg"
                >
                  {busy ? "Saving…" : "Save"}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setEditing(null);
                    setError(null);
                  }}
                  className="h-9 rounded-lg bg-surface-2 px-3 text-sm hover:bg-line"
                >
                  Cancel
                </button>
              </div>
            </div>
          ) : (
            <>
              <div
                onClick={() => setEditing({ draft: rule.text, base: rule.updated_at })}
                className={`cursor-text text-[15px] leading-relaxed break-words whitespace-pre-wrap ${rule.enabled ? "" : "text-muted"}`}
              >
                {rule.text}
              </div>
              {deleting ? (
                <div className="mt-2 flex items-center gap-2 text-sm">
                  <span className="flex-1">Delete this rule{everywhere ? " for every project that uses the set" : ""}?</span>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={async () => (await act(onRemove)) || setDeleting(false)}
                    className="h-8 rounded-lg bg-red px-3 font-medium text-white disabled:opacity-50 dark:text-bg"
                  >
                    Delete
                  </button>
                  <button type="button" onClick={() => setDeleting(false)} className="h-8 rounded-lg bg-surface-2 px-3 hover:bg-line">
                    Keep
                  </button>
                </div>
              ) : (
                <div className="mt-2 flex items-center gap-1 text-xs text-muted">
                  <span className="mr-auto">{rule.enabled ? "Agents are held to it" : "Off: agents aren't held to it"}</span>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => act(() => onEdit({ enabled: !rule.enabled }))}
                    className="h-8 rounded-lg px-2 font-medium hover:bg-surface-2 hover:text-text"
                  >
                    {rule.enabled ? "Turn off" : "Turn on"}
                  </button>
                  <button
                    type="button"
                    onClick={() => setEditing({ draft: rule.text, base: rule.updated_at })}
                    className="h-8 rounded-lg px-2 hover:bg-surface-2 hover:text-text"
                  >
                    Edit
                  </button>
                  <button type="button" onClick={() => setDeleting(true)} className="h-8 rounded-lg px-2 hover:bg-surface-2 hover:text-red">
                    Delete
                  </button>
                </div>
              )}
              {error && <p className="mt-1 text-sm text-red">{error}</p>}
            </>
          )}
        </div>
      </div>
    </li>
  );
}

/** A project's rules, on a page of their own: for the phone. */
export function RulesPage() {
  const { id = "" } = useParams();
  const { tree } = useLive();
  const state = useRules(id);
  const project = tree?.projects.find((p) => p.id === id);
  const title = (
    <div className="min-w-0">
      <div className="text-xs text-muted">Rules</div>
      <div className="truncate font-semibold">{project?.name ?? ""}</div>
    </div>
  );
  if (tree && !project)
    return (
      <>
        <Header back="/" title="Rules" />
        <p className="p-8 text-center text-sm text-muted">This project was removed.</p>
      </>
    );
  return (
    <>
      <Header back={`/p/${id}`} title={title} />
      <main className="mx-auto max-w-2xl px-4 py-4 pb-10">
        <RuleList state={state} />
      </main>
    </>
  );
}

/** The way to a project's rules from its page on the phone. */
export function RulesLink({ projectId }: { projectId: string }) {
  const state = useRules(projectId);
  const active = activeCount(state);
  return (
    <Link to={`/p/${projectId}/rules`} className="flex items-center gap-3 rounded-xl border border-line bg-surface p-3 active:bg-surface-2">
      <RulesIcon className="size-5 shrink-0 text-muted" />
      <span className="flex-1 text-sm font-medium">Rules</span>
      {active > 0 && <span className="text-xs text-muted">{active} on</span>}
      <svg viewBox="0 0 24 24" className="size-4 text-muted" fill="none" stroke="currentColor" strokeWidth="2">
        <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    </Link>
  );
}

export function RulesIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M12 3l7 3v5c0 4.5-3 8.3-7 10-4-1.7-7-5.5-7-10V6l7-3z" />
      <path d="M8.5 12l2.5 2.5 4.5-5" />
    </svg>
  );
}

const MARK: Record<RuleCheck["verdict"], [string, string]> = {
  pass: ["✓", "text-green"],
  fail: ["✗", "text-red"],
  na: ["–", "text-muted"],
};

/** A session's rules report on its outcome card: a count of each verdict,
 * the rules it didn't meet with why, and the rest on a tap. */
export function RulesFacts({ rules, large }: { rules: RulesOutcome; large?: boolean }) {
  const [open, setOpen] = useState(Boolean(large));
  const count = (v: RuleCheck["verdict"]) => rules.results.filter((r) => r.verdict === v).length;
  const failing = rules.results.filter((r) => r.verdict === "fail");
  const unchecked = rules.state === "unchecked";
  const shown = open ? rules.results : unchecked ? [] : failing;
  return (
    <div className="space-y-1.5 text-xs">
      <div className="flex flex-wrap items-center gap-1.5">
        {unchecked && (
          <span className="rounded-md bg-red/15 px-1.5 py-0.5 font-medium text-red" title="It changed code and stopped without checking it against the rules">
            not checked
          </span>
        )}
        {!unchecked && count("pass") > 0 && <span className="rounded-md bg-green/15 px-1.5 py-0.5 text-green">✓ {count("pass")} met</span>}
        {!unchecked && failing.length > 0 && <span className="rounded-md bg-red/15 px-1.5 py-0.5 font-medium text-red">✗ {failing.length} not met</span>}
        {!unchecked && count("na") > 0 && <span className="rounded-md bg-surface-2 px-1.5 py-0.5 text-muted">– {count("na")} n/a</span>}
        {rules.results.length > 0 && (
          <button type="button" onClick={() => setOpen(!open)} className="font-medium text-accent">
            {open ? "Less" : unchecked ? "Last report" : "Details"}
          </button>
        )}
      </div>
      {shown.length > 0 && (
        <ul className="space-y-1">
          {shown.map((r) => {
            const [mark, tone] = MARK[r.verdict];
            return (
              <li key={r.id} className="flex gap-1.5 leading-snug">
                <span className={`w-3 shrink-0 text-center font-semibold ${tone}`}>{mark}</span>
                <span className="min-w-0">
                  <span className="font-medium">{r.rule}</span>
                  <span className="block break-words whitespace-pre-wrap text-muted">{r.note}</span>
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
