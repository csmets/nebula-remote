import { useCallback, useEffect, useMemo, useRef, type CSSProperties, type FocusEvent as ReactFocusEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { machineById, type Machine, type Tree } from "../../api";
import { HourglassIcon } from "../../components/ui";
import { FilterButton, type Labels, type MapFilter } from "../Filter";
import { groupOfOrchestrator, heatOf, type Heat } from "../model";
import { busyTitle, HEAT_LOOK, longRunning, type OpenMenu, type OpenOverlap, type Place, type Selection } from "../parts";
import { detailAt, fit, useCamera, zoomAt, type Camera } from "./camera";
import { District, type Linked } from "./District";
import { GroupFrame } from "./GroupFrame";
import { bounds, GROUP_HEAD, groupFrame, layoutDistrict, packGroup, placeBeside, placeMissing, spreadGroup, type Rect } from "./layout";
import { LinkLines } from "./LinkLines";
import { buildLinks } from "./links";
import { buildGroups, buildModel, isEmpty, type ProjectNode } from "./nodes";
import { TaskDock } from "./TaskDock";
import { usePlaces } from "./usePlaces";

/** Where the canvas should look next. */
export interface Flight {
  to: Selection | "everything";
  /** `fly`: up close to it, as from a search. `reveal`: only as far as it
   * takes to have it in view, as for something clicked on the canvas. */
  how: "fly" | "reveal";
  at: number;
}

/** Something that was just made can take this long to get its place. */
const WAIT_MS = 20_000;

const center = (v: Rect) => ({ x: v.x + v.w / 2, y: v.y + v.h / 2 });
const isRect = (r: Rect | null | undefined): r is Rect => Boolean(r);
const sameThing = (a: Selection, b: Selection) => a?.kind === b?.kind && (a && "id" in a ? a.id : null) === (b && "id" in b ? b.id : null);

/** Whether the canvas filter leaves a project on. */
function passes(node: ProjectNode, labels: string[] | undefined, f: MapFilter) {
  if (f.hideEmpty && isEmpty(node)) return false;
  if (f.machine !== null && (node.project.machine ?? "") !== f.machine) return false;
  return f.labels.length === 0 || f.labels.some((l) => labels?.includes(l));
}

/** Every project as a region on one canvas, where you put it: drag to look
 * around, the wheel to zoom, a project's name to move it. */
export function Canvas({
  tree,
  now,
  selection,
  flight,
  labels,
  knownLabels,
  filter,
  onFilter,
  onPick,
  onSelect,
  onNew,
  onMenu,
  onOverlap,
  onJump,
  onTouch,
  onError,
}: {
  tree: Tree;
  now: number;
  selection: Selection;
  flight: Flight | null;
  /** Every project's labels, once loaded. */
  labels: Labels | null;
  /** Every label in use, with how many projects have it. */
  knownLabels: [string, number][];
  filter: MapFilter;
  onFilter: (f: MapFilter) => void;
  /** Something clicked where it is: the camera moves only if it must. */
  onPick: (sel: Selection) => void;
  /** Something picked by name: the camera goes there. */
  onSelect: (sel: Selection) => void;
  onNew: (place: Place) => void;
  onMenu: OpenMenu;
  onOverlap: OpenOverlap;
  /** To the next session that's in that state. */
  onJump: (heat: Heat) => void;
  /** The canvas was pressed: whatever is open over it can go. */
  onTouch: () => void;
  onError: (text: string) => void;
}) {
  const nodes = useMemo(() => buildModel(tree), [tree]);
  const boxes = useMemo(() => new Map(nodes.map((n) => [n.project.id, layoutDistrict(n)])), [nodes]);
  const groups = useMemo(() => buildGroups(tree, nodes), [tree, nodes]);

  // What's drawn is memoized, so what it's given must not change with every
  // selection.
  const latest = useRef({ onPick, onSelect, onNew, groups });
  latest.current = { onPick, onSelect, onNew, groups };
  const pick = useCallback((sel: Selection) => latest.current.onPick(sel), []);
  const pickGroup = useCallback((id: string) => latest.current.onPick({ kind: "group", id }), []);
  const goToGroup = useCallback((id: string) => latest.current.onSelect({ kind: "group", id }), []);
  const startNew = useCallback((place: Place) => latest.current.onNew(place), []);

  // -- where each project sits --

  const { places, change, save } = usePlaces(onError);
  const positions = useMemo(() => (places ? placeMissing(nodes, boxes, places.projects) : null), [places, nodes, boxes]);
  const positionsRef = useRef(positions);
  positionsRef.current = positions;
  // A project placed for the first time keeps that spot from now on. A new
  // group's projects move next to each other, under everything else; one
  // that joins later goes beside them. When a member grows into another, the
  // group spreads out again. Not while nebula is away: groups come without
  // their projects then, and would be laid out anew when they return.
  const sizes = useRef(new Map<string, string>());
  useEffect(() => {
    if (!positions || !places || !tree.connected) return;
    let next = positions;
    let arranged = places.groups;
    let changed = Object.keys(positions).some((id) => !places.projects[id]);
    const grew = new Set<string>();
    for (const [id, b] of boxes) {
      const size = `${b.w}x${b.h}`;
      if (sizes.current.get(id) !== size) grew.add(id);
      sizes.current.set(id, size);
    }
    for (const g of groups) {
      const members = g.members.map((m) => m.project.id);
      if (members.some((id) => grew.has(id))) {
        const spread = spreadGroup(members, boxes, next);
        if (members.some((id) => spread[id] !== next[id])) {
          next = spread;
          changed = true;
        }
      }
      const done = arranged[g.group.id];
      if (!done) {
        if (members.length === 0) continue;
        const others = nodes.map((n) => n.project.id).filter((id) => !members.includes(id));
        next = packGroup(members, boxes, next, others);
      } else {
        for (const id of members.filter((m) => !done.includes(m))) next = placeBeside(id, members, boxes, next);
        if (done.length === members.length && members.every((m) => done.includes(m))) continue;
      }
      arranged = { ...arranged, [g.group.id]: members };
      changed = true;
    }
    const gone = Object.keys(arranged).filter((id) => !tree.groups.some((g) => g.id === id));
    if (gone.length > 0) {
      arranged = Object.fromEntries(Object.entries(arranged).filter(([id]) => !gone.includes(id)));
      changed = true;
    }
    if (!changed) return;
    change(() => ({ projects: next, groups: arranged }));
    save();
  }, [tree, nodes, boxes, groups, positions, places, change, save]);

  // -- which projects show --

  const passing = useMemo(() => {
    const out = new Set(nodes.filter((n) => passes(n, labels?.[n.project.id], filter)).map((n) => n.project.id));
    // A group shows or hides as one: all its projects, when any of them passes.
    for (const g of groups) {
      const ids = g.members.map((m) => m.project.id);
      if (ids.some((id) => out.has(id))) for (const id of ids) out.add(id);
    }
    return out;
  }, [nodes, groups, labels, filter]);
  // What's selected stays on the canvas, so nothing vanishes from under you,
  // and an orchestrator keeps everything that's linked to it.
  const pinned = useMemo(() => {
    const projectOf = new Map(tree.worktrees.map((w) => [w.id, w.project_id]));
    const ofAgent = (id: string | null) => projectOf.get(tree.agents.find((a) => a.id === id)?.worktree_id ?? "");
    const ids: (string | undefined)[] = [];
    if (selection?.kind === "group") {
      const group = tree.groups.find((g) => g.id === selection.id);
      if (group) ids.push(...group.workers.map(ofAgent), ofAgent(group.orchestrator), ...(group.kind === "task" ? [] : group.projects));
    } else if (selection?.kind === "project") ids.push(selection.id);
    else if (selection?.kind === "worktree") ids.push(projectOf.get(selection.id));
    else if (selection?.kind === "agent") ids.push(ofAgent(selection.id));
    else if (selection?.kind === "new") ids.push(selection.project ?? projectOf.get(selection.worktree ?? ""));
    return new Set(ids);
  }, [selection, tree]);
  const shown = useMemo(() => nodes.filter((n) => passing.has(n.project.id) || pinned.has(n.project.id)), [nodes, passing, pinned]);
  const hidden = nodes.filter((n) => !passing.has(n.project.id));
  const hiddenNeeds = hidden.reduce((sum, n) => sum + (pinned.has(n.project.id) ? 0 : n.counts.needs), 0);

  // -- where things are, in world coordinates --

  const districtRect = useCallback(
    (projectId: string): Rect | null => {
      const p = positions?.[projectId];
      const b = boxes.get(projectId);
      return p && b ? { x: p.x, y: p.y, w: b.w, h: b.h } : null;
    },
    [positions, boxes],
  );
  const cards = useMemo(() => {
    const out = new Map<string, Rect>();
    for (const n of nodes) {
      const p = positions?.[n.project.id];
      if (p) for (const c of boxes.get(n.project.id)?.cards ?? []) out.set(c.node.worktree.id, { x: p.x + c.x, y: p.y + c.y, w: c.w, h: c.h });
    }
    return out;
  }, [nodes, boxes, positions]);
  /** Each group's frame, around its projects. */
  const frames = useMemo(() => {
    const out = new Map<string, Rect>();
    for (const g of groups) {
      const frame = groupFrame(g.members.map((m) => districtRect(m.project.id)).filter(isRect));
      if (frame) out.set(g.group.id, frame);
    }
    return out;
  }, [groups, districtRect]);

  // -- who works with whom --

  const leads = useMemo(() => new Map(tree.groups.flatMap((g) => (g.lead && g.orchestrator ? [[g.orchestrator, g] as const] : []))), [tree]);
  const { links, hubs } = useMemo(() => {
    const projectOf = new Map(tree.worktrees.map((w) => [w.id, w.project_id]));
    const on = new Set(shown.map((n) => n.project.id));
    return buildLinks(tree, {
      card: (id) => (on.has(projectOf.get(id) ?? "") ? (cards.get(id) ?? null) : null),
      district: (id) => districtRect(projectOf.get(id) ?? ""),
      frame: (id) => frames.get(id) ?? null,
    });
  }, [tree, shown, cards, districtRect, frames]);
  /** The tasks and groups what's selected is part of: their lines stand out. */
  const focus = useMemo(() => {
    const out = new Set<string>();
    if (!selection) return out;
    if (selection.kind === "group") return out.add(selection.id);
    if (selection.kind !== "agent" && selection.kind !== "worktree" && selection.kind !== "project") return out;
    const worktrees = new Set(tree.worktrees.filter((w) => w.id === selection.id || w.project_id === selection.id).map((w) => w.id));
    const picked = new Set(tree.agents.filter((a) => a.id === selection.id || worktrees.has(a.worktree_id)).map((a) => a.id));
    const drawn = new Set(links.map((l) => l.group));
    for (const g of tree.groups) {
      if (drawn.has(g.id) && ((g.orchestrator && picked.has(g.orchestrator)) || g.workers.some((w) => picked.has(w)))) out.add(g.id);
    }
    return out;
  }, [tree, selection, links]);
  // With an orchestrator or one of its sessions picked, all of them light up.
  const linked = useMemo<Linked>(() => {
    const out: Linked = new Map();
    if (selection?.kind !== "group" && selection?.kind !== "agent") return out;
    for (const g of tree.groups) {
      if (!focus.has(g.id)) continue;
      for (const id of g.lead && g.orchestrator ? [g.orchestrator, ...g.workers] : g.workers) out.set(id, (g.kind === "task" && g.color) || "var(--accent)");
    }
    return out;
  }, [tree, selection, focus]);

  // -- looking around --

  const { cam, camRef, setCam, flyTo, restored } = useCamera();
  const detail = detailAt(cam.k);
  const canvas = useRef<HTMLDivElement>(null);
  const hud = useRef<HTMLDivElement>(null);
  /** The part of the screen the canvas has to itself. */
  const view = useCallback((): Rect => {
    const el = canvas.current;
    const top = (hud.current?.offsetHeight ?? 0) + 12;
    return { x: 0, y: top, w: el?.clientWidth ?? window.innerWidth, h: Math.max(160, (el?.clientHeight ?? window.innerHeight) - top) };
  }, []);

  /** An orchestrator with every session linked to it: its frame's header, or
   * the session that leads, and each worker's card. */
  const teamRect = useCallback(
    (id: string): Rect | null => {
      const group = tree.groups.find((g) => g.id === id);
      if (!group) return null;
      const own = [group.orchestrator, ...group.workers].map((a) => cards.get(tree.agents.find((x) => x.id === a)?.worktree_id ?? "")).filter(isRect);
      const frame = frames.get(id);
      const signs = hubs.filter((h) => h.group.id === id).map((h) => ({ x: h.x, y: h.y, w: 240, h: 44 }));
      return bounds([...own, ...signs, ...(frame ? [{ ...frame, w: Math.min(frame.w, 700), h: GROUP_HEAD }] : [])]);
    },
    [tree, cards, frames, hubs],
  );
  const rectOf = useCallback(
    (sel: Selection): Rect | null => {
      if (sel?.kind === "group") return teamRect(sel.id);
      if (sel?.kind === "project") return districtRect(sel.id);
      if (sel?.kind === "worktree") return cards.get(sel.id) ?? null;
      if (sel?.kind !== "agent") return null;
      const group = groupOfOrchestrator(tree, sel.id);
      return group ? teamRect(group.id) : (cards.get(tree.agents.find((a) => a.id === sel.id)?.worktree_id ?? "") ?? null);
    },
    [tree, cards, teamRect, districtRect],
  );

  const focusRect = useCallback(
    (rect: Rect, maxK: number) => {
      const v = view();
      flyTo(fit(rect, v, maxK, Math.min(60, v.w / 10)), center(v));
    },
    [view, flyTo],
  );
  const fitAll = useCallback(
    (animate = true) => {
      const all = bounds([
        ...shown.map((n) => districtRect(n.project.id)).filter(isRect),
        ...groups.filter((g) => g.members.some((m) => passing.has(m.project.id))).flatMap((g) => frames.get(g.group.id) ?? []),
      ]);
      if (!all) return;
      if (animate) focusRect(all, 1);
      else setCam(fit(all, view(), 1, 40));
    },
    [shown, groups, passing, districtRect, frames, view, focusRect, setCam],
  );
  /** Slides just enough to have it in view. An orchestrator's sessions can
   * be further apart than that shows: then it zooms out to them all. */
  const reveal = useCallback(
    (sel: Selection, rect: Rect) => {
      const c = camRef.current;
      const v = view();
      const margin = 24;
      // A region can be bigger than the screen: show its name.
      const r = sel?.kind === "project" ? { ...rect, w: Math.min(rect.w, 600), h: 70 } : rect;
      const [x, y, w, h] = [r.x * c.k + c.x, r.y * c.k + c.y, r.w * c.k, r.h * c.k];
      if (sel?.kind === "group" && (w > v.w - margin * 2 || h > v.h - margin * 2)) return focusRect(r, c.k);
      let dx = 0;
      let dy = 0;
      if (x + w > v.x + v.w - margin) dx = v.x + v.w - margin - (x + w);
      if (x + dx < v.x + margin) dx = v.x + margin - x;
      if (y + h > v.y + v.h - margin) dy = v.y + v.h - margin - (y + h);
      if (y + dy < v.y + margin) dy = v.y + margin - y;
      if (dx || dy) flyTo({ ...c, x: c.x + dx, y: c.y + dy }, undefined, 300);
    },
    [camRef, view, flyTo, focusRect],
  );

  // First visit on this screen: show everything.
  const framed = useRef(restored);
  useEffect(() => {
    if (framed.current || !positions || shown.length === 0) return;
    framed.current = true;
    fitAll(false);
  }, [positions, shown.length, fitAll]);
  // What was picked, once it's selected: the panel is up by then, and has
  // taken its part of the screen.
  const flown = useRef<Flight | null>(null);
  useEffect(() => {
    if (!flight || flight === flown.current || !positions || Date.now() - flight.at > WAIT_MS) return;
    if (flight.to === "everything") {
      flown.current = flight;
      return fitAll();
    }
    if (!sameThing(flight.to, selection)) return;
    const rect = rectOf(flight.to);
    if (!rect) return;
    flown.current = flight;
    if (flight.how === "reveal") reveal(flight.to, rect);
    else focusRect(rect, flight.to?.kind === "agent" || flight.to?.kind === "worktree" ? 1.1 : 1);
  }, [flight, selection, positions, rectOf, reveal, focusRect, fitAll]);

  const zoomBy = useCallback(
    (factor: number) => {
      const c = center(view());
      flyTo(zoomAt(camRef.current, c.x, c.y, factor), c, 200);
    },
    [view, flyTo, camRef],
  );

  // The wheel zooms around the pointer; a sideways scroll (a trackpad) pans.
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? window.innerHeight : 1;
      if (!e.ctrlKey && e.deltaX !== 0) {
        setCam((c) => ({ ...c, x: c.x - e.deltaX * unit, y: c.y - e.deltaY * unit }));
        return;
      }
      const r = el.getBoundingClientRect();
      const factor = Math.exp(-e.deltaY * unit * (e.ctrlKey ? 0.01 : 0.0016));
      setCam((c) => zoomAt(c, e.clientX - r.left, e.clientY - r.top, factor));
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [setCam]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).closest("input, textarea, select, [contenteditable=true]")) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "f" || e.key === "0") fitAll();
      else if (e.key === "+" || e.key === "=") zoomBy(1.4);
      else if (e.key === "-") zoomBy(1 / 1.4);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [fitAll, zoomBy]);

  // -- dragging: the canvas, a project, a group --

  const pan = useRef<{ x: number; y: number; cam: Camera; moved: boolean } | null>(null);
  const swallowClick = useRef(false);
  const onPointerDown = (e: ReactPointerEvent) => {
    swallowClick.current = false;
    if (e.button !== 0) return;
    pan.current = { x: e.clientX, y: e.clientY, cam: camRef.current, moved: false };
  };
  const onPointerMove = (e: ReactPointerEvent) => {
    const p = pan.current;
    if (!p) return;
    const dx = e.clientX - p.x;
    const dy = e.clientY - p.y;
    if (!p.moved) {
      if (Math.hypot(dx, dy) < 4) return;
      p.moved = true;
      canvas.current?.setPointerCapture(e.pointerId);
    }
    setCam({ k: p.cam.k, x: p.cam.x + dx, y: p.cam.y + dy });
  };
  const onPointerUp = () => {
    if (pan.current?.moved) swallowClick.current = true;
    pan.current = null;
  };

  /** Tab reached something off the screen: it comes into view. The canvas
   * itself never scrolls (`overflow-clip`), or the browser would do it, and
   * leave everything drawn somewhere else than it is. */
  const onFocus = (e: ReactFocusEvent) => {
    if (!e.target.matches(":focus-visible")) return;
    const [r, c] = [e.target.getBoundingClientRect(), e.currentTarget.getBoundingClientRect()];
    if (r.left >= c.left && r.right <= c.right && r.top >= c.top + view().y && r.bottom <= c.bottom) return;
    const to = center(view());
    setCam((cam) => ({ ...cam, x: cam.x + to.x - (r.left - c.left + r.width / 2), y: cam.y + to.y - (r.top - c.top + r.height / 2) }));
  };

  /** Drags some projects together; kept where they're let go. */
  const grab = useCallback(
    (e: ReactPointerEvent, projects: string[]) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      swallowClick.current = false;
      const start = projects.flatMap((id) => {
        const at = positionsRef.current?.[id];
        return at ? [[id, at] as const] : [];
      });
      if (start.length === 0) return;
      const [sx, sy] = [e.clientX, e.clientY];
      let moved = false;
      const move = (ev: PointerEvent) => {
        if (!moved && Math.hypot(ev.clientX - sx, ev.clientY - sy) < 4) return;
        moved = true;
        const { k } = camRef.current;
        const [dx, dy] = [(ev.clientX - sx) / k, (ev.clientY - sy) / k];
        change((p) => ({ ...p, projects: { ...p.projects, ...Object.fromEntries(start.map(([id, at]) => [id, { x: Math.round(at.x + dx), y: Math.round(at.y + dy) }])) } }));
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", up);
        if (!moved) return;
        swallowClick.current = true;
        save();
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", up);
    },
    [camRef, change, save],
  );
  const onGrab = useCallback((e: ReactPointerEvent, projectId: string) => grab(e, [projectId]), [grab]);
  const onGrabGroup = useCallback(
    (e: ReactPointerEvent, groupId: string) => grab(e, latest.current.groups.find((g) => g.group.id === groupId)?.members.map((m) => m.project.id) ?? []),
    [grab],
  );
  const closeUp = useRef<(id: string) => void>(() => {});
  closeUp.current = (id) => {
    const rect = districtRect(id);
    if (rect) focusRect(rect, 1);
  };
  const onFocusProject = useCallback((id: string) => closeUp.current(id), []);

  // -- drawing --

  let step = 32 * cam.k;
  while (step < 18) step *= 2;
  const totals = useMemo(() => {
    const t: Record<Heat, number> = { needs: 0, running: 0, done: 0, background: 0, idle: 0 };
    for (const a of tree.agents) t[heatOf(a)]++;
    return t;
  }, [tree]);
  const busy = longRunning(tree.agents, now);

  return (
    <div className="absolute inset-0 overflow-clip select-none">
      <div
        ref={canvas}
        data-canvas
        className="absolute inset-0 cursor-default touch-none overflow-clip"
        style={{
          backgroundImage: "radial-gradient(circle, var(--line) 1.3px, transparent 1.5px)",
          backgroundSize: `${step}px ${step}px`,
          backgroundPosition: `${cam.x}px ${cam.y}px`,
        }}
        onPointerDownCapture={onTouch}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onFocusCapture={onFocus}
        onClickCapture={(e) => {
          if (!swallowClick.current) return;
          swallowClick.current = false;
          e.stopPropagation();
          e.preventDefault();
        }}
        onDoubleClick={(e) => e.target === canvas.current && fitAll()}
      >
        <div className="absolute top-0 left-0" style={{ transform: `translate(${cam.x}px, ${cam.y}px) scale(${cam.k})`, transformOrigin: "0 0", "--k": cam.k } as CSSProperties}>
          {groups.map((g) => {
            const frame = frames.get(g.group.id);
            return (
              frame &&
              g.members.some((m) => shown.includes(m)) && (
                <GroupFrame
                  key={g.group.id}
                  node={g}
                  frame={frame}
                  detail={detail}
                  selected={selection?.kind === "group" && selection.id === g.group.id}
                  onSelect={pickGroup}
                  onGrab={onGrabGroup}
                  onFocus={goToGroup}
                />
              )
            );
          })}
          {positions &&
            shown.map((n) => (
              <District
                key={n.project.id}
                node={n}
                box={boxes.get(n.project.id)!}
                pos={positions[n.project.id]}
                labels={labels?.[n.project.id]}
                machine={machineById(tree, n.project.machine)}
                ghost={!passing.has(n.project.id)}
                detail={detail}
                selection={selection}
                leads={leads}
                linked={linked}
                now={now}
                onSelect={pick}
                onNew={startNew}
                onMenu={onMenu}
                onOverlap={onOverlap}
                onGrab={onGrab}
                onFocus={onFocusProject}
              />
            ))}
          <LinkLines links={links} hubs={hubs} focus={focus} onSelect={pickGroup} />
        </div>
      </div>

      <div ref={hud} className="pointer-events-none absolute inset-x-3 top-3 z-10 flex flex-wrap items-start gap-2">
        {/* First and over the tasks, so the filter opens in full. */}
        <div className="pointer-events-auto relative z-10 flex items-center gap-1 rounded-2xl border border-line bg-surface/90 p-1 whitespace-nowrap shadow-lg backdrop-blur">
          <FilterButton
            filter={filter}
            onChange={onFilter}
            known={knownLabels}
            machines={tree.machines ?? NO_MACHINES}
            empty={nodes.filter(isEmpty).length}
            hidden={hidden.length}
            hiddenNeeds={hiddenNeeds}
          />
          <Totals totals={totals} busy={busy} onJump={onJump} />
        </div>
        <TaskDock tree={tree} selected={selection?.kind === "group" ? selection.id : selection?.kind === "new" ? (selection.task ?? null) : null} onPick={goToGroup} />
      </div>

      <div className="absolute bottom-3 left-3 flex items-center gap-1 rounded-xl border border-line bg-surface/90 p-1 shadow-lg backdrop-blur">
        <IconButton label="Zoom out (-)" onClick={() => zoomBy(1 / 1.4)}>
          <path d="M5 12h14" />
        </IconButton>
        <span className="w-12 text-center text-xs text-muted tabular-nums">{Math.round(cam.k * 100)}%</span>
        <IconButton label="Zoom in (+)" onClick={() => zoomBy(1.4)}>
          <path d="M12 5v14M5 12h14" />
        </IconButton>
        <IconButton label="Show everything (F)" onClick={() => fitAll()}>
          <path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" />
        </IconButton>
      </div>
      {!selection && (
        <p className="pointer-events-none absolute bottom-4 left-1/2 hidden -translate-x-1/2 text-xs whitespace-nowrap text-muted xl:block">
          drag to pan · wheel to zoom · <Kbd>/</Kbd> find · <Kbd>.</Kbd> next that wants you · <Kbd>n</Kbd> new session · <Kbd>v</Kbd> list view · drag a project's name to move it
        </p>
      )}

      {!positions && <p className="pointer-events-none absolute inset-0 grid place-items-center text-sm text-muted">Loading the canvas…</p>}
      {positions && nodes.length > 0 && shown.length === 0 && (
        <div className="pointer-events-none absolute inset-0 grid place-items-center">
          <div className="pointer-events-auto flex flex-col items-center gap-3 rounded-2xl border border-line bg-surface/90 px-6 py-5 text-center shadow-lg backdrop-blur">
            <p className="text-sm text-muted">The filter hides all {nodes.length === 1 ? "the project" : `${nodes.length} projects`}.</p>
            <button onClick={() => onFilter({ ...filter, labels: [], machine: null, hideEmpty: false })} className="h-9 rounded-lg bg-surface-2 px-3 text-sm font-medium hover:bg-line">
              Show every project
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

const NO_MACHINES: Machine[] = [];

/** How many sessions want you, work, or are done: each goes to the next one. */
function Totals({ totals, busy, onJump }: { totals: Record<Heat, number>; busy: number; onJump: (heat: Heat) => void }) {
  const some = (["needs", "running", "done", "background"] as const).filter((h) => totals[h] > 0);
  if (some.length === 0) return <span className="px-2 text-sm text-muted">all quiet</span>;
  return some.map((h) => (
    <button
      key={h}
      onClick={() => onJump(h)}
      title={`Go to the next session that's ${h === "needs" ? "waiting on you" : HEAT_LOOK[h].label}`}
      className={`flex min-h-9 items-center gap-1.5 rounded-lg px-2 text-sm font-medium hover:bg-surface-2 lg:min-h-7 ${HEAT_LOOK[h].text}`}
    >
      <span className={`size-2.5 rounded-full ${HEAT_LOOK[h].dot} ${h === "running" ? "animate-pulse" : ""}`} />
      {totals[h]}
      <span className="hidden sm:inline">{HEAT_LOOK[h].label}</span>
      {h === "running" && busy > 0 && (
        <span className="flex items-center gap-0.5 font-normal opacity-85" title={busyTitle(busy)}>
          <span className="text-muted">·</span>
          <HourglassIcon className="size-3.5" />
          {busy}
          <span className="hidden sm:inline">for a while</span>
        </span>
      )}
    </button>
  ));
}

function Kbd({ children }: { children: string }) {
  return <kbd className="rounded border border-line bg-surface px-1 font-mono text-[11px]">{children}</kbd>;
}

function IconButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button onClick={onClick} title={label} aria-label={label} className="grid size-10 place-items-center rounded-lg hover:bg-surface-2 lg:size-8">
      <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        {children}
      </svg>
    </button>
  );
}
