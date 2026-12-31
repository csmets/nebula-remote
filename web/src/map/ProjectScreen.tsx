import type { ReactNode } from "react";
import { machineById } from "../api";
import { BellIcon, RunBars } from "../components/ui";
import { OutcomeFacts } from "../outcome/OutcomeCard";
import { useOutcome } from "../outcome/outcome";
import { OverlapBadge } from "../overlaps/Overlaps";
import type { ProjectCard, Spare } from "./cards";
import { ColorDot } from "./colors";
import { LabelEditor } from "./Filter";
import { Counts, type Hands } from "./Overview";
import { Dot, DotsIcon, HEAT_LOOK, MachineChip, menuOn, menuUnder, PlusIcon, type ProjectTab } from "./parts";
import { useHover } from "./Rail";
import { branchName, stateOf, type Row } from "./rows";
import { SpareRow, Whereabouts } from "./SessionRow";

/** What its panel holds besides its sessions. */
const TABS: [ProjectTab, string][] = [
  ["branches", "Branches"],
  ["notes", "Notes"],
  ["rules", "Rules"],
  ["issues", "Issues"],
  ["reviews", "Reviews"],
];

/** One project filling the map: its sessions up close, then the quiet ones,
 * and the way to everything else about it. */
export function ProjectScreen({
  hands,
  card,
  cards,
  labels,
  knownLabels,
  onLabels,
}: {
  hands: Hands;
  card: ProjectCard;
  /** The projects to hop to: the ones with something going on. */
  cards: ProjectCard[];
  /** Its labels, once loaded. */
  labels: string[] | null;
  knownLabels: string[];
  onLabels: (labels: string[]) => void;
}) {
  const { tree, now, selection, onSelect, onNew, onMenu, onOverlap, onOpen } = hands;
  const active = card.rows.filter((r) => r.heat !== "idle");
  const quiet = card.rows.filter((r) => r.heat === "idle").sort((a, b) => b.agent.status_changed_at - a.agent.status_changed_at);
  const selected = selection?.kind === "agent" ? selection.id : null;
  const tab = selection?.kind === "project" && card.projects.some((p) => p.id === selection.id) ? selection.tab : undefined;
  const running = card.spares.filter((s) => s.app);
  const bare = card.spares.filter((s) => !s.app);
  const branch = (s: Spare) => (
    <SpareRow
      key={s.worktree.id}
      spare={s}
      selected={selection?.kind === "worktree" && selection.id === s.worktree.id}
      onOpen={(id) => onSelect({ kind: "worktree", id })}
      onNew={(id) => onNew({ worktree: id })}
      onMenu={onMenu}
      onOverlap={onOverlap}
    />
  );
  const machines = card.projects.flatMap((p) => machineById(tree, p.machine) ?? []);
  return (
    <div>
      {cards.length > 1 && (
        <nav aria-label="Other projects" className="-mx-4 mb-5 flex gap-1.5 overflow-x-auto px-4 [scrollbar-width:none] lg:mx-0 lg:flex-wrap lg:px-0">
          {cards.map((c) => (
            <button
              key={c.id}
              onClick={() => onSelect({ kind: "project", id: c.id })}
              aria-current={c.id === card.id || undefined}
              className={`flex h-10 shrink-0 items-center gap-2 rounded-lg border px-3 text-[13px] font-medium hover:bg-surface-2 lg:h-[30px] ${c.id === card.id ? "border-accent bg-accent/15 text-accent" : "border-line"}`}
            >
              {c.name}
              <span className="flex gap-1">
                {(["needs", "running", "done", "background"] as const)
                  .filter((h) => c.counts[h] > 0)
                  .map((h) => (
                    <span key={h} title={`${c.counts[h]} ${HEAT_LOOK[h].label}`} className={`size-2 rounded-full ${HEAT_LOOK[h].dot}`} />
                  ))}
              </span>
            </button>
          ))}
        </nav>
      )}
      <header className="mb-3 flex flex-wrap items-center gap-x-4 gap-y-2">
        <h1 className="min-w-0 truncate text-2xl font-semibold tracking-tight lg:text-[28px]">{card.name}</h1>
        {card.projects.every((p) => p.muted) && (
          <span title="Its notifications are muted">
            <BellIcon off className="size-4 text-muted" />
          </span>
        )}
        {machines.map((m) => (
          <MachineChip key={m.id} machine={m} />
        ))}
        <Counts card={card} now={now} />
        {quiet.length > 0 && <span className="text-sm text-muted">{quiet.length} quiet</span>}
        <span className="flex items-center gap-1.5 lg:ml-auto">
          <button
            onClick={() => onNew({ project: card.project.id })}
            className="flex h-10 items-center gap-1.5 rounded-lg border border-line bg-surface px-3 text-sm font-medium hover:bg-surface-2 lg:h-9"
          >
            <PlusIcon className="size-3.5" /> New session
          </button>
          <button
            onClick={menuUnder(onMenu, "project", card.project.id)}
            title={`Actions for ${card.name}`}
            aria-label={`Actions for ${card.name}`}
            aria-haspopup="menu"
            className="grid size-10 place-items-center rounded-lg border border-line bg-surface text-muted hover:bg-surface-2 hover:text-text lg:size-9"
          >
            <DotsIcon className="size-4" />
          </button>
        </span>
      </header>
      <nav aria-label={`More about ${card.name}`} className="-mx-1 mb-3 flex flex-wrap gap-0.5">
        {TABS.map(([t, label]) => (
          <button
            key={t}
            onClick={() => onSelect({ kind: "project", id: card.project.id, tab: t })}
            aria-pressed={tab === t}
            className={`h-10 rounded-lg px-2.5 text-sm font-medium lg:h-8 ${tab === t ? "bg-surface-2" : "text-accent hover:bg-surface-2"}`}
          >
            {label}
          </button>
        ))}
      </nav>
      <div className="-mx-4 mb-3 max-w-xl">{labels && <LabelEditor labels={labels} known={knownLabels} onChange={onLabels} />}</div>

      <div className="flex max-w-[1180px] flex-col gap-2.5">
        {active.map((r) => (
          <SessionCard key={r.agent.id} row={r} hands={hands} selected={r.agent.id === selected} />
        ))}
        {running.length > 0 && <div>{running.map(branch)}</div>}
        {card.rows.length === 0 && <p className="text-sm text-muted">No sessions here yet.</p>}
        {card.rows.length > 0 && active.length === 0 && <p className="text-sm text-muted">Nothing going on here right now.</p>}
      </div>
      {quiet.length > 0 && (
        <section className="mt-6 max-w-[1180px]" aria-label="Quiet sessions">
          <h2 className="mb-1 text-[15px] font-semibold">Quiet</h2>
          <ul className="divide-y divide-line">
            {quiet.map((r) => (
              <li key={r.agent.id} className={r.machine && !r.machine.online ? "opacity-55" : ""}>
                <button
                  onClick={() => onOpen(r.agent.id)}
                  onContextMenu={menuOn(onMenu, "agent", r.agent.id)}
                  aria-current={r.agent.id === selected || undefined}
                  className={`flex w-full flex-wrap items-baseline gap-x-4 gap-y-0.5 rounded-lg px-2 py-2.5 text-left hover:bg-surface-2 ${r.agent.id === selected ? "bg-surface-2 ring-2 ring-accent" : ""}`}
                >
                  <span className="min-w-0 basis-full truncate text-sm font-medium @2xl:flex-1 @2xl:basis-0">{r.agent.name}</span>
                  <span className="flex min-w-0 flex-1 items-center gap-1.5 text-xs text-muted">
                    <ColorDot color={r.worktree.color} className="size-2" />
                    <span className="truncate font-mono">{branchName(r.worktree)}</span>
                    <Whereabouts machine={r.machine} sent={r.sent} />
                  </span>
                  <span className="w-12 shrink-0 text-right text-xs text-muted">{stateOf(r.agent, now).text}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {bare.length > 0 && (
        <section className="mt-6 max-w-[1180px]" aria-label="Branches without a session">
          <h2 className="mb-1 text-[15px] font-semibold">Branches without a session</h2>
          {bare.map(branch)}
        </section>
      )}
    </div>
  );
}

/** A session up close: what it's on or what it did, its branch, where it
 * runs and what for. */
function SessionCard({ row, hands, selected }: { row: Row; hands: Hands; selected: boolean }) {
  const { agent, worktree, machine, sent, team, leads, app, shared, sharedWithBranches } = row;
  const { now, hover, onSelect, onOpen, onMenu, onOverlap, onHover } = hands;
  const state = stateOf(agent, now);
  const place = machine?.name ?? "this machine";
  return (
    <article
      {...useHover(agent.id, onHover)}
      onContextMenu={menuOn(onMenu, "agent", agent.id)}
      className={`flex flex-wrap gap-x-6 gap-y-3 rounded-xl border bg-surface px-4 py-3.5 ${row.heat === "needs" ? "border-red/60" : hover === agent.id ? "border-muted/50" : "border-line"} ${
        machine && !machine.online ? "opacity-55" : ""
      } ${selected ? "ring-2 ring-accent" : ""}`}
    >
      <div className="flex min-w-0 flex-[999_1_340px] gap-3">
        <span className="mt-[7px] flex">
          <Dot agent={agent} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-x-2.5">
            <h2 className="min-w-0 text-[15px] font-semibold">
              <button onClick={() => onOpen(agent.id)} className="text-left break-words hover:underline">
                {agent.name}
              </button>
            </h2>
            <span className={`text-[13px] ${state.className}`} title={state.title}>
              {state.text}
            </span>
          </div>
          <div className="mt-1 max-w-[62ch]">
            {row.heat === "done" ? <Did row={row} /> : agent.last_prompt && <p className="line-clamp-3 text-sm text-muted">{agent.last_prompt}</p>}
          </div>
        </div>
      </div>
      <dl className="grid flex-[1_1_300px] grid-cols-[62px_minmax(0,1fr)] content-start gap-x-2 gap-y-1 text-[13px]">
        <Fact name="Branch">
          <button onClick={() => onSelect({ kind: "worktree", id: worktree.id })} className="flex max-w-full items-center gap-1.5 text-left font-mono text-xs hover:underline">
            <ColorDot color={worktree.color} className="size-2" />
            <span className="min-w-0 [overflow-wrap:anywhere]">{worktree.is_main ? `root (${worktree.branch})` : worktree.branch}</span>
          </button>
          {shared > 0 && <OverlapBadge files={shared} withBranches={sharedWithBranches} onOpen={(x, y) => onOverlap(worktree.id, x, y)} />}
        </Fact>
        <Fact name="Where">{sent ? `Sent to ${place}` : `On ${place}`}</Fact>
        {(team || agent.led_by) && (
          <Fact name="Task">
            {team ? (
              <button onClick={() => onSelect({ kind: "group", id: team.id })} className="flex max-w-full items-center gap-1.5 text-left hover:underline">
                <span className="size-2 shrink-0 rounded-xs" style={{ background: (team.kind === "task" && team.color) || "var(--accent)" }} />
                <span className="min-w-0 truncate">{leads ? `Leads ${team.name}` : team.name}</span>
              </button>
            ) : (
              `${agent.led_by!.task}, on ${agent.led_by!.machine}`
            )}
          </Fact>
        )}
        {app && (
          <Fact name="App">
            <span className="flex min-w-0 items-center gap-1.5 text-green">
              <RunBars className="size-3" />
              <span className="truncate font-mono text-xs">{app.run_command}</span>
            </span>
          </Fact>
        )}
      </dl>
    </article>
  );
}

/** What a finished session did, as the inbox shows it. */
function Did({ row }: { row: Row }) {
  const { outcome, error } = useOutcome(row.agent);
  return <OutcomeFacts outcome={outcome} error={error} fallback={row.agent.last_prompt} />;
}

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-muted">{name}</dt>
      <dd className="flex min-w-0 flex-wrap items-center gap-2">{children}</dd>
    </>
  );
}
