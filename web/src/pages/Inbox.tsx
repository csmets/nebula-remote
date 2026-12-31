import { useEffect, useState } from "react";
import { Link } from "react-router";
import { ago, etaOf, inBackground, machineById, placeOf, type Agent, type Tree } from "../api";
import { BackgroundNote, BellIcon, Button, GearLink, Header, IssuesLink, KitchenLink, MapLink, NotesLink, ProjectsLink, PullRequestsLink, StatusDot, statusLook, useNow } from "../components/ui";
import { DoneSection } from "../outcome/OutcomeCard";
import { DecisionsLink } from "../decisions/Decisions";
import { enablePush, pushState, type PushState } from "../push";
import { machineOutline } from "../map/colors";
import { MachineIcon } from "../map/parts";
import { useLive } from "../tree";
import { TidyLink } from "../tidy/Tidy";

export function Inbox() {
  const { tree } = useLive();
  const now = useNow();
  if (!tree) return <Header title={<Title />} right={<HeaderLinks />} />;

  const byRecent = (a: Agent, b: Agent) => b.status_changed_at - a.status_changed_at;
  const needs = tree.agents.filter((a) => a.status === "needs_feedback").sort(byRecent);
  const done = tree.agents.filter((a) => a.status === "finished" && a.unseen).sort(byRecent);
  const working = tree.agents.filter((a) => a.status === "running").sort(byRecent);
  const background = tree.agents.filter((a) => inBackground(a) && !done.includes(a)).sort(byRecent);
  const rest = tree.agents.filter((a) => ![needs, done, working, background].some((list) => list.includes(a)));

  return (
    <>
      <Header title={<Title />} right={<HeaderLinks />} />
      <main className="mx-auto max-w-2xl space-y-6 px-4 py-4 pb-28">
        <PushBanner />
        {needs.length + done.length + working.length + background.length === 0 && (
          <p className="py-8 text-center text-sm text-muted">Nothing needs you. Everything is idle.</p>
        )}
        <Section title="Needs you" agents={needs} tree={tree} now={now} />
        <DoneSection agents={done} tree={tree} now={now} />
        <Section title="Working" agents={working} tree={tree} now={now} />
        <Section title="In background" agents={background} tree={tree} now={now} />
        <Idle agents={rest} tree={tree} now={now} />
      </main>
      <Link
        to="/new"
        aria-label="New session"
        className="fixed right-5 grid size-14 place-items-center rounded-full bg-accent text-white shadow-lg active:opacity-80 dark:text-bg"
        style={{ bottom: "calc(1.25rem + env(safe-area-inset-bottom))" }}
      >
        <svg viewBox="0 0 24 24" className="size-6" fill="none" stroke="currentColor" strokeWidth="2.4">
          <path d="M12 5v14M5 12h14" strokeLinecap="round" />
        </svg>
      </Link>
    </>
  );
}

function HeaderLinks() {
  return (
    <div className="flex">
      <DecisionsLink />
      <MapLink />
      {/* A phone has no room for it here: it's in the map's menu. */}
      <KitchenLink className="hidden sm:grid" />
      <NotesLink />
      <IssuesLink />
      <PullRequestsLink />
      <ProjectsLink />
      <GearLink />
    </div>
  );
}

function Title() {
  return <span className="text-lg font-semibold tracking-tight">nebula</span>;
}

function Section({ title, agents, tree, now }: { title: string; agents: Agent[]; tree: Tree; now: number }) {
  if (agents.length === 0) return null;
  return (
    <section>
      <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">
        {title} <span className="font-normal">{agents.length}</span>
      </h2>
      <div className="space-y-2">
        {agents.map((a) => (
          <SessionCard key={a.id} agent={a} tree={tree} now={now} />
        ))}
      </div>
    </section>
  );
}

/** `framed`: it's inside something outlined in its machine's color already. */
function SessionCard({ agent, tree, now, framed }: { agent: Agent; tree: Tree; now: number; framed?: boolean }) {
  const { project, machine, branch, isMain, muted } = placeOf(tree, agent);
  const eta = etaOf(agent, now);
  return (
    <Link
      to={`/s/${agent.id}`}
      className={`block rounded-xl border border-l-4 border-line bg-surface p-3 active:bg-surface-2 ${statusLook(agent).edge} ${
        agent.status === "running" ? "work-sweep" : inBackground(agent) ? "work-sweep work-green" : ""
      }`}
      style={framed ? undefined : machineOutline(machine)}
    >
      <div className="flex items-center gap-2">
        <StatusDot agent={agent} />
        <span className="truncate font-medium">{agent.name}</span>
        <span className="ml-auto" />
        <BackgroundNote agent={agent} />
        {eta ? (
          <span className={`shrink-0 text-xs ${eta.over ? "text-amber" : "text-muted"}`}>{eta.text}</span>
        ) : (
          <span className="shrink-0 text-xs text-muted">{ago(agent.status_changed_at, now)}</span>
        )}
      </div>
      <div className="mt-1 flex items-center gap-1 text-xs text-muted">
        <span className="truncate">
          {project}
          {!isMain && <span className="font-mono"> · {branch}</span>}
        </span>
        {muted && <BellIcon off className="size-3.5 shrink-0" />}
      </div>
      {agent.last_prompt && <div className="mt-1.5 line-clamp-2 text-sm text-muted">{agent.last_prompt}</div>}
    </Link>
  );
}

/** Everything quiet, folded by project. */
function Idle({ agents, tree, now }: { agents: Agent[]; tree: Tree; now: number }) {
  if (agents.length === 0) return null;
  const groups = tree.projects
    .map((p) => ({ project: p, machine: machineById(tree, p.machine), agents: agents.filter((a) => placeOf(tree, a).projectId === p.id) }))
    .filter((g) => g.agents.length > 0);
  return (
    <section>
      <h2 className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">
        Idle <span className="font-normal">{agents.length}</span>
        <TidyLink />
      </h2>
      <div className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
        {groups.map(({ project, machine, agents }) => (
          <details key={project.id} className="group" style={machine?.color ? { boxShadow: `inset 0 0 0 2px ${machine.color}` } : undefined}>
            <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-3 active:bg-surface-2">
              <svg viewBox="0 0 24 24" className="size-4 text-muted transition group-open:rotate-90" fill="none" stroke="currentColor" strokeWidth="2">
                <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
              </svg>
              <span className="font-medium">{project.name}</span>
              {machine && (
                <span className="flex min-w-0 items-center gap-1 text-xs text-muted">
                  <MachineIcon className="size-3.5 shrink-0" color={machine.color} />
                  <span className="truncate">on {machine.name}</span>
                </span>
              )}
              <span className="ml-auto text-xs text-muted">{agents.length}</span>
            </summary>
            <div className="space-y-2 px-3 pb-3">
              {agents
                .sort((a, b) => b.status_changed_at - a.status_changed_at)
                .map((a) => (
                  <SessionCard key={a.id} agent={a} tree={tree} now={now} framed />
                ))}
            </div>
          </details>
        ))}
      </div>
    </section>
  );
}

function PushBanner() {
  const [state, setState] = useState<PushState | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    pushState().then(setState);
  }, []);
  if (state === null || state === "on" || state === "unsupported") return null;

  const turnOn = async () => {
    setError(null);
    try {
      await enablePush();
      setState("on");
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
      setState(await pushState());
    }
  };

  return (
    <div className="rounded-xl border border-accent/40 bg-accent/10 p-4 text-sm">
      {state === "off" && (
        <div className="flex items-center gap-3">
          <p className="flex-1">Get a notification when a session needs you or finishes.</p>
          <Button onClick={turnOn}>Turn on</Button>
        </div>
      )}
      {state === "untrusted" && (
        <p>
          Notifications need this phone to trust your PC's certificate.{" "}
          <Link to="/settings" className="font-medium text-accent underline">
            Set it up
          </Link>
        </p>
      )}
      {state === "blocked" && (
        <p>Notifications are blocked. In Chrome, tap the icon left of the address, then Permissions → Notifications → Allow.</p>
      )}
      {error && <p className="mt-2 text-red">{error}</p>}
    </div>
  );
}
