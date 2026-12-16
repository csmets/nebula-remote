import { useMemo, useState } from "react";
import { Link } from "react-router";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ago } from "../api";
import { useNow } from "../components/ui";
import { SEVERITY_LOOK, SEVERITY_ORDER, waiting, type PlacedThread, type SendError, type Thread, type ThreadActions } from "./discussion";
import { Icon, ICONS, PathLabel } from "./parts";

function linesLabel(start: number, end: number) {
  if (!start) return "Whole file";
  return start === end ? `Line ${start}` : `Lines ${start}–${end}`;
}

function SeverityBadge({ thread }: { thread: Thread }) {
  const look = thread.severity ? SEVERITY_LOOK[thread.severity] : null;
  if (look) return <span className={`rounded-full px-1.5 py-px text-[10px] font-bold tracking-wide uppercase ${look.className}`}>{look.label}</span>;
  if (thread.messages[0]?.from === "you") return <span className="rounded-full bg-surface-2 px-1.5 py-px text-[10px] font-bold tracking-wide text-muted uppercase">Your question</span>;
  return null;
}

/** The first line of what it says, for a list. */
export function headline(t: Thread) {
  return t.title || (t.messages[0]?.body ?? "").replace(/[#*`>_]/g, "").trim().split("\n")[0];
}

function copy(text: string) {
  navigator.clipboard?.writeText(text).catch(() => {});
}

/** One conversation: under its lines in the code, or above the file when
 * it's about the whole of it. */
export function ThreadCard({ placed, actions }: { placed: PlacedThread; actions: ThreadActions }) {
  const { thread: t, outdated } = placed;
  const now = useNow();
  const [open, setOpen] = useState(!t.resolved);
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<SendError | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [fixing, setFixing] = useState(false);
  const agentName = actions.agentName(t) ?? "the agent";
  const busy = actions.agentBusy(t);
  const isWaiting = waiting(t);
  const border = t.resolved ? "var(--line)" : t.severity ? SEVERITY_LOOK[t.severity].border : "var(--accent)";

  const send = async (dismiss = false) => {
    if (!draft.trim() || sending) return;
    setSending(true);
    setError(null);
    try {
      await actions.reply(t.id, draft, dismiss);
      setDraft("");
    } catch (e) {
      setError(e as SendError);
    } finally {
      setSending(false);
    }
  };

  /** A new session in the worktree takes it on, with the draft as
   * instructions for it. */
  const fix = async () => {
    if (fixing) return;
    setFixing(true);
    setError(null);
    try {
      await actions.fix(t.id, draft);
      setDraft("");
      setOpen(true);
    } catch (e) {
      setError({ message: (e as SendError).message, question: false });
    } finally {
      setFixing(false);
    }
  };
  const fixedBy = t.fixer && t.fixer === t.agent ? agentName : null;

  const del = () => {
    if (!confirmDelete) {
      setConfirmDelete(true);
      setTimeout(() => setConfirmDelete(false), 3000);
      return;
    }
    actions.remove(t.id).catch(() => {});
  };

  return (
    <div
      className="max-w-[760px] overflow-hidden rounded-[10px] border border-l-[3px] border-line bg-surface font-sans text-[13px] leading-[1.45] whitespace-normal text-text shadow-[0_4px_18px_rgb(0_0_0/0.18)]"
      style={{ borderLeftColor: border }}
    >
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 px-3 pt-2 text-[11px] text-muted">
        <button onClick={() => setOpen(!open)} className="-ml-1 grid size-5 place-items-center rounded hover:bg-surface-2" aria-label={open ? "Fold" : "Unfold"}>
          <Icon d={ICONS.chevron} className={`size-3 transition ${open ? "rotate-90" : ""}`} />
        </button>
        <SeverityBadge thread={t} />
        <span className="font-semibold">{linesLabel(placed.start, placed.end)}</span>
        {outdated && <span className="rounded-full bg-amber/15 px-1.5 text-amber">code changed</span>}
        {t.resolved && (
          <span className="flex items-center gap-0.5 text-green">
            <Icon d={ICONS.check} className="size-3" /> Resolved
          </span>
        )}
        <span className="flex-1" />
        {!t.resolved && (
          <button
            onClick={fix}
            disabled={fixing}
            className="flex items-center gap-1 rounded-md px-2 py-0.5 font-medium text-accent hover:bg-accent/10 disabled:opacity-50"
            title={draft.trim() ? "Start a new session on this branch to fix this, with what you've typed as its instructions" : "Start a new session on this branch to fix this"}
          >
            {fixing ? <span className="size-3 animate-spin rounded-full border-2 border-current border-t-transparent" /> : <Icon d={ICONS.wrench} className="size-3" />}
            {fixing ? "Starting…" : t.fixer ? "Fix again" : "Fix it"}
          </button>
        )}
        <button onClick={() => actions.resolve(t.id, !t.resolved).catch(() => {})} className="rounded-md px-2 py-0.5 font-medium hover:bg-surface-2 hover:text-text">
          {t.resolved ? "Reopen" : "Resolve"}
        </button>
        <button onClick={del} className={`rounded-md px-2 py-0.5 font-medium hover:bg-surface-2 ${confirmDelete ? "text-red" : "hover:text-red"}`}>
          {confirmDelete ? "Delete it?" : "Delete"}
        </button>
      </div>
      {t.title && (
        <button onClick={() => setOpen(!open)} className="block w-full px-3 pt-1 text-left text-sm font-semibold">
          {t.title}
        </button>
      )}
      {!open ? (
        <button onClick={() => setOpen(true)} className="block w-full truncate px-3 pt-0.5 pb-2 text-left text-xs text-muted hover:text-text">
          {!t.title && headline(t)}
          {t.messages.length > 1 && ` · ${t.messages.length} messages`}
        </button>
      ) : (
        <>
          <div className="divide-y divide-line/70">
            {t.messages.map((m) => (
              <div key={m.id} className="group/msg px-3 py-2">
                <div className="mb-0.5 flex items-center gap-2 text-[11px] text-muted">
                  <span className={`font-semibold ${m.from === "you" ? "text-text" : "text-accent"}`}>{m.from === "you" ? "You" : agentName}</span>
                  <span>{ago(m.at, now) === "now" ? "just now" : `${ago(m.at, now)} ago`}</span>
                  <span className="flex-1" />
                  <button
                    onClick={() => {
                      copy(m.body);
                      setCopied(m.id);
                      setTimeout(() => setCopied((c) => (c === m.id ? null : c)), 1500);
                    }}
                    className="rounded px-1.5 py-0.5 opacity-0 group-hover/msg:opacity-100 hover:bg-surface-2 hover:text-text focus:opacity-100 max-lg:opacity-60"
                    title="Copy this message's Markdown, to use in your own review on GitHub"
                  >
                    {copied === m.id ? "Copied" : "Copy"}
                  </button>
                </div>
                <div className="md text-[13px]">
                  <Markdown remarkPlugins={[remarkGfm]} components={{ a: ({ node: _, ...props }) => <a {...props} target="_blank" rel="noreferrer" /> }}>
                    {m.body}
                  </Markdown>
                </div>
              </div>
            ))}
          </div>
          {isWaiting && (
            <div className="flex items-center gap-2 border-t border-line/70 px-3 py-1.5 text-[11px] text-muted">
              {busy && <span className="size-3 animate-spin rounded-full border-2 border-current border-t-transparent" />}
              <span className="flex-1">
                {fixedBy
                  ? busy
                    ? `${fixedBy} is fixing it…`
                    : `${fixedBy} was started to fix it. What it changed lands here.`
                  : busy
                    ? `${agentName} is answering…`
                    : `Sent to ${agentName}. Its answer lands here.`}
              </span>
              {fixedBy && (
                <Link to={`/s/${t.fixer}`} className="rounded px-1.5 py-0.5 font-medium text-accent hover:bg-accent/10">
                  Open session
                </Link>
              )}
            </div>
          )}
          <div className="border-t border-line/70 p-2">
            <textarea
              value={draft}
              onChange={(e) => {
                setDraft(e.target.value);
                e.target.style.height = "auto";
                e.target.style.height = `${Math.min(e.target.scrollHeight + 2, 280)}px`;
              }}
              onKeyDown={(e) => {
                e.stopPropagation();
                if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                  e.preventDefault();
                  send();
                } else if (e.key === "Escape") {
                  e.preventDefault();
                  (e.target as HTMLTextAreaElement).blur();
                }
              }}
              rows={1}
              placeholder={t.messages[0]?.from === "agent" ? `Reply to ${agentName}: ask why, push back, or ask for an example` : `Follow up with ${agentName}`}
              className="block w-full resize-none rounded-lg border border-line bg-bg px-2.5 py-1.5 text-[13px] outline-none focus:border-accent"
            />
            {error && (
              <div className="mt-1.5 space-y-1.5 rounded-md bg-red/10 p-2 text-xs text-red">
                <p>{error.message}</p>
                {error.question && (
                  <button onClick={() => send(true)} className="rounded-md bg-red/15 px-2 py-0.5 font-medium hover:bg-red/25">
                    Dismiss the question and send
                  </button>
                )}
              </div>
            )}
            {draft.trim() && (
              <div className="mt-1.5 flex items-center justify-end gap-2 text-xs">
                <span className="flex-1 text-[11px] text-muted max-lg:hidden">Ctrl+Enter to send to {agentName}</span>
                <button onClick={() => setDraft("")} className="rounded-md px-2.5 py-1 text-muted hover:bg-surface-2">
                  Cancel
                </button>
                {!t.resolved && (
                  <button
                    onClick={fix}
                    disabled={fixing}
                    className="flex items-center gap-1.5 rounded-md border border-accent/40 px-2.5 py-1 font-medium text-accent hover:bg-accent/10 disabled:opacity-50"
                    title="Start a new session on this branch to fix this, with what you've typed as its instructions"
                  >
                    <Icon d={ICONS.wrench} className="size-3" />
                    {fixing ? "Starting…" : "Fix with this"}
                  </button>
                )}
                <button
                  onClick={() => send()}
                  disabled={sending}
                  className="flex items-center gap-1.5 rounded-md bg-accent px-2.5 py-1 font-medium text-white hover:brightness-110 disabled:opacity-50 dark:text-bg"
                >
                  <Icon d={ICONS.send} className="size-3" />
                  {sending ? "Sending…" : "Reply"}
                </button>
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
}

/** Every thread on the worktree, by file, to step through. */
export function ThreadsPanel({
  placed,
  order,
  actions,
  error,
  onJump,
  onClear,
}: {
  placed: PlacedThread[];
  /** Files in the order the change list shows them. */
  order: string[];
  actions: ThreadActions;
  error: string | null;
  onJump: (p: PlacedThread) => void;
  onClear: (resolvedOnly: boolean) => void;
}) {
  const [show, setShow] = useState<"open" | "all">("open");
  const [confirmClear, setConfirmClear] = useState(false);
  const open = placed.filter((p) => !p.thread.resolved);
  const resolved = placed.length - open.length;
  const shown = show === "open" ? open : placed;
  const groups = useMemo(() => {
    const rank = new Map(order.map((p, i) => [p, i]));
    const sorted = [...shown].sort(
      (a, b) =>
        (rank.get(a.thread.path) ?? 1e9) - (rank.get(b.thread.path) ?? 1e9) ||
        a.thread.path.localeCompare(b.thread.path) ||
        a.start - b.start ||
        (SEVERITY_ORDER[a.thread.severity ?? ""] ?? 9) - (SEVERITY_ORDER[b.thread.severity ?? ""] ?? 9),
    );
    const by = new Map<string, PlacedThread[]>();
    for (const p of sorted) by.set(p.thread.path, [...(by.get(p.thread.path) ?? []), p]);
    return [...by.entries()];
  }, [shown, order]);
  const counts = useMemo(() => {
    const c: Record<string, number> = {};
    for (const p of open) if (p.thread.severity) c[p.thread.severity] = (c[p.thread.severity] ?? 0) + 1;
    return c;
  }, [open]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line px-4 py-2 text-xs">
        <div className="flex rounded-lg bg-surface-2 p-0.5">
          {(
            [
              ["open", `Open ${open.length}`],
              ["all", `All ${placed.length}`],
            ] as const
          ).map(([v, label]) => (
            <button
              key={v}
              onClick={() => setShow(v)}
              className={`rounded-md px-2.5 py-1 font-medium ${show === v ? "bg-surface text-text shadow-sm" : "text-muted hover:text-text"}`}
            >
              {label}
            </button>
          ))}
        </div>
        <div className="flex flex-wrap gap-1">
          {(["high", "medium", "low", "question", "nit"] as const)
            .filter((s) => counts[s])
            .map((s) => (
              <span key={s} className={`rounded-full px-1.5 py-px text-[10px] font-bold uppercase ${SEVERITY_LOOK[s].className}`}>
                {counts[s]} {SEVERITY_LOOK[s].label}
              </span>
            ))}
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        {error && <p className="mb-3 rounded-lg bg-red/10 p-2 text-xs text-red">{error}</p>}
        {shown.length === 0 ? (
          <div className="rounded-xl border border-dashed border-line p-4 text-sm text-muted">
            <p className="font-medium text-text">{placed.length ? "Nothing open" : "No threads yet"}</p>
            <p className="mt-1">
              An agent reviewing this branch files each finding here, under the lines it's about: start one with <b>Review</b> on the pull request's page,
              or ask a session to run <code className="rounded bg-surface-2 px-1 text-xs">nebula-remote review --help</code>. Reply under a finding to talk it
              through. To ask about any code yourself, select it and choose <b>Ask the agent</b>.
            </p>
            <p className="mt-2 text-xs">Nothing here is posted to GitHub.</p>
          </div>
        ) : (
          <div className="space-y-4">
            {groups.map(([path, items]) => (
              <section key={path}>
                <PathLabel path={path} className="mb-1.5 text-xs" />
                <ul className="space-y-1.5">
                  {items.map((p) => {
                    const t = p.thread;
                    const w = waiting(t);
                    return (
                      <li key={t.id}>
                        <button
                          onClick={() => onJump(p)}
                          className={`block w-full rounded-lg border border-line bg-surface px-3 py-2 text-left hover:border-accent/50 ${t.resolved ? "opacity-60" : ""}`}
                        >
                          <div className="flex items-center gap-2 text-[11px] text-muted">
                            <SeverityBadge thread={t} />
                            <span className="font-semibold">{linesLabel(p.start, p.end).toLowerCase()}</span>
                            {p.outdated && <span className="rounded-full bg-amber/15 px-1.5 text-amber">code changed</span>}
                            <span className="flex-1" />
                            {t.resolved ? (
                              <Icon d={ICONS.check} className="size-3 text-green" />
                            ) : w ? (
                              <span className="flex items-center gap-1 text-accent">
                                {actions.agentBusy(t) && <span className="size-2.5 animate-spin rounded-full border-2 border-current border-t-transparent" />}
                                {t.fixer && t.fixer === t.agent ? "being fixed" : "awaiting answer"}
                              </span>
                            ) : (
                              t.messages.length > 1 && (
                                <span className="flex items-center gap-0.5">
                                  <Icon d={ICONS.comment} className="size-3" />
                                  {t.messages.length}
                                </span>
                              )
                            )}
                          </div>
                          <p className="mt-0.5 line-clamp-2 text-sm">{headline(t)}</p>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </section>
            ))}
          </div>
        )}
      </div>
      {placed.length > 0 && (
        <footer className="flex shrink-0 items-center gap-2 border-t border-line px-4 py-2.5 text-xs">
          <span className="flex-1 text-muted">Kept on your PC. Nothing goes to GitHub.</span>
          {resolved > 0 && (
            <button onClick={() => onClear(true)} className="rounded-md px-2 py-1 text-muted hover:bg-surface-2 hover:text-text">
              Clear resolved
            </button>
          )}
          <button
            onClick={() => {
              if (!confirmClear) {
                setConfirmClear(true);
                setTimeout(() => setConfirmClear(false), 3000);
              } else onClear(false);
            }}
            className={`rounded-md px-2 py-1 hover:bg-surface-2 ${confirmClear ? "text-red" : "text-muted hover:text-red"}`}
          >
            {confirmClear ? "Delete every thread?" : "Delete all"}
          </button>
        </footer>
      )}
    </div>
  );
}
