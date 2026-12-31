import { useState } from "react";
import type { Post, Team } from "./cards";
import { Dot, GroupIcon, orchestratorState } from "./parts";
import { heatOf } from "./model";
import { wide } from "./nav";
import { useHover } from "./Rail";
import { SentIcon } from "./SessionRow";
import { stateOf, type Row } from "./rows";

/** Where some workers are: "Sent to macbook", or on the leader's machine. */
function PostName({ post }: { post: Post }) {
  return (
    <span className={`flex min-w-0 items-center gap-1.5 ${post.sent ? "text-text" : "text-muted"}`}>
      {post.sent && <SentIcon />}
      <span className="truncate">{post.machine?.name ?? "This machine"}</span>
    </span>
  );
}

/** How a team's leader is doing: "Orchestrator working on macbook". */
function leaderLine({ group, leader, machine }: Team) {
  const at = machine ? ` on ${machine.name}` : "";
  if (group?.lead) return leader ? `Led by ${leader.name}${at}` : `No leader${at}`;
  return `Orchestrator ${orchestratorState(leader).text}${at}`;
}

/** An orchestrator above the projects: how it's doing, and its workers by
 * machine, closer together where there's little room. Its lines start here. */
export function TeamChip({
  team,
  selected,
  lit,
  onOpen,
  onHover,
}: {
  team: Team;
  selected: boolean;
  lit: boolean;
  onOpen: () => void;
  onHover: (teamId: string | null) => void;
}) {
  const state = orchestratorState(team.leader);
  const needs = team.leader !== null && heatOf(team.leader) === "needs";
  return (
    <button
      data-team={team.id}
      onClick={onOpen}
      {...useHover(team.id, onHover)}
      aria-current={selected || undefined}
      className={`flex w-full min-w-0 flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border bg-surface px-3 py-2.5 text-left hover:bg-surface-2 @min-[560px]:max-w-[440px] @min-[560px]:flex-col @min-[560px]:items-start ${
        needs ? "border-red/60" : "border-line"
      } ${selected ? "ring-2 ring-accent" : ""} ${team.machine && !team.machine.online ? "opacity-55" : ""}`}
      style={lit && !needs ? { borderColor: team.color } : undefined}
    >
      <span className="flex min-w-0 flex-1 items-center gap-2 @min-[560px]:w-full @min-[560px]:flex-none">
        <span style={{ color: team.color }}>
          <GroupIcon className="size-[17px]" />
        </span>
        <span className="min-w-0 flex-1 truncate text-sm font-semibold">{team.name}</span>
      </span>
      <span className="flex shrink-0 items-center gap-2 text-xs text-muted @min-[560px]:w-full">
        {team.leader ? <Dot agent={team.leader} /> : <span className="size-2.5 shrink-0 rounded-full border-2 border-muted/45" />}
        <span className={`hidden truncate @min-[560px]:inline ${needs ? "text-red" : ""}`}>{leaderLine(team)}</span>
        <span className={`@min-[560px]:hidden ${state.className}`}>
          {state.text}
          {team.machine && <span className="text-muted"> on {team.machine.name}</span>}
        </span>
      </span>
      <span className={`min-h-[18px] w-full flex-wrap items-center gap-x-3.5 gap-y-1 text-xs ${team.workers.length > 0 ? "flex" : "hidden @min-[560px]:flex"}`}>
        {team.posts.map((post) => (
          <span key={post.machine?.id ?? ""} className="flex max-w-full items-center gap-2" title={post.sent ? `Sent to ${post.machine?.name ?? "this machine"}` : undefined}>
            <PostName post={post} />
            <span className="flex shrink-0 items-center gap-1.5">
              {post.rows.slice(0, 6).map((r) => (
                <Dot key={r.agent.id} agent={r.agent} />
              ))}
              {post.rows.length > 6 && <span className="text-muted">+{post.rows.length - 6}</span>}
            </span>
          </span>
        ))}
        {team.workers.length === 0 && <span className="text-muted">{team.group ? "No workers yet" : "Coordinates every project"}</span>}
      </span>
    </button>
  );
}

/** In the panel: who a session works with. Every worker by machine, each a
 * tap away; on a session's own panel, under the task's name. */
export function TeamBlock({
  team,
  current,
  now,
  onOpen,
  onOpenTeam,
}: {
  team: Team;
  /** The session the panel is on. */
  current?: string;
  now: number;
  onOpen: (agentId: string) => void;
  /** To the task's own panel; left out when this is it. */
  onOpenTeam?: () => void;
}) {
  // On a phone the chat needs the room.
  const [open, setOpen] = useState(wide);
  if (team.workers.length === 0) return null;
  const finished = (r: Row) => r.heat === "done" || (r.heat === "idle" && r.agent.status === "finished");
  return (
    <section className="shrink-0 border-b border-line bg-surface-2/60 px-3 py-1.5" aria-label={`${team.name}: workers`}>
      <div className="flex items-center gap-2 pl-1">
        <span style={{ color: team.color }}>
          <GroupIcon className="size-[17px]" />
        </span>
        {onOpenTeam ? (
          <button onClick={onOpenTeam} title={leaderLine(team)} className="min-h-10 min-w-0 truncate text-sm font-semibold hover:underline lg:min-h-0">
            {team.name}
          </button>
        ) : (
          <span className="min-w-0 truncate text-sm font-semibold">Workers</span>
        )}
        <button
          onClick={() => setOpen(!open)}
          aria-expanded={open}
          className="ml-auto flex min-h-10 shrink-0 items-center gap-1.5 rounded-lg px-1.5 text-xs text-muted hover:bg-line/60 lg:min-h-7"
        >
          {team.workers.filter(finished).length} of {team.workers.length} finished
          <svg viewBox="0 0 24 24" className={`size-3.5 transition-transform ${open ? "rotate-90" : ""}`} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
            <path d="M9 6l6 6-6 6" />
          </svg>
        </button>
      </div>
      {open && (
        <div className="max-h-[26vh] overflow-y-auto pb-1">
          {team.posts.map((post) => (
            <div key={post.machine?.id ?? ""} className="mt-1 ml-3 border-l-2 pl-2" style={{ borderColor: team.color }}>
              <div className="flex items-center gap-1.5 px-2 py-1 text-xs font-medium">
                {post.sent ? (
                  <>
                    <SentIcon /> Sent to {post.machine?.name ?? "this machine"}
                  </>
                ) : (
                  <span className="text-muted">On {post.machine?.name ?? "this machine"}</span>
                )}
                {post.machine && !post.machine.online && <span className="font-normal text-amber">can't be reached</span>}
              </div>
              {post.rows.map((r) => {
                const state = stateOf(r.agent, now);
                const here = r.agent.id === current;
                return (
                  <button
                    key={r.agent.id}
                    onClick={() => onOpen(r.agent.id)}
                    aria-current={here || undefined}
                    className={`flex min-h-11 w-full items-center gap-2.5 rounded-lg px-2 py-1 text-left text-[13px] lg:min-h-0 ${here ? "bg-surface font-medium" : "hover:bg-line/60"}`}
                  >
                    <Dot agent={r.agent} />
                    <span className="min-w-0 flex-1 truncate">{r.agent.name}</span>
                    <span className={`shrink-0 text-xs font-normal ${state.className}`} title={state.title}>
                      {r.heat === "idle" && finished(r) ? "Finished" : state.text}
                    </span>
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
