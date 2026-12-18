import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { ago, api, apiPath, errorText, placeOf, type Agent } from "../api";
import { Composer } from "../components/Composer";
import { Button, Header, StatusDot, useNow } from "../components/ui";
import { useLive } from "../tree";
import { OutcomeFacts } from "./OutcomeCard";
import { leftOpen, triageQueue, useOutcome } from "./outcome";
import { archiveWithUndo, showToast, useToastLift } from "./toast";

/** Every Done card, one after another, like clearing an email inbox:
 * archive it, keep it (marked read), reply, or open its PR or changes. */
export function TriagePage() {
  const [params] = useSearchParams();
  const all = params.get("all") === "1";
  // A fresh queue for each kind of triage.
  return <Triage key={String(all)} all={all} />;
}

function Triage({ all }: { all: boolean }) {
  const { tree } = useLive();
  const navigate = useNavigate();
  // Taken once: archiving or reading one mustn't reshuffle the rest.
  const [queue, setQueue] = useState<string[] | null>(null);
  const [at, setAt] = useState(0);
  const [cleared, setCleared] = useState(0);
  useEffect(() => {
    if (tree && queue === null) setQueue(triageQueue(tree, all));
  }, [tree, queue, all]);

  const id = queue?.[at];
  const agent = tree?.agents.find((a) => a.id === id);
  const next = useCallback(() => setAt((i) => i + 1), []);
  const back = useCallback(() => setAt((i) => Math.max(0, i - 1)), []);

  if (!tree || !queue) return <Header back title="Triage" />;
  const total = queue.length;
  const title = (
    <div className="flex items-baseline gap-2">
      <span className="font-semibold">{all ? "Close out" : "Triage"}</span>
      {at < total && (
        <span className="text-xs text-muted">
          {at + 1} of {total}
        </span>
      )}
    </div>
  );
  const progress = (
    <div className="h-0.5 bg-line">
      <div className="h-full bg-accent transition-all" style={{ width: `${total ? (Math.min(at, total) / total) * 100 : 100}%` }} />
    </div>
  );

  if (at >= total) {
    const open = all ? 0 : leftOpen(tree).length;
    return (
      <>
        <Header back title={title} below={progress} />
        <main className="mx-auto max-w-2xl space-y-4 px-4 py-12 text-center">
          <p className="text-lg font-medium">{total === 0 ? "Nothing to triage." : "That's all of them."}</p>
          {cleared > 0 && <p className="text-sm text-muted">{cleared} cleared.</p>}
          <div className="flex justify-center gap-2">
            {at > 0 && (
              <Button kind="quiet" onClick={back}>
                Back
              </Button>
            )}
            <Button onClick={() => navigate("/")}>Inbox</Button>
          </div>
          {open > 0 && (
            <p className="pt-4 text-sm text-muted">
              {open} finished session{open === 1 ? " you've read is" : "s you've read are"} still open.{" "}
              <Link to="/triage?all=1" className="font-medium text-accent">
                Step through {open === 1 ? "it" : "them"}
              </Link>
            </p>
          )}
        </main>
      </>
    );
  }

  return (
    <>
      <Header back title={title} below={progress} />
      {agent ? (
        <Card
          key={agent.id}
          agent={agent}
          onNext={next}
          onBack={at > 0 ? back : undefined}
          onCleared={() => {
            setCleared((n) => n + 1);
            next();
          }}
        />
      ) : (
        <Gone id={id!} onNext={next} onBack={at > 0 ? back : undefined} />
      )}
    </>
  );
}

/** One session up for triage, its actions at the thumb. */
function Card({ agent, onNext, onBack, onCleared }: { agent: Agent; onNext: () => void; onBack?: () => void; onCleared: () => void }) {
  const { tree } = useLive();
  const now = useNow();
  const navigate = useNavigate();
  const { project, branch, isMain } = placeOf(tree!, agent);
  const { outcome, error } = useOutcome(agent);
  const [replying, setReplying] = useState(false);
  const [busy, setBusy] = useState(false);
  // A second a before the first archive lands mustn't send another.
  const archiving = useRef(false);
  const composer = useRef<HTMLDivElement>(null);
  useToastLift("9.5rem");
  useEffect(() => {
    if (replying) composer.current?.querySelector("textarea")?.focus();
  }, [replying]);

  const archive = async () => {
    if (agent.role === "orchestrator" || archiving.current) return;
    archiving.current = true;
    setBusy(true);
    try {
      await archiveWithUndo(agent);
      onCleared();
    } catch (e) {
      showToast(`Couldn't archive it: ${errorText(e)}`, { error: true });
      archiving.current = false;
      setBusy(false);
    }
  };
  // Keeping it means you've read it: it leaves Done, as opening it would.
  const keep = async () => {
    if (agent.unseen) await api(apiPath`/api/agents/${agent.id}/seen`, { method: "POST" }).catch(() => {});
    onCleared();
  };
  const openPr = () => outcome?.pr && window.open(outcome.pr.url, "_blank", "noreferrer");
  const changes = () => navigate(`/s/${agent.id}/changes`);

  // At the PC: a, m, r, o, c, and j / k (or the arrows) to move. While
  // replying, keys are the reply's; Escape puts it away.
  const keys = useRef({ archive, keep, openPr, changes, onNext, onBack, replying, setReplying });
  keys.current = { archive, keep, openPr, changes, onNext, onBack, replying, setReplying };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const k = keys.current;
      if (k.replying) {
        if (e.key === "Escape") k.setReplying(false);
        return;
      }
      const target = e.target as HTMLElement;
      if (e.metaKey || e.ctrlKey || e.altKey || target.closest("input, textarea, [contenteditable]")) return;
      const act: Record<string, (() => void) | undefined> = {
        a: k.archive,
        m: k.keep,
        r: () => k.setReplying(true),
        o: k.openPr,
        c: k.changes,
        j: k.onNext,
        ArrowRight: k.onNext,
        k: k.onBack,
        ArrowLeft: k.onBack,
      };
      const run = act[e.key];
      if (run) {
        e.preventDefault();
        run();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <>
      <main className="mx-auto max-w-2xl space-y-4 px-4 py-4 pb-48">
        <Link to={`/s/${agent.id}`} className="block">
          <div className="flex items-center gap-2">
            <StatusDot agent={agent} />
            <span className="truncate text-lg font-semibold">{agent.name}</span>
            <span className="ml-auto shrink-0 text-xs text-muted">{ago(agent.status_changed_at, now)}</span>
          </div>
          <div className="truncate text-xs text-muted">
            {project}
            {!isMain && <span className="font-mono"> · {branch}</span>}
          </div>
        </Link>
        <div className="rounded-xl border border-line bg-surface p-4">
          <OutcomeFacts outcome={outcome} error={error} fallback={agent.last_prompt} large />
        </div>
        {agent.last_prompt && (
          <div className="px-1 text-xs text-muted">
            <div className="text-[0.7rem] font-semibold tracking-wide uppercase">You asked</div>
            <p className="mt-0.5 line-clamp-3">{agent.last_prompt}</p>
          </div>
        )}
      </main>
      <footer
        className="fixed inset-x-0 bottom-0 border-t border-line bg-bg/95 px-4 pt-3 backdrop-blur"
        style={{ paddingBottom: "calc(0.75rem + env(safe-area-inset-bottom))" }}
      >
        <div className="mx-auto max-w-2xl space-y-2">
          {replying ? (
            <div ref={composer} className="space-y-2">
              <Composer
                agent={agent}
                onSent={() => {
                  setReplying(false);
                  showToast(`Sent to ${agent.name}`);
                  onCleared();
                }}
              />
              <button onClick={() => setReplying(false)} className="text-xs font-medium text-muted">
                Cancel <Kbd>esc</Kbd>
              </button>
            </div>
          ) : (
            <>
              <div className="grid grid-cols-3 gap-2">
                <Big onClick={archive} disabled={busy || agent.role === "orchestrator"} hint="a" primary>
                  {busy ? "Archiving…" : "Archive"}
                </Big>
                <Big onClick={keep} hint="m">
                  Keep
                </Big>
                <Big onClick={() => setReplying(true)} hint="r">
                  Reply
                </Big>
              </div>
              <div className="flex gap-2">
                <Small onClick={onBack} disabled={!onBack} hint="k">
                  ‹ Back
                </Small>
                <Small onClick={openPr} disabled={!outcome?.pr} hint="o">
                  {outcome?.pr ? `PR #${outcome.pr.number}` : "No PR"}
                </Small>
                <Small onClick={changes} hint="c">
                  Changes
                </Small>
                <Small onClick={onNext} hint="j">
                  Skip ›
                </Small>
              </div>
            </>
          )}
        </div>
      </footer>
    </>
  );
}

/** A session in the queue that's gone since: archived here (then undone
 * from the toast it isn't) or elsewhere. */
function Gone({ id, onNext, onBack }: { id: string; onNext: () => void; onBack?: () => void }) {
  const { tree } = useLive();
  const archived = tree?.archived.find((a) => a.id === id);
  const [busy, setBusy] = useState(false);
  const restore = async () => {
    setBusy(true);
    await api(apiPath`/api/agents/${id}/unarchive`, { method: "POST" }).catch((e) => showToast(`Couldn't restore it: ${errorText(e)}`, { error: true }));
    setBusy(false);
  };
  return (
    <main className="mx-auto max-w-2xl space-y-4 px-4 py-12 text-center">
      <p className="text-muted">{archived ? `“${archived.name}” is archived.` : "This session is gone."}</p>
      <div className="flex justify-center gap-2">
        {onBack && (
          <Button kind="quiet" onClick={onBack}>
            Back
          </Button>
        )}
        {archived && (
          <Button kind="quiet" onClick={restore} disabled={busy}>
            Restore
          </Button>
        )}
        <Button onClick={onNext}>Next</Button>
      </div>
    </main>
  );
}

function Big({ children, onClick, disabled, hint, primary }: { children: ReactNode; onClick: () => void; disabled?: boolean; hint: string; primary?: boolean }) {
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      className={`flex h-12 items-center justify-center gap-2 rounded-xl text-sm font-semibold disabled:opacity-40 ${primary ? "bg-accent text-white active:opacity-80 dark:text-bg" : "bg-surface-2 active:bg-line"}`}
    >
      {children}
      <Kbd>{hint}</Kbd>
    </button>
  );
}

function Small({ children, onClick, disabled, hint }: { children: ReactNode; onClick?: () => void; disabled?: boolean; hint: string }) {
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      className="flex h-10 flex-1 items-center justify-center gap-1.5 rounded-lg bg-surface-2 text-xs font-medium active:bg-line disabled:opacity-40"
    >
      {children}
      <Kbd>{hint}</Kbd>
    </button>
  );
}

/** A key hint, on screens big enough to have a keyboard. */
function Kbd({ children }: { children: string }) {
  return <kbd className="hidden rounded border border-line px-1 font-mono text-[0.65rem] font-normal opacity-60 md:inline">{children}</kbd>;
}
