import type { Agent, Tree } from "../api";
import { heatOf } from "../map/model";

/** What the kitchen is up to. `lost`: it can't tell, which is never shown as
 * asleep. */
export type Mood = "cooking" | "waiting" | "asleep" | "lost";

export interface Orders {
  mood: Mood;
  /** On the stove: waiting on you first, then working, then what a finished
   * turn left running. */
  stove: Agent[];
  /** Finished, and not looked at yet. */
  served: Agent[];
  /** When anything last happened here; null with no sessions. */
  last: number | null;
}

/** `everywhere`: linked machines' sessions too, not only this computer's. One
 * that's out of reach is left out: what it was last doing says nothing now. */
export function ordersOf(tree: Tree, everywhere: boolean): Orders {
  const seen = new Set((tree.machines ?? []).filter((m) => m.online && m.connected).map((m) => m.id));
  const agents = tree.agents.filter((a) => !a.machine || (everywhere && seen.has(a.machine)));
  const oldest = (a: Agent, b: Agent) => startedAt(a) - startedAt(b) || a.id.localeCompare(b.id);
  const having = (heat: ReturnType<typeof heatOf>) => agents.filter((a) => heatOf(a) === heat).sort(oldest);
  const needs = having("needs");
  // Oldest first, so a pan stays on its burner while others come and go.
  const busy = [...having("running"), ...having("background")];
  return {
    mood: !tree.connected ? "lost" : busy.length > 0 ? "cooking" : needs.length > 0 ? "waiting" : "asleep",
    stove: [...needs, ...busy],
    served: having("done").reverse(),
    last: agents.length ? Math.max(...agents.map((a) => a.status_changed_at)) : null,
  };
}

/** When what it's doing now began. */
export function startedAt(a: Agent) {
  return a.status === "running" ? (a.prompt_at ?? a.status_changed_at) : a.status_changed_at;
}

/** What to call it: an orchestrator goes by its group's or task's name. Never
 * its prompt, as this is left up on a screen anyone in the room can read. */
export function titleOf(tree: Tree, a: Agent) {
  return tree.groups.find((g) => g.orchestrator === a.id && !g.lead)?.name ?? a.name;
}

/** A number that stays with a session, for which pan it gets. */
export function hash(id: string) {
  let h = 0;
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) >>> 0;
  return h;
}
