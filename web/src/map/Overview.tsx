import { useMemo, useRef } from "react";
import { ago, type Tree } from "../api";
import { BellIcon, HourglassIcon, RunBars } from "../components/ui";
import { buildSections, isQuiet, linkedTo, type ProjectCard, type Team } from "./cards";
import { machineOutline } from "./colors";
import { Links } from "./Links";
import { busyTitle, DotsIcon, HEAT_LOOK, longRunning, MachineChip, menuOn, menuUnder, PlusIcon, type OpenMenu, type OpenOverlap, type Place, type Selection } from "./parts";
import { SessionRow, SpareRow } from "./SessionRow";
import { TeamChip } from "./Team";

/** What the map's views are given to draw with. */
export interface Hands {
  tree: Tree;
  now: number;
  selection: Selection;
  /** The session pointed at, on the map or in the left list. */
  hover: string | null;
  onSelect: (sel: Selection) => void;
  /** Opens a session, or an orchestrator, in the panel. */
  onOpen: (agentId: string) => void;
  /** Opens a task's or group's own panel. */
  onOpenTeam: (teamId: string) => void;
  onNew: (place: Place & { task?: string }) => void;
  onMenu: OpenMenu;
  onOverlap: OpenOverlap;
  onHover: (agentId: string | null) => void;
}

const heading = "text-lg font-semibold tracking-tight";

/** Everything at a glance: the orchestrators, then the projects with
 * something going on, then the quiet ones. */
export function Overview({
  hands,
  cards,
  teams,
  team,
  everyCard,
  onLeaveTeam,
  searching,
  linksOn,
  onLinksOn,
  focus,
  onHoverTeam,
  unfolded,
  onUnfold,
}: {
  hands: Hands;
  /** The projects that pass the filter, or the search. */
  cards: ProjectCard[];
  teams: Team[];
  /** The orchestrator picked: only what's linked to it shows, whatever the
   * filter leaves off. */
  team: Team | null;
  /** Every project, for that. */
  everyCard: ProjectCard[];
  onLeaveTeam: () => void;
  /** The cards hold search results: every session in them shows. */
  searching: boolean;
  /** Every team's lines, not only the one in focus. */
  linksOn: boolean;
  onLinksOn: (on: boolean) => void;
  /** The team pointed at, else the selected session's. */
  focus: string | null;
  onHoverTeam: (teamId: string | null) => void;
  unfolded: Set<string>;
  onUnfold: (cardId: string) => void;
}) {
  const { tree, selection, onSelect, onOpen } = hands;
  const root = useRef<HTMLDivElement>(null);
  const sections = useMemo(() => buildSections(tree, cards), [tree, cards]);
  const selected = selection?.kind === "agent" ? selection.id : null;
  // What's selected stays on its card, though it's quiet.
  const small = (c: ProjectCard) => !searching && isQuiet(c) && !c.rows.some((r) => r.agent.id === selected);
  const drawn = team ? [team] : linksOn ? teams : teams.filter((t) => t.id === focus);
  const quiet = sections.filter((s) => !s.group).flatMap((s) => s.cards.filter(small));
  const linked = teams.some((t) => t.workers.length > 0);
  return (
    <div ref={root} className="relative isolate">
      <Links root={root} teams={drawn} />
      {teams.length > 0 && (
        <section data-strip className="mb-8" aria-label="Orchestrators">
          <div className="mb-2.5 flex min-h-7 items-center gap-3">
            <h2 className={heading}>Orchestrators</h2>
            {linked && !team && (
              <button
                onClick={() => onLinksOn(!linksOn)}
                aria-pressed={linksOn}
                className={`min-h-9 rounded-lg border border-line px-2.5 text-[13px] hover:bg-surface-2 lg:min-h-0 lg:py-0.5 ${linksOn ? "bg-surface-2" : "text-muted"}`}
              >
                {linksOn ? "Hide links" : "Show all links"}
              </button>
            )}
          </div>
          <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,300px),1fr))] gap-2 @min-[560px]:grid-cols-[repeat(auto-fill,minmax(220px,1fr))] @min-[560px]:gap-3">
            {teams.map((t) => (
              // Where there's little room, the one picked is all that stays.
              <div key={t.id} className={team && t.id !== team.id ? "hidden @min-[560px]:block" : "min-w-0"}>
                <TeamChip
                  team={t}
                  selected={t.group ? team?.id === t.id || (selection?.kind === "group" && selection.id === t.id) : selected === t.id}
                  lit={focus === t.id || team?.id === t.id}
                  onOpen={() => (t.group ? onSelect({ kind: "group", id: t.id }) : onOpen(t.id))}
                  onHover={onHoverTeam}
                />
              </div>
            ))}
          </div>
        </section>
      )}
      {team && <Linked hands={hands} team={team} cards={everyCard} onLeave={onLeaveTeam} unfolded={unfolded} onUnfold={onUnfold} />}
      <div className="flex flex-wrap items-start gap-x-8 gap-y-7">
        {(team ? [] : sections).map((s) => {
          const big = s.cards.filter((c) => !small(c));
          const rest = s.group ? s.cards.filter(small) : [];
          if (big.length === 0 && rest.length === 0) return null;
          const across = Math.min(Math.max(big.length, 1), 3);
          return (
            <section key={s.id} className="min-w-0 max-w-full" style={{ flex: `${Math.max(big.length, 1)} 1 ${across * 312 - 22}px` }} aria-label={s.title}>
              <div className="mb-2.5 flex min-h-7 items-center gap-3">
                <h2 className={`${heading} min-w-0 truncate`}>
                  {s.group ? (
                    <button onClick={() => onSelect({ kind: "group", id: s.group!.id })} className="max-w-full truncate hover:underline" title="Its orchestrator, projects and workers">
                      {s.title}
                    </button>
                  ) : (
                    s.title
                  )}
                </h2>
              </div>
              {big.length > 0 && (
                <div className={GRID}>
                  {big.map((c) => (
                    <Card key={c.id} hands={hands} card={c} searching={searching} open={unfolded.has(c.id)} onUnfold={() => onUnfold(c.id)} />
                  ))}
                </div>
              )}
              {rest.length > 0 && <Shelf cards={rest} hands={hands} className={big.length > 0 ? "mt-3" : ""} />}
            </section>
          );
        })}
      </div>
      {!team && quiet.length > 0 && (
        <section className="mt-7" aria-label="Quiet projects">
          <h2 className={`${heading} mb-2.5`}>Quiet projects</h2>
          <Shelf cards={quiet} hands={hands} />
        </section>
      )}
    </div>
  );
}

const GRID = "grid grid-cols-[repeat(auto-fill,minmax(min(100%,290px),1fr))] items-start gap-x-[22px] gap-y-4 @min-[1400px]:grid-cols-[repeat(auto-fill,minmax(400px,1fr))]";

/** An orchestrator's sessions, every one, on their projects' cards. */
function Linked({
  hands,
  team,
  cards,
  onLeave,
  unfolded,
  onUnfold,
}: {
  hands: Hands;
  team: Team;
  cards: ProjectCard[];
  onLeave: () => void;
  unfolded: Set<string>;
  onUnfold: (cardId: string) => void;
}) {
  const { linked, others } = linkedTo(cards, team);
  const n = team.workers.length;
  const open = hands.selection?.kind === "group" && hands.selection.id === team.id;
  const busy = others.filter((c) => !isQuiet(c));
  const quiet = others.filter(isQuiet);
  // Filled in, as an orchestrator's line can pass behind it.
  const button = "min-h-10 rounded-lg border border-line bg-bg px-3 text-[13px] font-medium hover:bg-surface-2 lg:min-h-8";
  return (
    <>
      <section aria-label={`Linked to ${team.name}`}>
        <div className="mb-3 flex flex-wrap items-center gap-x-3 gap-y-2">
          <h2 className={`${heading} min-w-0 truncate`}>{team.name}</h2>
          <span className="text-sm text-muted">{n === 0 ? "No linked sessions yet" : n === 1 ? "1 linked session" : `${n} linked sessions`}</span>
          <span className="flex gap-1.5">
            {!open && (
              <button onClick={() => hands.onOpenTeam(team.id)} className={button}>
                {team.group?.lead ? "Open the task" : "Open its chat"}
              </button>
            )}
            <button onClick={onLeave} className={button}>
              Show everything
            </button>
          </span>
        </div>
        {n === 0 && <p className="mb-4 text-sm text-muted">The sessions it starts show here.</p>}
        <div className={GRID}>
          {linked.map((c) => (
            <Card key={c.id} hands={hands} card={c} within={team.id} searching open={false} onUnfold={() => {}} />
          ))}
        </div>
      </section>
      {others.length > 0 && (
        <section className="mt-7" aria-label="Its other projects">
          <h2 className={`${heading} mb-2.5`}>{linked.length > 0 ? "Its other projects" : "Its projects"}</h2>
          {busy.length > 0 && (
            <div className={`${GRID} mb-3`}>
              {busy.map((c) => (
                <Card key={c.id} hands={hands} card={c} searching={false} open={unfolded.has(c.id)} onUnfold={() => onUnfold(c.id)} />
              ))}
            </div>
          )}
          {quiet.length > 0 && <Shelf cards={quiet} hands={hands} />}
        </section>
      )}
    </>
  );
}

/** Projects with nothing going on, by name: a tap opens one. */
function Shelf({ cards, hands, className = "" }: { cards: ProjectCard[]; hands: Hands; className?: string }) {
  return (
    <div className={`grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-2 lg:flex lg:flex-wrap ${className}`}>
      {cards.map((c) => (
        <button
          key={c.id}
          onClick={() => hands.onSelect({ kind: "project", id: c.id })}
          onContextMenu={menuOn(hands.onMenu, "project", c.id)}
          title={c.machine ? `${c.name} on ${c.machine.name}` : c.name}
          className={`flex min-w-0 flex-col rounded-lg border border-line px-3 py-2 text-left hover:bg-surface-2 lg:max-w-80 lg:flex-row lg:items-baseline lg:gap-2.5 ${c.machine && !c.machine.online ? "opacity-55" : ""}`}
          style={c.machine?.color ? { borderColor: c.machine.color } : undefined}
        >
          <span className="max-w-full truncate text-sm font-medium">{c.name}</span>
          <span className="max-w-full shrink-0 truncate text-xs text-muted">
            {c.machine && `${c.machine.name} · `}
            {c.last ? since(c.last, hands.now) : "no sessions"}
          </span>
        </button>
      ))}
    </div>
  );
}

/** Its sessions that want you, work, or just finished, as counts. */
export function Counts({ card, now }: { card: ProjectCard; now: number }) {
  const busy = longRunning(
    card.rows.map((r) => r.agent),
    now,
  );
  const apps = new Set([...card.rows.flatMap((r) => r.app?.id ?? []), ...card.spares.flatMap((s) => s.app?.id ?? [])]).size;
  return (
    <span className="flex shrink-0 items-center gap-2.5 text-[13px] font-semibold">
      {(["needs", "running", "done", "background"] as const)
        .filter((h) => card.counts[h] > 0)
        .map((h) => (
          <span key={h} className={`flex items-center gap-1 ${HEAT_LOOK[h].text}`} title={`${card.counts[h]} ${HEAT_LOOK[h].label}`}>
            <span className={`size-2 rounded-full ${HEAT_LOOK[h].dot}`} />
            {card.counts[h]}
            {h === "running" && busy > 0 && (
              <span className="flex items-center font-normal opacity-80" title={busyTitle(busy)}>
                <HourglassIcon className="size-3" />
                {busy}
              </span>
            )}
          </span>
        ))}
      {apps > 0 && (
        <span className="flex items-center gap-1 text-green" title={apps === 1 ? "1 app running" : `${apps} apps running`}>
          <RunBars className="size-3" />
          {apps > 1 && apps}
        </span>
      )}
    </span>
  );
}

function Card({
  hands,
  card,
  within,
  searching,
  open,
  onUnfold,
}: {
  hands: Hands;
  card: ProjectCard;
  /** The task or group all its sessions are part of. */
  within?: string;
  searching: boolean;
  open: boolean;
  onUnfold: () => void;
}) {
  const { now, selection, hover, onSelect, onOpen, onNew, onMenu, onOverlap, onHover } = hands;
  const selected = selection?.kind === "agent" ? selection.id : null;
  const worktree = selection?.kind === "worktree" ? selection.id : null;
  const shows = (quiet: boolean, id: string) => searching || open || !quiet || id === selected;
  const rows = card.rows.filter((r) => shows(r.heat === "idle", r.agent.id));
  const spares = card.spares.filter((s) => searching || open || s.app || s.worktree.id === worktree);
  const quiet = card.rows.filter((r) => r.heat === "idle");
  const bare = card.spares.filter((s) => !s.app);
  const says = [
    quiet.length > 0 && `${quiet.length} quiet, last used ${since(Math.max(...quiet.map((r) => r.agent.status_changed_at)), now)}`,
    bare.length > 0 && (bare.length === 1 ? "1 branch without a session" : `${bare.length} branches without a session`),
  ].filter(Boolean);
  const place = { project: card.project.id };
  return (
    <article
      data-card
      className={`min-w-0 rounded-xl border bg-surface ${card.counts.needs > 0 ? "border-red/60" : "border-line"}`}
      style={machineOutline(card.machine)}
      onContextMenu={menuOn(onMenu, "project", card.project.id)}
    >
      <header className="group flex items-center gap-2 py-1.5 pr-2 pl-3.5">
        <h3 className="flex max-w-[70%] min-w-0 items-center gap-1.5 text-[15px] font-semibold">
          <button onClick={() => onSelect({ kind: "project", id: card.id })} title={`Open ${card.name}`} className="min-h-10 min-w-0 truncate hover:underline lg:min-h-8">
            {card.name}
          </button>
          {card.projects.every((p) => p.muted) && (
            <span title="Its notifications are muted">
              <BellIcon off className="size-3.5 shrink-0 text-muted" />
            </span>
          )}
        </h3>
        {/* One line of them: the ones there's no room for wrap out of sight. */}
        <span className="flex h-5 min-w-0 flex-1 flex-wrap justify-end gap-x-1.5 gap-y-2 overflow-hidden" title={card.labels.length > 0 ? `Labels: ${card.labels.join(", ")}` : undefined}>
          {card.labels.map((l) => (
            <span key={l} className="max-w-full truncate rounded-full border border-line px-2 text-xs leading-[18px] text-muted">
              {l}
            </span>
          ))}
        </span>
        {card.machine && <MachineChip machine={card.machine} className="shrink-0" />}
        <Counts card={card} now={now} />
        <span className="-mr-0.5 flex shrink-0 items-center">
          <button
            onClick={menuUnder(onMenu, "project", card.project.id)}
            title={`Actions for ${card.name}`}
            aria-label={`Actions for ${card.name}`}
            aria-haspopup="menu"
            className="hidden size-7 place-items-center rounded-lg text-muted group-hover:grid hover:bg-surface-2 hover:text-text focus-visible:grid"
          >
            <DotsIcon className="size-4" />
          </button>
          <button
            onClick={() => onNew(place)}
            title={`New session in ${card.name}`}
            aria-label={`New session in ${card.name}`}
            className="grid size-10 place-items-center rounded-lg text-muted hover:bg-surface-2 hover:text-text lg:size-7"
          >
            <PlusIcon className="size-4" />
          </button>
        </span>
      </header>
      <div className="px-1.5 pb-1.5">
        {rows.map((r) => (
          <SessionRow
            key={r.agent.id}
            row={r}
            within={within}
            now={now}
            selected={r.agent.id === selected}
            lit={r.agent.id === hover}
            onOpen={onOpen}
            onMenu={onMenu}
            onOverlap={onOverlap}
            onHover={onHover}
          />
        ))}
        {spares.map((s) => (
          <SpareRow
            key={s.worktree.id}
            spare={s}
            selected={s.worktree.id === worktree}
            onOpen={(id) => onSelect({ kind: "worktree", id })}
            onNew={(id) => onNew({ worktree: id })}
            onMenu={onMenu}
            onOverlap={onOverlap}
          />
        ))}
        {!searching && says.length > 0 && (
          <button
            onClick={onUnfold}
            aria-expanded={open}
            className="flex min-h-11 w-full items-center gap-2.5 rounded-lg px-2 py-1.5 text-left text-[13px] text-muted hover:bg-surface-2 lg:min-h-0"
          >
            <svg viewBox="0 0 24 24" className={`-mx-0.5 size-3.5 shrink-0 transition-transform ${open ? "rotate-90" : ""}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
              <path d="M9 6l6 6-6 6" />
            </svg>
            <span className="min-w-0 truncate">{says.join(", ")}</span>
          </button>
        )}
        {rows.length === 0 && spares.length === 0 && says.length === 0 && <p className="px-2 py-1.5 text-[13px] text-muted">No sessions yet.</p>}
      </div>
    </article>
  );
}

/** "3h ago", or "just now". */
export function since(at: number, now: number) {
  const t = ago(at, now);
  return t === "now" ? "just now" : `${t} ago`;
}
