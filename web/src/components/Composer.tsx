import { useState } from "react";
import { api, apiPath, ApiError, errorText, type Agent } from "../api";
import { EffortSwitch } from "./Effort";

function draftKey(id: string) {
  return `draft:${id}`;
}

function loadDraft(id: string) {
  try {
    return localStorage.getItem(draftKey(id)) ?? "";
  } catch {
    return "";
  }
}

function saveDraft(id: string, text: string) {
  try {
    if (text) localStorage.setItem(draftKey(id), text);
    else localStorage.removeItem(draftKey(id));
  } catch {
    // Private mode: drafts just don't survive a reload.
  }
}

/** The reply box. With `dismiss`, sending first closes the open question (Esc). */
export function Composer({
  agent,
  dismiss,
  onSent,
  onCancel,
}: {
  agent: Agent;
  dismiss?: boolean;
  onSent: () => void;
  onCancel?: () => void;
}) {
  const [text, setText] = useState(() => loadDraft(agent.id));
  const [busy, setBusy] = useState(false);
  // A message waits for a switch, to be answered at the new level.
  const [switching, setSwitching] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const edit = (value: string) => {
    setText(value);
    saveDraft(agent.id, value);
  };

  const send = async () => {
    if (!text.trim() || busy || switching) return;
    setBusy(true);
    setError(null);
    try {
      await api(apiPath`/api/agents/${agent.id}/send`, { body: { text, dismiss: Boolean(dismiss) } });
      edit("");
      onSent();
    } catch (e) {
      setError(e instanceof ApiError && e.status === 409 ? e.message : `Couldn't send: ${errorText(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const stop = () => api(apiPath`/api/agents/${agent.id}/keys`, { body: { data: "\u001b" } }).catch((e) => setError(errorText(e)));

  const placeholder = !agent.alive
    ? "Message — wakes the session"
    : agent.status === "running"
      ? "Queue a message"
      : "Message";

  return (
    <div className="space-y-2">
      {dismiss && (
        <div className="flex items-center justify-between text-xs text-muted">
          <span>Sending dismisses the open question.</span>
          {onCancel && (
            <button onClick={onCancel} className="font-medium text-accent">
              Back to options
            </button>
          )}
        </div>
      )}
      {/* With a question open, the keys would answer it. */}
      {!dismiss && <EffortSwitch agent={agent} onSwitching={setSwitching} />}
      {error && <p className="text-sm text-red">{error}</p>}
      <div className="flex items-end gap-2">
        <textarea
          value={text}
          onChange={(e) => edit(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) send();
          }}
          rows={1}
          placeholder={placeholder}
          className="max-h-40 min-h-11 flex-1 resize-none rounded-2xl border border-line bg-surface px-4 py-2.5 text-[15px] outline-none [field-sizing:content] focus:border-accent"
        />
        {agent.status === "running" && !text.trim() ? (
          <button onClick={stop} className="grid size-11 shrink-0 place-items-center rounded-full bg-surface-2 active:bg-line" aria-label="Interrupt">
            <span className="size-3.5 rounded-sm bg-text" />
          </button>
        ) : (
          <button
            onClick={send}
            disabled={!text.trim() || busy || switching}
            className="grid size-11 shrink-0 place-items-center rounded-full bg-accent text-white disabled:opacity-40 dark:text-bg"
            aria-label="Send"
          >
            {busy ? (
              <span className="size-4 animate-spin rounded-full border-2 border-current border-t-transparent" />
            ) : (
              <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="2.2">
                <path d="M12 19V5M5 12l7-7 7 7" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
            )}
          </button>
        )}
      </div>
    </div>
  );
}
