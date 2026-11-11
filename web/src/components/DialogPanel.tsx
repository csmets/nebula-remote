import { useState } from "react";
import { api, errorText, type Dialog } from "../api";

/**
 * The dialog open on the session's terminal, as buttons. A tap moves the
 * terminal's cursor to that option and presses Enter, as you would.
 */
export function DialogPanel({
  agentId,
  dialog,
  onDone,
  onReply,
}: {
  agentId: string;
  dialog: Dialog;
  onDone: () => void;
  onReply: () => void;
}) {
  const [busy, setBusy] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [typing, setTyping] = useState<{ index: number; text: string } | null>(null);

  const choose = async (index: number, text?: string) => {
    setBusy(index);
    setError(null);
    try {
      await api(`/api/agents/${agentId}/choose`, { body: { index, label: dialog.options[index].label, text } });
      setTyping(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
      onDone();
    }
  };

  const dismiss = async () => {
    setError(null);
    try {
      await api(`/api/agents/${agentId}/keys`, { body: { data: "\u001b" } });
    } catch (e) {
      setError(errorText(e));
    }
    onDone();
  };

  return (
    <div className="space-y-3 rounded-2xl border border-red/40 bg-surface p-3 shadow-lg">
      <div className="text-xs font-semibold tracking-wide text-red uppercase">Waiting for you</div>
      {dialog.prompt.length > 0 && (
        <div className="max-h-[28vh] overflow-y-auto rounded-lg bg-surface-2 px-3 py-2 font-mono text-xs leading-relaxed break-words whitespace-pre-wrap">
          {dialog.prompt.join("\n")}
        </div>
      )}
      <div className="space-y-2">
        {dialog.options.map((option, i) =>
          typing?.index === i ? (
            <form
              key={i}
              className="flex gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (typing.text.trim()) choose(i, typing.text);
              }}
            >
              <input
                autoFocus
                value={typing.text}
                onChange={(e) => setTyping({ index: i, text: e.target.value })}
                placeholder="Your answer"
                className="h-11 min-w-0 flex-1 rounded-xl border border-accent bg-surface-2 px-3 outline-none"
              />
              <button disabled={busy !== null || !typing.text.trim()} className="h-11 rounded-xl bg-accent px-4 text-sm font-medium text-white disabled:opacity-40 dark:text-bg">
                Send
              </button>
            </form>
          ) : (
            <button
              key={i}
              disabled={busy !== null}
              onClick={() => (option.free_text ? setTyping({ index: i, text: "" }) : choose(i))}
              className={`flex w-full items-start gap-3 rounded-xl border px-3 py-2.5 text-left active:bg-surface-2 disabled:opacity-60 ${
                i === dialog.selected ? "border-accent" : "border-line"
              }`}
            >
              <span className="mt-0.5 font-mono text-xs text-muted">{i + 1}</span>
              <span className="min-w-0 flex-1">
                <span className="block text-[15px]">{option.free_text ? "Type an answer…" : option.label}</span>
                {option.detail && <span className="block text-xs break-all text-muted">{option.detail}</span>}
              </span>
              {busy === i && <span className="mt-1 size-4 animate-spin rounded-full border-2 border-accent border-t-transparent" />}
            </button>
          ),
        )}
      </div>
      {error && <p className="text-sm text-red">{error}</p>}
      <div className="flex justify-between text-sm">
        <button onClick={dismiss} className="py-1 text-muted active:text-text">
          Dismiss (Esc)
        </button>
        <button onClick={onReply} className="py-1 font-medium text-accent">
          Reply instead
        </button>
      </div>
    </div>
  );
}
