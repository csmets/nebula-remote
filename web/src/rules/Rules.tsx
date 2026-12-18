import { useCallback, useEffect, useRef, useState } from "react";
import { Link, useParams } from "react-router";
import { api, apiPath, ApiError, errorText, machineOfProject, onMachine, type Rule, type RuleCheck, type Rules, type RulesOutcome } from "../api";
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
  const edit = (id: string, body: { text?: string; base?: number; enabled?: boolean }) =>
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

  return { projectId, data, rules: data?.rules ?? null, error, add, edit, remove, installHooks, reload: load };
}

export type RulesState = ReturnType<typeof useRules>;

/** How many rules agents are held to now. */
export const activeCount = (state: RulesState) => state.rules?.filter((r) => r.enabled).length ?? 0;

/** A project's rules: what they do, a box to add one, and each rule to
 * edit, switch off or delete. */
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
          No rules yet. Add what every change here must meet: “Account for thousands of users”, “No new dependencies without saying why”.
        </p>
      )}
      {rules && rules.length > 0 && (
        <ul className="space-y-2">
          {rules.map((r) => (
            <RuleCard key={r.id} rule={r} state={state} />
          ))}
        </ul>
      )}
    </div>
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

function NewRule({ onAdd }: { onAdd: (text: string) => Promise<Rule> }) {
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
      <GrowingText value={text} onChange={setText} onSubmit={add} placeholder="Add a rule… (Ctrl+Enter to add)" />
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

function RuleCard({ rule, state }: { rule: Rule; state: RulesState }) {
  const [editing, setEditing] = useState<{ draft: string; base: number; theirs?: string } | null>(null);
  const [deleting, setDeleting] = useState(false);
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

  const save = async () => {
    if (!editing || !editing.draft.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await state.edit(rule.id, { text: editing.draft, base: editing.base });
      setEditing(null);
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        // Changed on the other screen meanwhile: keep this draft, show
        // theirs, and let a second save put this one over it.
        const fresh = await api<Rules>(apiPath`/api/projects/${state.projectId}/rules`).catch(() => null);
        const current = fresh?.rules.find((r) => r.id === rule.id);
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
                  <span className="flex-1">Delete this rule?</span>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={async () => (await act(() => state.remove(rule.id))) || setDeleting(false)}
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
                    onClick={() => act(() => state.edit(rule.id, { enabled: !rule.enabled }))}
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
