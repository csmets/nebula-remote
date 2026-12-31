import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { api, groupProjects, machineById, type Tree } from "../api";
import { useStoredWidth } from "../components/resize";
import { HourglassIcon, useNow } from "../components/ui";
import { useLive } from "../tree";
import { detailAt, fit, useCamera, zoomAt, type Camera } from "./camera";
import { Plus, type Made } from "./Actions";
import { busyTitle, District, Dot, HEAT_LOOK, longRunning, type OpenMenu, type OpenOverlap, type Place, type Selection } from "./District";
import { OverlapPopup } from "../overlaps/Overlaps";
import { restoreAll } from "./Archived";
import { MapMenu, type MenuTarget } from "./MapMenu";
import { GroupFrame, GroupIcon } from "./GroupFrame";
import { TaskDock } from "./TaskDock";
import { LinkLines } from "./LinkLines";
import { buildLinks } from "./links";
import { FilterButton, isFiltering, passes, readLabels, useMapFilter, type Labels, type MapFilter } from "./Filter";
import { Inspector, PANEL_DEFAULT, panelWidthFor } from "./Inspector";
import { Menu } from "./panel";
import { bounds, GROUP_HEAD, groupFrame, layoutDistrict, packGroup, placeBeside, placeMissing, spreadGroup, type Positions, type Rect } from "./layout";
import { attentionOrder, buildGroups, buildModel, groupOfOrchestrator, heatOf, HEAT_RANK, isEmpty, type Heat } from "./model";
import { DecisionsMapLink } from "../decisions/Decisions";

/** The inspector's margins, kept clear with it when framing things. */
const PANEL_MARGIN = 24;
const wide = () => window.matchMedia("(min-width: 768px)").matches;

/** Every project as a region on one zoomable map. */
export function MapPage() {
  const { tree, online } = useLive();
  const now = useNow(60_000);
  const nodes = useMemo(() => (tree ? buildModel(tree) : []), [tree]);
  const boxes = useMemo(() => new Map(nodes.map((n) => [n.project.id, layoutDistrict(n)])), [nodes]);
  const groups = useMemo(() => (tree ? buildGroups(tree, nodes) : []), [tree, nodes]);
  const groupsRef = useRef(groups);
  groupsRef.current = groups;

  // Where each project sits: saved on the PC, so every screen agrees. With
  // it, the projects each group was last laid out with.
  const [saved, setSaved] = useState<Positions | null>(null);
  const [arranged, setArranged] = useState<Record<string, string[]> | null>(null);
  const [dirty, setDirty] = useState(0);
  // Labels to filter by, kept beside the positions: null until loaded.
  const [labels, setLabels] = useState<Labels | null>(null);
  const [labelsDirty, setLabelsDirty] = useState(0);
  useEffect(() => {
    api<{ projects?: Positions; groups?: Record<string, string[]>; labels?: unknown }>("/api/map/layout").then(
      (l) => {
        setSaved(l.projects ?? {});
        setArranged(l.groups ?? {});
        setLabels(readLabels(l.labels));
      },
      () => {
        setSaved({});
        setArranged({});
        setLabels({});
      },
    );
  }, []);
  const positions = useMemo(() => (saved && tree ? placeMissing(nodes, boxes, saved) : null), [saved, tree, nodes, boxes]);
  const positionsRef = useRef(positions);
  positionsRef.current = positions;
  // A project placed for the first time keeps that spot from now on.
  useEffect(() => {
    if (positions && saved && Object.keys(positions).some((id) => !saved[id])) {
      setSaved(positions);
      setDirty((d) => d + 1);
    }
  }, [positions, saved]);
  // A new group's projects move next to each other, under everything else;
  // a project that joins later goes beside them. When a member grows into
  // another, the group spreads out again.
  const sizes = useRef(new Map<string, string>());
  useEffect(() => {
    if (!positions || !arranged || !tree) return;
    let next = positions;
    let nextArranged = arranged;
    let changed = false;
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
      nextArranged = { ...nextArranged, [g.group.id]: members };
      changed = true;
    }
    for (const id of Object.keys(nextArranged)) {
      if (!tree.groups.some((g) => g.id === id)) {
        nextArranged = Object.fromEntries(Object.entries(nextArranged).filter(([k]) => k !== id));
        changed = true;
      }
    }
    if (changed) {
      setSaved(next);
      setArranged(nextArranged);
      setDirty((d) => d + 1);
    }
  }, [groups, positions, arranged, tree, nodes, boxes]);
  useEffect(() => {
    if (dirty === 0 || !saved) return;
    const t = setTimeout(() => api("/api/map/layout", { body: { version: 1, projects: saved, groups: arranged ?? {} } }).catch(() => {}), 300);
    return () => clearTimeout(t);
  }, [dirty]);

  // The server keeps the keys a save leaves out, so this doesn't touch the positions.
  useEffect(() => {
    if (labelsDirty === 0 || !labels) return;
    const t = setTimeout(() => api("/api/map/layout", { body: { version: 1, labels } }).catch(() => toast("Couldn't save the labels", true)), 300);
    return () => clearTimeout(t);
  }, [labelsDirty]);
  const setProjectLabels = useCallback((projectId: string, list: string[]) => {
    setLabels((all) => {
      const next = { ...all };
      if (list.length > 0) next[projectId] = list;
      else delete next[projectId];
      return next;
    });
    setLabelsDirty((d) => d + 1);
  }, []);
  /** Every label on a project still in nebula, with how many have it. */
  const knownLabels = useMemo(() => {
    const count = new Map<string, number>();
    for (const n of nodes) for (const l of labels?.[n.project.id] ?? []) count.set(l, (count.get(l) ?? 0) + 1);
    return [...count].sort(([a], [b]) => a.localeCompare(b));
  }, [nodes, labels]);
  const labelNames = useMemo(() => knownLabels.map(([l]) => l), [knownLabels]);

  const { cam, camRef, setCam, flyTo, restored } = useCamera();
  const detail = detailAt(cam.k);
  // Kept for the tab, so coming back from the code view finds it open.
  const [selection, setSelection] = useState<Selection>(() => {
    try {
      return JSON.parse(sessionStorage.getItem("map:selection") ?? "null");
    } catch {
      return null;
    }
  });
  useEffect(() => {
    try {
      sessionStorage.setItem("map:selection", JSON.stringify(selection));
    } catch {
      // Private mode: the panel just doesn't come back.
    }
  }, [selection]);
  const [searching, setSearching] = useState(false);

  // -- which projects show --

  const [filter, setFilterState] = useMapFilter();
  const [refit, setRefit] = useState(0);
  /** A new filter frames what it leaves on the map. */
  const setFilter = useCallback(
    (f: MapFilter) => {
      setFilterState(f);
      setRefit((r) => r + 1);
    },
    [setFilterState],
  );
  const passing = useMemo(
    () => new Set(nodes.filter((n) => passes(n, labels?.[n.project.id], filter)).map((n) => n.project.id)),
    [nodes, labels, filter],
  );
  // A group shows or hides as one: all its projects, when any of them passes.
  const visible = useMemo(() => {
    const out = new Set(passing);
    for (const g of groups) {
      const ids = g.members.map((m) => m.project.id);
      if (ids.some((id) => passing.has(id))) for (const id of ids) out.add(id);
    }
    return out;
  }, [passing, groups]);
  // What's selected stays on the map, so nothing vanishes from under you:
  // a project just made, or one picked in search, even if the filter hides it.
  // A selected group keeps all its projects.
  const pinned = useMemo(() => {
    if (selection?.kind === "group") return new Set(groups.find((g) => g.group.id === selection.id)?.members.map((m) => m.project.id));
    const id = projectOf(selection, tree);
    return new Set(id ? [id] : []);
  }, [selection, tree, groups]);
  const shown = useMemo(() => nodes.filter((n) => visible.has(n.project.id) || pinned.has(n.project.id)), [nodes, visible, pinned]);
  const shownWorktrees = useMemo(() => new Set(shown.flatMap((n) => n.worktrees.map((w) => w.worktree.id))), [shown]);
  const hiddenNodes = useMemo(() => nodes.filter((n) => !visible.has(n.project.id)), [nodes, visible]);

  const panelOpen = selection !== null;
  const selectionRef = useRef(selection);
  selectionRef.current = selection;

  // The panel's width, as last dragged on this screen.
  const [panelWidth, setPanelWidth] = useStoredWidth("map:panel-width", PANEL_DEFAULT);
  const panelWidthRef = useRef(panelWidth);
  panelWidthRef.current = panelWidth;

  type Toast = { id: number; text: string; error?: boolean; action?: { label: string; run: () => void } };
  const [toasts, setToasts] = useState<Toast[]>([]);
  const toast = useCallback((text: string, error?: boolean, action?: Toast["action"]) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-2), { id, text, error, action }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), error || action ? 6000 : 2500);
  }, []);

  // -- where things are, in world coordinates --

  const districtRect = useCallback(
    (projectId: string): Rect | null => {
      const p = positions?.[projectId];
      const b = boxes.get(projectId);
      return p && b ? { x: p.x, y: p.y, w: b.w, h: b.h } : null;
    },
    [positions, boxes],
  );
  const cardRect = useCallback(
    (worktreeId: string): Rect | null => {
      for (const n of nodes) {
        const card = boxes.get(n.project.id)?.cards.find((c) => c.node.worktree.id === worktreeId);
        const p = positions?.[n.project.id];
        if (card && p) return { x: p.x + card.x, y: p.y + card.y, w: card.w, h: card.h };
      }
      return null;
    },
    [nodes, boxes, positions],
  );
  /** Each group's frame, around its projects. */
  const frames = useMemo(() => {
    const out = new Map<string, Rect>();
    for (const g of groups) {
      const frame = groupFrame(g.members.map((m) => districtRect(m.project.id)).filter((r): r is Rect => r !== null));
      if (frame) out.set(g.group.id, frame);
    }
    return out;
  }, [groups, districtRect]);

  // -- the lines between leaders and their workers --

  const leads = useMemo(() => new Map((tree?.groups ?? []).flatMap((g) => (g.lead && g.orchestrator ? [[g.orchestrator, g] as const] : []))), [tree]);
  const { links, hubs } = useMemo(() => {
    if (!tree) return { links: [], hubs: [] };
    const projectOfWorktree = new Map(tree.worktrees.map((w) => [w.id, w.project_id]));
    return buildLinks(tree, {
      card: (id) => (shownWorktrees.has(id) ? cardRect(id) : null),
      district: (id) => districtRect(projectOfWorktree.get(id) ?? ""),
      frame: (id) => frames.get(id) ?? null,
    });
  }, [tree, shownWorktrees, cardRect, districtRect, frames]);
  /** The tasks and groups what's selected is part of: their lines stand out. */
  const linkFocus = useMemo(() => {
    const out = new Set<string>();
    if (!tree || !selection) return out;
    if (selection.kind === "group") return out.add(selection.id);
    if (selection.kind !== "agent" && selection.kind !== "worktree" && selection.kind !== "project") return out;
    const worktrees = new Set(tree.worktrees.filter((w) => w.id === selection.id || w.project_id === selection.id).map((w) => w.id));
    const picked = new Set(tree.agents.filter((a) => a.id === selection.id || worktrees.has(a.worktree_id)).map((a) => a.id));
    const linked = new Set(links.map((l) => l.group));
    for (const g of tree.groups) {
      if (linked.has(g.id) && ((g.orchestrator && picked.has(g.orchestrator)) || g.workers.some((w) => picked.has(w)))) out.add(g.id);
    }
    return out;
  }, [tree, selection, links]);

  /** The screen area left for the map, beside the inspector when it's open. */
  const view = useCallback(
    (withPanel: boolean): Rect => ({
      x: 0,
      y: 0,
      w: window.innerWidth - (withPanel && wide() ? panelWidthFor(panelWidthRef.current) + PANEL_MARGIN : 0),
      h: window.innerHeight,
    }),
    [],
  );
  const center = (v: Rect) => ({ x: v.x + v.w / 2, y: v.y + v.h / 2 });

  const fitAll = useCallback(
    (animate = true) => {
      const all = bounds([
        ...shown.map((n) => districtRect(n.project.id)).filter((r): r is Rect => r !== null),
        ...groups.filter((g) => g.members.some((m) => visible.has(m.project.id))).flatMap((g) => frames.get(g.group.id) ?? []),
      ]);
      if (!all) return;
      const v = view(panelOpen);
      const target = fit(all, v, 1, 70);
      if (animate) flyTo(target, center(v));
      else setCam(target);
    },
    [shown, groups, visible, districtRect, frames, view, panelOpen, flyTo, setCam],
  );
  const focusRect = useCallback(
    (rect: Rect | null, withPanel: boolean, maxK: number) => {
      if (!rect) return;
      const v = view(withPanel);
      flyTo(fit(rect, v, maxK, 80), center(v));
    },
    [view, flyTo],
  );
  /** Where a task's workers are on the map, and the session leading it. */
  const taskRect = useCallback(
    (id: string): Rect | null => {
      const task = tree?.groups.find((g) => g.id === id);
      if (!task) return null;
      const worktrees = new Set([...task.workers, task.orchestrator].map((w) => tree?.agents.find((a) => a.id === w)?.worktree_id));
      return bounds([...worktrees].map((w) => (w ? cardRect(w) : null)).filter((r): r is Rect => r !== null));
    },
    [tree, cardRect],
  );
  const focusGroup = useCallback(
    (id: string) => {
      setSelection({ kind: "group", id });
      focusRect(frames.get(id) ?? taskRect(id), true, 1);
    },
    [frames, taskRect, focusRect],
  );
  const focusAgent = useCallback(
    (id: string) => {
      const agent = tree?.agents.find((a) => a.id === id);
      if (!agent) return;
      // A group's orchestrator is its group's header.
      const group = tree && groupOfOrchestrator(tree, id);
      if (group) return focusGroup(group.id);
      setSelection({ kind: "agent", id });
      focusRect(cardRect(agent.worktree_id), true, 1.1);
    },
    [tree, cardRect, focusRect, focusGroup],
  );
  const focusWorktree = useCallback(
    (id: string) => {
      setSelection({ kind: "worktree", id });
      focusRect(cardRect(id), true, 1.1);
    },
    [cardRect, focusRect],
  );
  const focusDistrict = useCallback((id: string) => focusRect(districtRect(id), panelOpen, 1), [districtRect, focusRect, panelOpen]);
  const focusProject = useCallback(
    (id: string) => {
      setSelection({ kind: "project", id });
      focusRect(districtRect(id), true, 1);
    },
    [districtRect, focusRect],
  );
  /** From the panel: fly to what was picked there. */
  const select = useCallback(
    (sel: Selection) => {
      if (sel?.kind === "agent") focusAgent(sel.id);
      else if (sel?.kind === "worktree") focusWorktree(sel.id);
      else if (sel?.kind === "project") focusProject(sel.id);
      else if (sel?.kind === "group") focusGroup(sel.id);
      else setSelection(sel);
    },
    [focusAgent, focusWorktree, focusProject, focusGroup],
  );

  // Something made from the map: once nebula reports it, go to it.
  const [made, setMade] = useState<(Made & { at: number }) | null>(null);
  const onCreated = useCallback((m: Made) => setMade({ ...m, at: Date.now() }), []);
  useEffect(() => {
    if (!made || !tree) return;
    const there =
      made.kind === "agent"
        ? tree.agents.some((a) => a.id === made.id)
        : made.kind === "worktree"
          ? tree.worktrees.some((w) => w.id === made.id) && cardRect(made.id) !== null
          : made.kind === "group"
            ? tree.groups.some((g) => g.id === made.id && (g.kind === "task" || frames.has(made.id)))
            : tree.projects.some((p) => p.id === made.id) && districtRect(made.id) !== null;
    if (there) {
      setMade(null);
      select({ kind: made.kind, id: made.id });
      if (made.note) toast(made.note, true);
      return;
    }
    const t = setTimeout(() => {
      setMade(null);
      toast("It was made, but nebula hasn't shown it yet", true);
    }, Math.max(0, made.at + 20_000 - Date.now()));
    return () => clearTimeout(t);
  }, [made, tree, cardRect, districtRect, frames, select, toast]);

  /** `n`: a new session where you're looking. */
  const newSession = useCallback(
    (place?: Place) => {
      if (place) return setSelection({ kind: "new", ...place });
      const sel = selection;
      const worktree =
        sel?.kind === "worktree" ? sel.id : sel?.kind === "agent" ? tree?.agents.find((a) => a.id === sel.id)?.worktree_id : undefined;
      // On a task's panel: a session for that task.
      const task = sel?.kind === "group" && tree?.groups.some((g) => g.id === sel.id && g.kind === "task") ? sel.id : undefined;
      setSelection({ kind: "new", worktree, project: sel?.kind === "project" ? sel.id : undefined, task });
    },
    [selection, tree],
  );
  /** `t`: a terminal in the checkout you're on, as nebula's `t` opens one. */
  const openTerminal = useCallback(() => {
    const sel = selection;
    const worktree =
      sel?.kind === "worktree"
        ? sel.id
        : sel?.kind === "agent"
          ? tree?.agents.find((a) => a.id === sel.id)?.worktree_id
          : sel?.kind === "project"
            ? tree?.worktrees.find((w) => w.project_id === sel.id && w.is_main)?.id
            : undefined;
    if (worktree) setSelection({ kind: "worktree", id: worktree, terminal: Date.now() });
    else toast("Pick a branch or a session first, for its terminal");
  }, [selection, tree, toast]);
  const newSessionRef = useRef(newSession);
  newSessionRef.current = newSession;
  const onNew = useCallback((place: Place) => newSessionRef.current(place), []);

  // Right-click or long-press on the map: that thing's actions, there.
  const [menu, setMenu] = useState<MenuTarget | null>(null);
  const onMenu = useCallback<OpenMenu>((target, x, y) => setMenu({ ...target, x, y }), []);
  const closeMenu = useCallback(() => setMenu(null), []);
  const [overlap, setOverlap] = useState<{ worktreeId: string; x: number; y: number } | null>(null);
  const onOverlap = useCallback<OpenOverlap>((worktreeId, x, y) => setOverlap({ worktreeId, x, y }), []);
  const closeOverlap = useCallback(() => setOverlap(null), []);
  const onArchived = useCallback(
    (ids: string[], text: string) => {
      // The panel follows a session it was showing to its branch.
      const sel = selectionRef.current;
      if (sel?.kind === "agent" && ids.includes(sel.id)) {
        const worktree = tree?.agents.find((a) => a.id === sel.id)?.worktree_id;
        setSelection(worktree ? { kind: "worktree", id: worktree } : null);
      }
      toast(text, false, {
        label: "Undo",
        run: () => restoreAll(ids).catch(() => toast("Couldn't restore them", true)),
      });
    },
    [tree, toast],
  );

  // First visit on this screen: show everything.
  const framed = useRef(restored);
  useEffect(() => {
    if (!framed.current && positions && shown.length > 0) {
      framed.current = true;
      fitAll(false);
    }
  }, [positions, shown.length, fitAll]);
  useEffect(() => {
    if (refit > 0) fitAll();
  }, [refit]);

  // `?agent=<id>`: open on that session (one just started elsewhere), once
  // the tree has it.
  const [params, setParams] = useSearchParams();
  const arriving = params.get("agent");
  useEffect(() => {
    if (!arriving || !positions || !tree?.agents.some((a) => a.id === arriving)) return;
    framed.current = true;
    focusAgent(arriving);
    setParams({}, { replace: true });
  }, [arriving, positions, tree, focusAgent, setParams]);

  /** `.` and `,`: the next session that wants you, or of one heat. */
  const jump = useCallback(
    (step: 1 | -1, heat?: Heat) => {
      if (!tree) return;
      // Only what's on the map: the HUD counts the same.
      const list = attentionOrder(tree).filter((a) => shownWorktrees.has(a.worktree_id) && (!heat || heatOf(a) === heat));
      if (list.length === 0) {
        const where = isFiltering(filter) ? " on the map" : "";
        toast(heat ? `Nothing ${HEAT_LOOK[heat].label}${where}` : `Nothing needs you${where} right now`);
        return;
      }
      const current =
        selection?.kind === "agent" ? selection.id : selection?.kind === "group" ? tree.groups.find((g) => g.id === selection.id)?.orchestrator : null;
      const at = current ? list.findIndex((a) => a.id === current) : -1;
      const next = at === -1 ? (step === 1 ? 0 : list.length - 1) : (at + step + list.length) % list.length;
      focusAgent(list[next].id);
    },
    [tree, shownWorktrees, filter, selection, focusAgent, toast],
  );

  // -- panning, zooming, moving projects --

  const canvas = useRef<HTMLDivElement>(null);
  const pan = useRef<{ x: number; y: number; cam: Camera; moved: boolean } | null>(null);
  const swallowClick = useRef(false);

  const onPointerDown = (e: ReactPointerEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("input, textarea")) return;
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

  const onGrab = useCallback(
    (e: ReactPointerEvent, projectId: string) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      const start = positionsRef.current?.[projectId];
      if (!start) return;
      const sx = e.clientX;
      const sy = e.clientY;
      let moved = false;
      const move = (ev: PointerEvent) => {
        if (!moved && Math.hypot(ev.clientX - sx, ev.clientY - sy) < 4) return;
        moved = true;
        const k = camRef.current.k;
        setSaved((s) => ({
          ...(s ?? {}),
          [projectId]: { x: Math.round(start.x + (ev.clientX - sx) / k), y: Math.round(start.y + (ev.clientY - sy) / k) },
        }));
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        if (moved) {
          swallowClick.current = true;
          setDirty((d) => d + 1);
        }
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    },
    [camRef],
  );

  /** Dragging a group's header moves all of its projects. */
  const onGrabGroup = useCallback(
    (e: ReactPointerEvent, groupId: string) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      const members = groupsRef.current.find((g) => g.group.id === groupId)?.members ?? [];
      const start = members
        .map((m) => [m.project.id, positionsRef.current?.[m.project.id]] as const)
        .filter((entry): entry is readonly [string, { x: number; y: number }] => Boolean(entry[1]));
      if (start.length === 0) return;
      const sx = e.clientX;
      const sy = e.clientY;
      let moved = false;
      const move = (ev: PointerEvent) => {
        if (!moved && Math.hypot(ev.clientX - sx, ev.clientY - sy) < 4) return;
        moved = true;
        const k = camRef.current.k;
        const dx = (ev.clientX - sx) / k;
        const dy = (ev.clientY - sy) / k;
        setSaved((s) => ({
          ...(s ?? {}),
          ...Object.fromEntries(start.map(([id, p]) => [id, { x: Math.round(p.x + dx), y: Math.round(p.y + dy) }])),
        }));
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        if (moved) {
          swallowClick.current = true;
          setDirty((d) => d + 1);
        }
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    },
    [camRef],
  );
  const focusGroupRef = useRef(focusGroup);
  focusGroupRef.current = focusGroup;
  const onFocusGroup = useCallback((id: string) => focusGroupRef.current(id), []);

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

  const zoomBy = useCallback(
    (factor: number) => {
      const v = view(panelOpen);
      flyTo(zoomAt(camRef.current, v.w / 2, v.h / 2, factor), center(v), 200);
    },
    [view, panelOpen, flyTo, camRef],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (target.closest("input, textarea, select, [contenteditable=true]")) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      switch (e.key) {
        case "/":
          e.preventDefault();
          setSearching(true);
          break;
        case "n":
          e.preventDefault();
          newSession();
          break;
        case "t":
          e.preventDefault();
          openTerminal();
          break;
        case ".":
          jump(1);
          break;
        case ",":
          jump(-1);
          break;
        case "f":
        case "0":
          fitAll();
          break;
        case "h":
          setFilter({ ...filter, hideEmpty: !filter.hideEmpty });
          toast(filter.hideEmpty ? "Showing empty projects" : "Hiding projects with no sessions");
          break;
        case "+":
        case "=":
          zoomBy(1.4);
          break;
        case "-":
          zoomBy(1 / 1.4);
          break;
        case "Escape":
          if (searching) setSearching(false);
          else setSelection(null);
          break;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [jump, fitAll, zoomBy, searching, newSession, openTerminal, filter, setFilter, toast]);

  /** Selecting on the map keeps the camera where it is, unless the thing
   * picked would sit under the inspector or off screen: then it slides
   * just enough to show it. */
  const reveal = (sel: Selection) => {
    if (!sel || !tree) return;
    let rect: Rect | null = null;
    if (sel.kind === "project") {
      // A region can be bigger than the screen: show its name.
      const d = districtRect(sel.id);
      rect = d && { ...d, w: Math.min(d.w, 600), h: 70 };
    } else if (sel.kind === "group") {
      const f = frames.get(sel.id);
      rect = f ? { ...f, w: Math.min(f.w, 700), h: GROUP_HEAD } : taskRect(sel.id);
    } else if (sel.kind === "worktree" || sel.kind === "agent") {
      const worktreeId = sel.kind === "worktree" ? sel.id : tree.agents.find((a) => a.id === sel.id)?.worktree_id;
      rect = worktreeId ? cardRect(worktreeId) : null;
    }
    if (!rect) return;
    const c = camRef.current;
    const v = view(true);
    const margin = 24;
    const sx = rect.x * c.k + c.x;
    const sy = rect.y * c.k + c.y;
    const sw = rect.w * c.k;
    const sh = rect.h * c.k;
    let dx = 0;
    let dy = 0;
    if (sx + sw > v.w - margin) dx = v.w - margin - (sx + sw);
    if (sx + dx < margin) dx = margin - sx;
    if (sy + sh > v.h - margin) dy = v.h - margin - (sy + sh);
    if (sy + dy < margin + 56) dy = margin + 56 - sy;
    if (dx || dy) flyTo({ ...c, x: c.x + dx, y: c.y + dy }, undefined, 300);
  };
  const revealRef = useRef(reveal);
  revealRef.current = reveal;
  const onResize = useCallback((width: number, done: boolean) => {
    setPanelWidth(width, done);
    panelWidthRef.current = width;
    if (!done) return;
    // A wider panel may now cover what's selected.
    revealRef.current(selectionRef.current);
  }, [setPanelWidth]);
  const onSelect = useCallback((sel: Selection) => {
    setSelection(sel);
    if (wide()) revealRef.current(sel);
  }, []);
  const onSelectGroup = useCallback((id: string) => onSelect({ kind: "group", id }), [onSelect]);

  // -- drawing --

  let step = 32 * cam.k;
  while (step < 18) step *= 2;
  const worldStyle = {
    transform: `translate(${cam.x}px, ${cam.y}px) scale(${cam.k})`,
    transformOrigin: "0 0",
    "--k": cam.k,
  } as CSSProperties;

  const totals = useMemo(() => {
    const t: Record<Heat, number> = { needs: 0, running: 0, done: 0, background: 0, idle: 0 };
    for (const n of shown) for (const h of Object.keys(t) as Heat[]) t[h] += n.counts[h];
    return t;
  }, [shown]);
  const busy = useMemo(() => longRunning(shown.flatMap((n) => n.worktrees.flatMap((w) => w.agents)), now), [shown, now]);

  return (
    <div className="fixed inset-0 overflow-hidden bg-bg select-none">
      <div
        ref={canvas}
        className="absolute inset-0 cursor-default touch-none"
        style={{
          backgroundImage: "radial-gradient(circle, var(--line) 1.3px, transparent 1.5px)",
          backgroundSize: `${step}px ${step}px`,
          backgroundPosition: `${cam.x}px ${cam.y}px`,
        }}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onClickCapture={(e) => {
          if (swallowClick.current) {
            swallowClick.current = false;
            e.stopPropagation();
            e.preventDefault();
          }
        }}
        onDoubleClick={(e) => e.target === canvas.current && fitAll()}
      >
        <div className="absolute top-0 left-0" style={worldStyle}>
          {groups.map((g) => {
            const frame = frames.get(g.group.id);
            const onMap = g.members.some((m) => shown.some((n) => n.project.id === m.project.id));
            return (
              frame &&
              onMap && (
                <GroupFrame
                  key={g.group.id}
                  node={g}
                  frame={frame}
                  detail={detail}
                  selected={selection?.kind === "group" && selection.id === g.group.id}
                  onSelect={onSelectGroup}
                  onGrab={onGrabGroup}
                  onFocus={onFocusGroup}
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
                ghost={!visible.has(n.project.id)}
                detail={detail}
                selection={selection}
                leads={leads}
                now={now}
                onSelect={onSelect}
                onNew={onNew}
                onMenu={onMenu}
                onOverlap={onOverlap}
                onGrab={onGrab}
                onFocus={focusDistrict}
              />
            ))}
          <LinkLines links={links} hubs={hubs} focus={linkFocus} onSelect={onSelectGroup} />
        </div>
      </div>

      <Hud
        totals={totals}
        busy={busy}
        onJump={(h) => jump(1, h)}
        onSearch={() => setSearching(true)}
        onNewSession={() => newSession()}
        onAddProject={() => setSelection({ kind: "add-project" })}
        onNewGroup={() => setSelection({ kind: "new-group" })}
        onNewTask={() => setSelection({ kind: "new-task" })}
        filterButton={
          <FilterButton
            filter={filter}
            onChange={setFilter}
            known={knownLabels}
            empty={nodes.filter(isEmpty).length}
            hidden={hiddenNodes.length}
            hiddenNeeds={hiddenNodes.reduce((sum, n) => sum + (pinned.has(n.project.id) ? 0 : n.counts.needs), 0)}
          />
        }
      />

      {tree && <TaskDock tree={tree} selected={selection?.kind === "group" ? selection.id : selection?.kind === "new" ? (selection.task ?? null) : null} onPick={focusGroup} />}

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
      <p className="pointer-events-none absolute bottom-4 left-1/2 hidden -translate-x-1/2 text-xs text-muted xl:block">
        drag to pan · wheel to zoom · <Kbd>/</Kbd> find · <Kbd>.</Kbd> next that wants you · <Kbd>n</Kbd> new session · drag a project's name to move it
      </p>

      {(!online || (tree && !tree.connected)) && (
        <div className="absolute top-3 left-1/2 -translate-x-1/2 rounded-full bg-amber/15 px-3 py-1.5 text-xs text-amber shadow">
          {!online ? "Reconnecting to your PC…" : "nebula isn't running on your PC"}
        </div>
      )}
      {!tree && <p className="absolute inset-0 grid place-items-center text-sm text-muted">Loading the map…</p>}
      {positions && nodes.length > 0 && shown.length === 0 && (
        <div className="pointer-events-none absolute inset-0 grid place-items-center">
          <div className="pointer-events-auto flex flex-col items-center gap-3 rounded-2xl border border-line bg-surface/90 px-6 py-5 text-center shadow-lg backdrop-blur">
            <p className="text-sm text-muted">
              The filter hides all {nodes.length === 1 ? "the project" : `${nodes.length} projects`}.
            </p>
            <button onClick={() => setFilter({ hideEmpty: false, labels: [] })} className="h-8 rounded-lg bg-surface-2 px-3 text-sm font-medium hover:bg-line">
              Show every project
            </button>
          </div>
        </div>
      )}

      {tree && selection && (
        <Inspector
          tree={tree}
          selection={selection}
          width={panelWidth}
          labels={labels}
          knownLabels={labelNames}
          onLabels={setProjectLabels}
          onResize={onResize}
          onSelect={select}
          onCreated={onCreated}
          onClose={() => setSelection(null)}
        />
      )}
      {tree && searching && (
        <Search
          tree={tree}
          onClose={() => setSearching(false)}
          onPick={(pick) => {
            setSearching(false);
            if (pick.kind === "agent") focusAgent(pick.id);
            else if (pick.kind === "worktree") focusWorktree(pick.id);
            else if (pick.kind === "group") focusGroup(pick.id);
            // One the filter hides shows while it's selected.
            else if (visible.has(pick.id)) focusDistrict(pick.id);
            else focusProject(pick.id);
          }}
        />
      )}

      {tree && overlap && (
        <OverlapPopup
          key={`${overlap.worktreeId}:${overlap.x}:${overlap.y}`}
          tree={tree}
          worktreeId={overlap.worktreeId}
          x={overlap.x}
          y={overlap.y}
          onSelect={select}
          onClose={closeOverlap}
        />
      )}

      {tree && menu && (
        <MapMenu
          key={`${menu.kind}:${menu.id}:${menu.x}:${menu.y}`}
          tree={tree}
          target={menu}
          onSelect={select}
          onNew={onNew}
          onArchived={onArchived}
          onError={(text) => toast(text, true)}
          onClose={closeMenu}
        />
      )}

      <div className="pointer-events-none absolute bottom-16 left-3 z-40 flex flex-col gap-2">
        {toasts.map((t) => (
          <div key={t.id} className={`flex items-center gap-3 rounded-lg px-3 py-2 text-sm shadow-lg ${t.error ? "bg-red text-white" : "bg-text text-bg"}`}>
            {t.text}
            {t.action && (
              <button
                onClick={() => {
                  t.action!.run();
                  setToasts((all) => all.filter((x) => x.id !== t.id));
                }}
                className="pointer-events-auto font-semibold underline underline-offset-2"
              >
                {t.action.label}
              </button>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}

/** The project a selection is in. */
function projectOf(sel: Selection, tree: Tree | null): string | undefined {
  if (!sel || !tree) return undefined;
  const ofWorktree = (id?: string) => tree.worktrees.find((w) => w.id === id)?.project_id;
  switch (sel.kind) {
    case "project":
      return sel.id;
    case "worktree":
      return ofWorktree(sel.id);
    case "agent":
      return ofWorktree(tree.agents.find((a) => a.id === sel.id)?.worktree_id);
    case "new":
      return sel.project ?? ofWorktree(sel.worktree);
    default:
      return undefined;
  }
}

function Kbd({ children }: { children: string }) {
  return <kbd className="rounded border border-line bg-surface px-1 font-mono text-[11px]">{children}</kbd>;
}

function IconButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button onClick={onClick} title={label} aria-label={label} className="grid size-8 place-items-center rounded-lg hover:bg-surface-2">
      <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        {children}
      </svg>
    </button>
  );
}

function Hud({
  totals,
  busy,
  onJump,
  onSearch,
  onNewSession,
  onAddProject,
  onNewGroup,
  onNewTask,
  filterButton,
}: {
  totals: Record<Heat, number>;
  /** Working sessions likely to keep at it for a while yet. */
  busy: number;
  onJump: (h: Heat) => void;
  onSearch: () => void;
  onNewSession: () => void;
  onAddProject: () => void;
  onNewGroup: () => void;
  onNewTask: () => void;
  filterButton: ReactNode;
}) {
  const shown = (["needs", "running", "done", "background"] as const).filter((h) => totals[h] > 0);
  const navigate = useNavigate();
  return (
    <div className="absolute top-3 left-3 flex max-w-[calc(100vw-1.5rem)] items-center gap-1 rounded-2xl border border-line bg-surface/90 p-1.5 whitespace-nowrap shadow-lg backdrop-blur sm:pl-3">
      <span className="mr-1 hidden font-semibold sm:inline">nebula map</span>
      {shown.length === 0 && <span className="px-2 text-sm text-muted">all quiet</span>}
      {shown.map((h) => (
        <button
          key={h}
          onClick={() => onJump(h)}
          title={`Go to the next session that's ${HEAT_LOOK[h].label === "need you" ? "waiting on you" : HEAT_LOOK[h].label}`}
          className={`flex items-center gap-1.5 rounded-lg px-2 py-1 text-sm font-medium hover:bg-surface-2 ${HEAT_LOOK[h].text}`}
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
      ))}
      <span className="mx-1 h-5 w-px bg-line" />
      <Menu
        label="New…"
        align="left"
        buttonClass="flex items-center gap-1 rounded-lg px-2 py-1 text-sm font-medium text-accent hover:bg-surface-2"
        button={
          <>
            <Plus className="size-3.5" /> New
          </>
        }
        items={[
          { label: "New session", hint: "Where you're looking, or pick a place", keys: "N", onClick: onNewSession },
          { label: "Add a project", hint: "A repo on disk, or a new empty one", onClick: onAddProject },
          { label: "Task orchestrator", hint: "An orchestrator of its own for one piece of work", onClick: onNewTask },
          { label: "Group projects", hint: "Plan a feature across repos, with an orchestrator", onClick: onNewGroup },
          { label: "Link a machine", hint: "Another computer's sessions, here too", onClick: () => navigate("/settings#machines") },
        ]}
      />
      <button onClick={onSearch} title="Find (/)" className="flex items-center gap-1.5 rounded-lg px-2 py-1 text-sm text-muted hover:bg-surface-2">
        <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
          <circle cx="11" cy="11" r="7" />
          <path d="M20 20l-3.5-3.5" />
        </svg>
        <Kbd>/</Kbd>
      </button>
      {filterButton}
      <Link to="/issues?from=map" className="rounded-lg px-2 py-1 text-sm text-muted hover:bg-surface-2" title="Open GitHub issues, to start sessions on">
        Issues
      </Link>
      <Link to="/prs?from=map" className="rounded-lg px-2 py-1 text-sm text-muted hover:bg-surface-2" title="Open pull requests, to review">
        Pull requests
      </Link>
      <Link to="/tidy?from=map" className="rounded-lg px-2 py-1 text-sm text-muted hover:bg-surface-2" title="Archive what's done with, and clean up merged worktrees">
        Tidy
      </Link>
      <DecisionsMapLink />
      <Link to="/" className="rounded-lg px-2 py-1 text-sm text-muted hover:bg-surface-2" title="The phone view">
        Inbox
      </Link>
    </div>
  );
}

type Pick = { kind: "agent" | "worktree" | "project" | "group"; id: string };

interface SearchItem extends Pick {
  label: string;
  sub: string;
  hay: string;
  rank: number;
  agent?: Tree["agents"][number];
}

/** `/`: find a session, a branch or a project, and fly there. */
function Search({ tree, onPick, onClose }: { tree: Tree; onPick: (p: Pick) => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const items = useMemo<SearchItem[]>(() => {
    const projectName = new Map(tree.projects.map((p) => [p.id, p.name]));
    const worktree = new Map(tree.worktrees.map((w) => [w.id, w]));
    const out: SearchItem[] = [];
    for (const a of tree.agents) {
      const w = worktree.get(a.worktree_id);
      const project = w ? (projectName.get(w.project_id) ?? "") : "";
      const sub = w && !w.is_main ? `${project} · ${w.branch}` : project;
      out.push({ kind: "agent", id: a.id, label: a.name, sub, hay: `${a.name} ${sub}`.toLowerCase(), rank: HEAT_RANK[heatOf(a)], agent: a });
    }
    for (const w of tree.worktrees) {
      if (w.is_main) continue;
      const project = projectName.get(w.project_id) ?? "";
      out.push({ kind: "worktree", id: w.id, label: w.branch, sub: `${project} · branch`, hay: `${w.branch} ${project}`.toLowerCase(), rank: 4 });
    }
    const hidden = new Set(tree.groups.map((g) => g.orchestrator_project));
    for (const p of tree.projects) {
      if (hidden.has(p.id)) continue;
      out.push({ kind: "project", id: p.id, label: p.name, sub: "project", hay: p.name.toLowerCase(), rank: 5 });
    }
    for (const g of tree.groups) {
      const names = groupProjects(tree, g);
      const task = g.kind === "task";
      const sub = task ? `task orchestrator · ${names.join(" + ") || "any project"}` : `group · ${names.join(" + ")}`;
      out.push({ kind: "group", id: g.id, label: g.name, sub, hay: `${g.name} ${names.join(" ")} ${task ? "task orchestrator" : "group"}`.toLowerCase(), rank: 5 });
    }
    return out;
  }, [tree]);

  const results = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const hits = words.length
      ? items.filter((i) => words.every((w) => i.hay.includes(w)))
      : items.filter((i) => i.kind === "agent" && i.rank < 3);
    return hits
      .sort((a, b) => (words.length && a.label.toLowerCase().startsWith(words[0]) ? -1 : 0) - (words.length && b.label.toLowerCase().startsWith(words[0]) ? -1 : 0) || a.rank - b.rank || (b.agent?.status_changed_at ?? 0) - (a.agent?.status_changed_at ?? 0))
      .slice(0, 9);
  }, [items, query]);

  useEffect(() => setAt(0), [query]);

  return (
    <div className="absolute inset-0 z-40 bg-bg/40" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="mx-auto mt-[12vh] w-[min(560px,92vw)] overflow-hidden rounded-2xl border border-line bg-surface shadow-2xl">
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            else if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) {
              e.preventDefault();
              setAt((i) => Math.min(results.length - 1, i + 1));
            } else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) {
              e.preventDefault();
              setAt((i) => Math.max(0, i - 1));
            } else if (e.key === "Enter" && results[at]) onPick(results[at]);
          }}
          placeholder="Find a session, branch, project or group…"
          className="w-full border-b border-line bg-transparent px-4 py-3.5 text-base outline-none placeholder:text-muted"
        />
        <ul className="max-h-[50vh] overflow-y-auto py-1">
          {!query && results.length > 0 && <li className="px-4 pt-1.5 pb-1 text-xs text-muted">Wanting you now</li>}
          {results.map((r, i) => (
            <li key={`${r.kind}:${r.id}`}>
              <button
                onMouseEnter={() => setAt(i)}
                onClick={() => onPick(r)}
                className={`flex w-full items-center gap-3 px-4 py-2 text-left ${i === at ? "bg-surface-2" : ""}`}
              >
                {r.agent ? (
                  <Dot agent={r.agent} />
                ) : r.kind === "group" ? (
                  <GroupIcon className="size-3 text-accent" />
                ) : (
                  <span className="grid size-2.5 place-items-center text-[10px] text-muted">{r.kind === "project" ? "▣" : "⑂"}</span>
                )}
                <span className="min-w-0 flex-1 truncate text-sm">{r.label}</span>
                <span className="max-w-[45%] shrink-0 truncate text-xs text-muted">{r.sub}</span>
              </button>
            </li>
          ))}
          {results.length === 0 && <li className="px-4 py-3 text-sm text-muted">{query ? "Nothing matches." : "Nothing wants you right now."}</li>}
        </ul>
      </div>
    </div>
  );
}
