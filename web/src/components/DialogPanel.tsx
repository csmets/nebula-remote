import { useEffect, useState } from "react";
import { api, apiPath, errorText, type Dialog, type DialogOption } from "../api";

/**
 * The dialog open on the session's terminal, as buttons. A tap moves the
 * terminal's cursor to that option and presses Enter, as you would. In a
 * pick-several question a tap toggles that box instead, the free-text row
 * takes what you type, and Submit (or Next) moves on.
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

  // A toggle shows once the screen is read again: until then, keep the spinner.
  useEffect(() => setBusy(null), [dialog]);

  const choose = async (index: number, text?: string) => {
    setBusy(index);
    setError(null);
    try {
      await api(apiPath`/api/agents/${agentId}/choose`, { body: { index, label: dialog.options[index].label, text } });
      setTyping(null);
    } catch (e) {
      setError(errorText(e));
      setBusy(null);
    } finally {
      onDone();
    }
  };

  const dismiss = async () => {
    setError(null);
    try {
      await api(apiPath`/api/agents/${agentId}/keys`, { body: { data: "\u001b" } });
    } catch (e) {
      setError(errorText(e));
    }
    onDone();
  };

  // What a free-text row holds: in a pick-several question, its label once ticked.
  const held = (option: DialogOption) => (dialog.multi && option.checked ? option.label : "");

  const typeBox = (i: number) =>
    typing && (
      <form
        key={i}
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          // Clearing a pick-several answer is fine; elsewhere text is the answer.
          if (dialog.multi || typing.text.trim()) choose(i, typing.text);
        }}
      >
        <input
          autoFocus
          value={typing.text}
          onChange={(e) => setTyping({ index: i, text: e.target.value })}
          placeholder="Your answer"
          className="h-11 min-w-0 flex-1 rounded-xl border border-accent bg-surface-2 px-3 outline-none"
        />
        <button
          disabled={busy !== null || (!dialog.multi && !typing.text.trim())}
          className="h-11 rounded-xl bg-accent px-4 text-sm font-medium text-white disabled:opacity-40 dark:text-bg"
        >
          {busy === i ? <span className="block size-4 animate-spin rounded-full border-2 border-current border-t-transparent" /> : dialog.multi ? "Done" : "Send"}
        </button>
        <button type="button" onClick={() => setTyping(null)} className="h-11 px-1 text-sm text-muted">
          Cancel
        </button>
      </form>
    );

  const options = dialog.options.map((option, i) => ({ option, i }));
  const actions = dialog.multi ? options.filter(({ option }) => option.checked === null) : [];
  const choices = dialog.multi ? options.filter(({ option }) => option.checked !== null) : options;

  return (
    <div className="space-y-3 rounded-2xl border border-red/40 bg-surface p-3 shadow-lg">
      <div className="flex items-baseline justify-between gap-2">
        <div className="text-xs font-semibold tracking-wide text-red uppercase">Waiting for you</div>
        {dialog.multi && <div className="text-xs text-muted">Pick any, then {actions[0]?.option.label ?? "submit"}</div>}
      </div>
      {dialog.prompt.length > 0 && (
        <div className="max-h-[28vh] overflow-y-auto rounded-lg bg-surface-2 px-3 py-2 font-mono text-xs leading-relaxed break-words whitespace-pre-wrap">
          {dialog.prompt.join("\n")}
        </div>
      )}
      <div className="max-h-[45vh] space-y-2 overflow-y-auto">
        {choices.map(({ option, i }) =>
          typing?.index === i ? (
            typeBox(i)
          ) : (
            <button
              key={i}
              disabled={busy !== null}
              onClick={() => (option.free_text ? setTyping({ index: i, text: held(option) }) : choose(i))}
              className={`flex w-full items-start gap-3 rounded-xl border px-3 py-2.5 text-left active:bg-surface-2 disabled:opacity-60 ${
                i === dialog.selected ? "border-accent" : "border-line"
              }`}
            >
              {dialog.multi ? (
                <span
                  className={`mt-0.5 grid size-5 shrink-0 place-items-center rounded-md border-2 ${
                    option.checked ? "border-accent bg-accent text-white dark:text-bg" : "border-line"
                  }`}
                  aria-hidden
                >
                  {option.checked && (
                    <svg viewBox="0 0 24 24" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="3.5">
                      <path d="M5 12.5l4.5 4.5L19 7.5" strokeLinecap="round" strokeLinejoin="round" />
                    </svg>
                  )}
                </span>
              ) : (
                <span className="mt-0.5 font-mono text-xs text-muted">{i + 1}</span>
              )}
              <span className="min-w-0 flex-1">
                <span className="block text-[15px]">
                  {option.free_text ? (held(option) ? `“${held(option)}”` : "Type something else…") : option.label}
                </span>
                {option.detail && <span className="block text-xs break-all text-muted">{option.detail}</span>}
              </span>
              {busy === i && <span className="mt-1 size-4 animate-spin rounded-full border-2 border-accent border-t-transparent" />}
            </button>
          ),
        )}
      </div>
      {actions.map(({ option, i }) => (
        <button
          key={i}
          disabled={busy !== null || typing !== null}
          onClick={() => choose(i)}
          className="flex h-11 w-full items-center justify-center gap-2 rounded-xl bg-accent text-[15px] font-medium text-white disabled:opacity-40 dark:text-bg"
        >
          {option.label}
          {busy === i && <span className="size-4 animate-spin rounded-full border-2 border-current border-t-transparent" />}
        </button>
      ))}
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
