import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { ago, errorText, placeOf, type Agent, type Tree } from "../api";
import { Composer } from "../components/Composer";
import { BackgroundNote, BellIcon, StatusDot, statusLook } from "../components/ui";
import { machineOutline } from "../map/colors";
import { RulesFacts } from "../rules/Rules";
import { leftOpen, useOutcome, type CheckRun, type Outcome, type OutcomePr } from "./outcome";
import { archiveWithUndo, showToast } from "./toast";

/** The inbox's Done section: an outcome card per unread finish, and the way into triage. */
export function DoneSection({ agents, tree, now }: { agents: Agent[]; tree: Tree; now: number }) {
  const open = leftOpen(tree).length;
  if (agents.length === 0) {
    // Nothing new, but finished sessions you read and left open.
    if (open < 3) return null;
    return (
      <Link to="/triage?all=1" className="block rounded-xl border border-line bg-surface px-3 py-2.5 text-sm text-muted active:bg-surface-2">
        {open} finished sessions you've read are still open. <span className="font-medium text-accent">Triage them</span>
      </Link>
    );
  }
  return (
    <section>
      <div className="mb-2 flex items-baseline gap-2">
        <h2 className="text-xs font-semibold tracking-wide text-muted uppercase">
          Done <span className="font-normal">{agents.length}</span>
        </h2>
        <Link to="/triage" className="ml-auto text-xs font-medium text-accent">
          Triage {agents.length > 1 ? `all ${agents.length}` : "it"} →
        </Link>
      </div>
      <div className="space-y-2">
        {agents.map((a) => (
          <OutcomeCard key={a.id} agent={a} tree={tree} now={now} />
        ))}
      </div>
    </section>
  );
}

/** A finished session in the inbox: what it did, and what you'd do next. */
export function OutcomeCard({ agent, tree, now }: { agent: Agent; tree: Tree; now: number }) {
  const { project, machine, branch, isMain, muted } = placeOf(tree, agent);
  const { outcome, error } = useOutcome(agent);
  const [replying, setReplying] = useState(false);
  const composer = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (replying) composer.current?.querySelector("textarea")?.focus();
  }, [replying]);
  return (
    <div className={`rounded-xl border border-l-4 border-line bg-surface ${statusLook(agent).edge}`} style={machineOutline(machine)}>
      <Link to={`/s/${agent.id}`} className="block px-3 pt-3 active:bg-surface-2">
        <div className="flex items-center gap-2">
          <StatusDot agent={agent} />
          <span className="truncate font-medium">{agent.name}</span>
          <span className="ml-auto" />
          <BackgroundNote agent={agent} />
          <span className="shrink-0 text-xs text-muted">{ago(agent.status_changed_at, now)}</span>
        </div>
        <div className="mt-1 flex items-center gap-1 text-xs text-muted">
          <span className="truncate">
            {project}
            {!isMain && <span className="font-mono"> · {branch}</span>}
          </span>
          {muted && <BellIcon off className="size-3.5 shrink-0" />}
        </div>
      </Link>
      <div className="px-3 pt-2 pb-3">
        <OutcomeFacts outcome={outcome} error={error} fallback={agent.last_prompt} />
        {replying ? (
          <div ref={composer} className="mt-3 space-y-2">
            <Composer
              agent={agent}
              onSent={() => {
                setReplying(false);
                showToast("Sent");
              }}
            />
            <button onClick={() => setReplying(false)} className="text-xs font-medium text-muted">
              Cancel
            </button>
          </div>
        ) : (
          <div className="mt-3 flex flex-wrap gap-2">
            <ArchiveButton agent={agent} />
            <Action onClick={() => setReplying(true)}>Reply</Action>
            {outcome?.pr && <PrLink pr={outcome.pr} />}
            <Action to={`/s/${agent.id}/changes`}>Changes</Action>
          </div>
        )}
      </div>
    </div>
  );
}

/** The card in the map's session panel, over its chat: what it said is
 * right below, so the rest. */
export function OutcomeStrip({
  agent,
  onChanges,
  onArchived,
}: {
  agent: Agent;
  onChanges: () => void;
  onArchived: () => void;
}) {
  const { outcome, error } = useOutcome(agent);
  const [hidden, setHidden] = useState(false);
  if (agent.status !== "finished") return null;
  return (
    <div className="border-b border-line px-4 py-2.5">
      <div className="flex items-center gap-2">
        <button
          onClick={() => setHidden(!hidden)}
          aria-expanded={!hidden}
          className="flex items-center gap-1 text-xs font-semibold tracking-wide text-muted uppercase hover:text-text"
        >
          <svg viewBox="0 0 24 24" className={`size-3.5 transition-transform ${hidden ? "" : "rotate-90"}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
            <path d="M9 6l6 6-6 6" />
          </svg>
          Outcome
        </button>
        {hidden && outcome && <span className="min-w-0 truncate text-xs text-muted">{outcome.asks ?? outcome.digest}</span>}
        <div className="ml-auto flex shrink-0 gap-1.5">
          {outcome?.pr && <PrLink pr={outcome.pr} small />}
          <Action small onClick={onChanges}>
            Changes
          </Action>
          <ArchiveButton agent={agent} small onArchived={onArchived} />
        </div>
      </div>
      {!hidden && (
        <div className="mt-2">
          <OutcomeFacts outcome={outcome} error={error} hideSaid />
        </div>
      )}
    </div>
  );
}

/** Asks, said, PR, changed and checked: one row each, for what there is. */
export function OutcomeFacts({
  outcome,
  error,
  fallback,
  hideSaid,
  large,
}: {
  outcome: Outcome | null;
  error: string | null;
  /** Shown while the card loads, or when the session said nothing readable. */
  fallback?: string | null;
  hideSaid?: boolean;
  large?: boolean;
}) {
  if (!outcome) {
    return (
      <div className="space-y-1.5 text-sm text-muted">
        {fallback && !hideSaid && <p className="line-clamp-2">{fallback}</p>}
        <p className="text-xs">{error ? `Couldn't read what it did: ${error}` : "Reading what it did…"}</p>
      </div>
    );
  }
  const said = outcome.said ?? fallback;
  return (
    <dl className={`grid grid-cols-[4.25rem_1fr] gap-x-2 gap-y-1.5 ${large ? "text-[0.95rem]" : "text-sm"}`}>
      {outcome.asks && (
        <Row label="Asks" tone="text-red">
          <span className="font-medium text-red">{outcome.asks}</span>
        </Row>
      )}
      {said && !hideSaid && (
        <Row label="Said">
          <span className={large ? "" : "line-clamp-3"}>{said}</span>
        </Row>
      )}
      {(outcome.pr || outcome.pr_error) && (
        <Row label="PR">{outcome.pr ? <PrFacts pr={outcome.pr} /> : <span className="text-xs text-muted">{outcome.pr_error}</span>}</Row>
      )}
      <Row label="Changed">
        {outcome.changed ? <Changed outcome={outcome} /> : <span className="text-xs text-muted">{outcome.changed_error ?? "—"}</span>}
      </Row>
      {outcome.checks.length > 0 && (
        <Row label="Checked">
          <span className="flex flex-wrap items-center gap-1.5">
            {outcome.checks.map((c) => (
              <Check key={c.label} run={c} />
            ))}
            {outcome.checks_earlier && <span className="text-xs text-muted">in an earlier turn</span>}
          </span>
        </Row>
      )}
      {outcome.rules && (
        <Row label="Rules" tone={outcome.rules.state === "unchecked" || outcome.rules.results.some((r) => r.verdict === "fail") ? "text-red" : "text-muted"}>
          <RulesFacts rules={outcome.rules} large={large} />
        </Row>
      )}
    </dl>
  );
}

function Row({ label, tone = "text-muted", children }: { label: string; tone?: string; children: ReactNode }) {
  return (
    <>
      <dt className={`pt-px text-[0.7rem] font-semibold tracking-wide uppercase ${tone}`}>{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </>
  );
}

const PR_STATE: Record<OutcomePr["state"], string> = {
  open: "bg-green/15 text-green",
  draft: "bg-surface-2 text-muted",
  merged: "bg-accent/15 text-accent",
  closed: "bg-red/15 text-red",
};

function PrFacts({ pr }: { pr: OutcomePr }) {
  const { passed, failed, pending } = pr.checks;
  const live = pr.state === "open" || pr.state === "draft";
  return (
    <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
      <span className={`rounded-full px-2 py-0.5 font-semibold ${PR_STATE[pr.state]}`}>
        #{pr.number} {pr.state}
      </span>
      {live && failed > 0 && <span className="text-red">✗ {failed} failing</span>}
      {live && pending > 0 && <span className="text-amber">● {pending} running</span>}
      {live && failed === 0 && pending === 0 && passed > 0 && <span className="text-green">✓ checks pass</span>}
      {live && passed + failed + pending === 0 && <span className="text-muted">no CI</span>}
      {live && pr.mergeable === "CONFLICTING" && <span className="font-medium text-red">conflicts</span>}
      {live && pr.review === "APPROVED" && <span className="text-green">approved</span>}
      {live && pr.review === "CHANGES_REQUESTED" && <span className="text-red">changes requested</span>}
    </span>
  );
}

function Changed({ outcome }: { outcome: Outcome }) {
  const c = outcome.changed!;
  const parts: ReactNode[] = [];
  if (c.files > 0) {
    parts.push(
      <span key="files">
        {c.files} file{c.files === 1 ? "" : "s"} <span className="text-green">+{c.added}</span> <span className="text-red">−{c.removed}</span>
      </span>,
    );
  } else {
    parts.push(
      <span key="none" className="text-muted">
        {c.base === "HEAD" ? "no uncommitted changes" : `nothing against ${c.base}`}
      </span>,
    );
  }
  if (c.commits > 0) parts.push(<span key="commits">{c.commits} commit{c.commits === 1 ? "" : "s"}</span>);
  if (c.uncommitted > 0)
    parts.push(
      <span key="uncommitted" className="text-amber">
        {c.uncommitted} uncommitted
      </span>,
    );
  if (c.unpushed !== null && c.unpushed > 0)
    parts.push(
      <span key="unpushed" className="text-amber">
        {c.unpushed} unpushed
      </span>,
    );
  if (c.unpushed === null && c.commits > 0 && !outcome.pr)
    parts.push(
      <span key="local" className="text-amber">
        not pushed
      </span>,
    );
  return <span className="flex flex-wrap gap-x-2 text-xs leading-5">{parts}</span>;
}

const VERDICT: Record<CheckRun["verdict"], [string, string]> = {
  passed: ["✓", "bg-green/15 text-green"],
  failed: ["✗", "bg-red/15 text-red"],
  running: ["…", "bg-amber/15 text-amber"],
  unknown: ["?", "bg-surface-2 text-muted"],
};

function Check({ run }: { run: CheckRun }) {
  const [mark, look] = VERDICT[run.verdict];
  return (
    <span title={run.command} className={`rounded-md px-1.5 py-0.5 font-mono text-[0.7rem] ${look}`}>
      {run.label} {mark}
    </span>
  );
}

const action = "inline-flex items-center gap-1 rounded-lg bg-surface-2 font-medium hover:bg-line active:bg-line disabled:opacity-50";
const sizes = { normal: "h-8 px-3 text-xs", small: "h-7 px-2 text-xs" };

export function Action({ children, onClick, to, small }: { children: ReactNode; onClick?: () => void; to?: string; small?: boolean }) {
  const look = `${action} ${small ? sizes.small : sizes.normal}`;
  if (to)
    return (
      <Link to={to} className={look}>
        {children}
      </Link>
    );
  return (
    <button onClick={onClick} className={look}>
      {children}
    </button>
  );
}

export function PrLink({ pr, small, label }: { pr: OutcomePr; small?: boolean; label?: string }) {
  return (
    <a href={pr.url} target="_blank" rel="noreferrer" className={`${action} ${small ? sizes.small : sizes.normal}`}>
      {label ?? `Open PR #${pr.number}`}
      <svg viewBox="0 0 24 24" className="size-3" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
        <path d="M14 4h6v6M20 4l-9 9" />
      </svg>
    </a>
  );
}

/** Archive, with an undo. Not for a group's orchestrator, as on the map. */
export function ArchiveButton({ agent, small, onArchived }: { agent: Agent; small?: boolean; onArchived?: () => void }) {
  const [busy, setBusy] = useState(false);
  if (agent.role === "orchestrator") return null;
  const run = async () => {
    setBusy(true);
    try {
      await archiveWithUndo(agent);
      onArchived?.();
    } catch (e) {
      showToast(`Couldn't archive it: ${errorText(e)}`, { error: true });
      setBusy(false);
    }
  };
  return (
    <button onClick={run} disabled={busy} className={`${action} ${small ? sizes.small : sizes.normal}`}>
      {busy ? "Archiving…" : "Archive"}
    </button>
  );
}
