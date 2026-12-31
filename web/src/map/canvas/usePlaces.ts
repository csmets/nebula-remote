import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../api";
import type { Positions } from "./layout";

/** What's kept on the PC of how the canvas is arranged, so every screen
 * agrees: where each project sits, and the projects each group was last
 * laid out with. */
export interface Places {
  projects: Positions;
  groups: Record<string, string[]>;
}

const SETTLE_MS = 300;
const RETRY_MS = 5000;

const object = (v: unknown): [string, unknown][] => (v && typeof v === "object" ? Object.entries(v) : []);

/** As saved, minus anything malformed. */
function read(saved: { projects?: unknown; groups?: unknown }): Places {
  const projects: Positions = {};
  for (const [id, at] of object(saved.projects)) {
    const { x, y } = (at ?? {}) as { x?: unknown; y?: unknown };
    if (typeof x === "number" && typeof y === "number" && Number.isFinite(x) && Number.isFinite(y)) projects[id] = { x, y };
  }
  const groups: Places["groups"] = {};
  for (const [id, members] of object(saved.groups)) if (Array.isArray(members)) groups[id] = members.filter((m) => typeof m === "string");
  return { projects, groups };
}

/** The save on its way, if any: a read waits for it, so leaving the canvas
 * and coming straight back doesn't bring up the old places. */
let saving: Promise<unknown> = Promise.resolve();

/** Null until they're read, and nothing is saved before that: a save sends
 * them all, so one made without them would drop the arrangement. A read
 * that fails is tried again. `save` keeps what's there a moment later, or at
 * once when the canvas goes away. */
export function usePlaces(onError: (text: string) => void) {
  const [places, setPlaces] = useState<Places | null>(null);
  const latest = useRef(places);
  const failed = useRef(onError);
  failed.current = onError;

  useEffect(() => {
    let timer: number | undefined;
    let gone = false;
    const load = () =>
      saving.then(() => api<{ projects?: unknown; groups?: unknown }>("/api/map/layout")).then(
        (saved) => {
          if (gone) return;
          latest.current = read(saved);
          setPlaces(latest.current);
        },
        () => {
          if (!gone) timer = window.setTimeout(load, RETRY_MS);
        },
      );
    load();
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }, []);

  const change = useCallback((next: (places: Places) => Places) => {
    if (!latest.current) return;
    latest.current = next(latest.current);
    setPlaces(latest.current);
  }, []);

  const waiting = useRef<number | undefined>(undefined);
  const send = useCallback(() => {
    waiting.current = undefined;
    if (!latest.current) return;
    // The server keeps the keys a save leaves out, so the labels stay.
    saving = api("/api/map/layout", { body: { version: 1, ...latest.current } }).catch(() => failed.current("Couldn't save where the projects are"));
  }, []);
  const save = useCallback(() => {
    clearTimeout(waiting.current);
    waiting.current = window.setTimeout(send, SETTLE_MS);
  }, [send]);
  useEffect(
    () => () => {
      if (waiting.current === undefined) return;
      clearTimeout(waiting.current);
      send();
    },
    [send],
  );
  return { places, change, save };
}
