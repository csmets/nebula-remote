import { useCallback, useEffect, useMemo, useRef } from "react";
import { useLocation, useNavigate } from "react-router";
import type { Selection } from "./parts";

/** The canvas you arrange yourself, or lists: by project, or by task. */
export const VIEWS = ["canvas", "projects", "tasks"] as const;
export type View = (typeof VIEWS)[number];
const isView = (v: unknown): v is View => VIEWS.includes(v as View);

/** Where you are on the map: how it's arranged, the orchestrator or project
 * you're in, and what's open in the panel. */
export interface Spot {
  view: View;
  /** The orchestrator whose linked sessions fill the project view. */
  team: string | null;
  /** The project filling the map, by any of its projects' ids. */
  project: string | null;
  selection: Selection;
}

const START: Spot = { view: "projects", team: null, project: null, selection: null };
const STORE = "map:spot";

const same = (a: Spot, b: Spot) => JSON.stringify(a) === JSON.stringify(b);
/** How far in it is: an orchestrator is a step, so is a project, and
 * something open is another. */
const depth = (s: Spot) => Number(s.team !== null) + Number(s.project !== null) + Number(s.selection !== null);

function read(value: unknown): Spot | null {
  if (!value || typeof value !== "object") return null;
  const v = value as Partial<Spot>;
  return {
    view: isView(v.view) ? v.view : START.view,
    team: typeof v.team === "string" ? v.team : null,
    project: typeof v.project === "string" ? v.project : null,
    selection: v.selection && typeof v.selection === "object" && typeof v.selection.kind === "string" ? v.selection : null,
  };
}

/** Room for the left list and the panel beside the map. Below it (Tailwind's
 * `lg`) the map is one column, and what's open covers it. */
export const wide = () => window.matchMedia("(min-width: 64rem)").matches;

const VIEW_STORE = "map:view";

/** The view last picked in this browser. Until one is, the canvas where
 * there's room for it. */
function lastView(): View {
  try {
    const view = localStorage.getItem(VIEW_STORE);
    if (isView(view)) return view;
  } catch {
    // Private mode.
  }
  return wide() ? "canvas" : "projects";
}

export function keepView(view: View) {
  try {
    localStorage.setItem(VIEW_STORE, view);
  } catch {
    // Private mode: it lasts until the page closes.
  }
}

/** The spot kept for this tab, for coming back from another page. A phone
 * lands on the map itself: what was open would cover it. */
function stored(): Spot {
  try {
    const spot = read(JSON.parse(sessionStorage.getItem(STORE) ?? "null")) ?? START;
    const view = lastView();
    // Where you were in a list means nothing on the canvas, and the other way round.
    return wide() ? (spot.view === view ? spot : { ...START, view, selection: spot.selection }) : { ...START, view };
  } catch {
    return { ...START, view: lastView() };
  }
}

/** The spot, kept in the browser's history: going further in adds a step, so
 * Back closes the session, then leaves the project, and only then the map.
 * Moving sideways, from one session to the next, adds none. */
export function useSpot() {
  const location = useLocation();
  const navigate = useNavigate();
  const state = location.state as { spot?: unknown; trail?: unknown } | null;
  const here = useMemo(() => {
    const spot = read(state?.spot);
    const trail = Array.isArray(state?.trail) ? state.trail.map(read).filter((s): s is Spot => s !== null) : [];
    return spot ? { spot, trail } : { spot: stored(), trail: [] };
  }, [state]);
  // Two moves can come before the page draws again: each starts from the last.
  const now = useRef(here);
  now.current = here;

  // The step it was entered on says nothing yet. Written down now, or coming
  // back to it would find what was kept last instead of where it started.
  const entered = read(state?.spot) === null;
  useEffect(() => {
    if (entered) navigate(location.pathname + location.search, { replace: true, state: here });
  }, [entered]);

  useEffect(() => {
    try {
      sessionStorage.setItem(STORE, JSON.stringify(here.spot));
    } catch {
      // Private mode: the panel just doesn't come back.
    }
  }, [here]);

  /** `arriving`: instead of the step that led here, not after it. */
  const go = useCallback(
    (change: Partial<Spot> | ((spot: Spot) => Partial<Spot>), arriving = false) => {
      const { spot, trail } = now.current;
      const next = { ...spot, ...(typeof change === "function" ? change(spot) : change) };
      if (same(next, spot) && !arriving) return;
      if (depth(next) < depth(spot) && !arriving) {
        // Out again: back to the step it was at, if there is one.
        const at = trail.findLastIndex((s) => same(s, next));
        if (at !== -1) {
          now.current = { spot: next, trail: trail.slice(0, at) };
          navigate(at - trail.length);
          return;
        }
      }
      // Into a project is further in, also when it takes the place of
      // what was open.
      const further = (depth(next) > depth(spot) || (spot.project === null && next.project !== null)) && !arriving;
      now.current = { spot: next, trail: further ? [...trail, spot] : trail };
      navigate("/map", { replace: !further, state: now.current });
    },
    [navigate],
  );
  return [here.spot, go] as const;
}
