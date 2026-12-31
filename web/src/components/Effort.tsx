import { useCallback, useEffect, useRef, useState } from "react";
import { api, apiPath, ApiError, errorText, type Agent, type Effort } from "../api";

/** How hard Claude thinks, switched from the chat: the level it's on, which
 * opens to the ones it can go to. A switch is for this session only and
 * counts from Claude's next step. Shows nothing for a session that can't be
 * switched. */
export function EffortSwitch({ agent, onSwitching }: { agent: Agent; onSwitching: (busy: boolean) => void }) {
  const { id } = agent;
  const [effort, setEffort] = useState<Effort | null>(null);
  const [open, setOpen] = useState(false);
  const [switching, setSwitching] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // A read that a later one, or a switch, has overtaken is out of date.
  const latest = useRef(0);

  const load = useCallback(() => {
    const mine = ++latest.current;
    api<Effort>(apiPath`/api/agents/${id}/effort`).then(
      (e) => mine === latest.current && setEffort(e),
      // A linked machine on an older version can't say.
      () => mine === latest.current && setEffort(null),
    );
  }, [id]);
  const claude = agent.kind === "claude";
  useEffect(() => {
    if (claude) load();
  }, [claude, load, agent.alive, agent.status, agent.status_changed_at]);
  useEffect(() => () => void latest.current++, []);

  if (!claude || !effort || !Array.isArray(effort.levels) || effort.levels.length === 0) return null;
  const { levels, level } = effort;

  const pick = async (to: string) => {
    if (switching) return;
    if (to === level) {
      setError(null);
      setOpen(false);
      return;
    }
    latest.current++;
    setSwitching(to);
    onSwitching(true);
    setError(null);
    try {
      await api(apiPath`/api/agents/${id}/effort`, { body: { level: to } });
      latest.current++;
      setEffort({ levels, level: to });
      setOpen(false);
    } catch (e) {
      setError(e instanceof ApiError && e.status === 409 ? e.message : `Couldn't switch: ${errorText(e)}`);
      load();
    } finally {
      setSwitching(null);
      onSwitching(false);
    }
  };

  return (
    <div className="space-y-2">
      <button
        onClick={() => {
          setError(null);
          if (!open) load();
          setOpen(!open);
        }}
        aria-expanded={open}
        className="-mt-1 flex items-center gap-1.5 py-1 text-xs text-muted hover:text-text"
      >
        <Gauge levels={levels.length} at={level ? levels.indexOf(level) : -1} />
        Effort <span className="font-medium text-text">{level ?? "default"}</span>
        <svg viewBox="0 0 24 24" className={`size-3 transition-transform ${open ? "rotate-180" : ""}`} fill="none" stroke="currentColor" strokeWidth="2.5" aria-hidden>
          <path d="M6 9l6 6 6-6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      {open && (
        <>
          <div role="group" aria-label="Effort, faster to smarter" className="flex gap-1 rounded-xl bg-surface-2 p-1">
            {levels.map((l) => {
              const on = l === (switching ?? level);
              return (
                <button
                  key={l}
                  onClick={() => pick(l)}
                  disabled={switching !== null}
                  aria-pressed={on}
                  className={`h-9 min-w-0 flex-1 truncate rounded-lg text-xs font-medium ${on ? "bg-surface text-accent shadow-sm" : "text-muted hover:text-text"} ${l === switching ? "animate-pulse" : ""}`}
                >
                  {l}
                </button>
              );
            })}
          </div>
          <p className="text-xs text-muted">
            {switching
              ? agent.alive
                ? "Switching…"
                : "Waking the session to switch it…"
              : "Lower is faster, higher thinks harder. For this chat only, from Claude's next step."}
          </p>
        </>
      )}
      {error && <p className="text-sm text-red">{error}</p>}
    </div>
  );
}

/** Rising bars, filled up to the level it's on. */
function Gauge({ levels, at }: { levels: number; at: number }) {
  return (
    <span className="flex h-3 items-end gap-px" aria-hidden>
      {Array.from({ length: levels }, (_, i) => (
        <span key={i} className={`w-[3px] rounded-[1px] ${i <= at ? "bg-accent" : "bg-line"}`} style={{ height: `${(100 * (i + 1)) / levels}%` }} />
      ))}
    </span>
  );
}
