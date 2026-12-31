import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { api, type Machine, type Tree } from "../api";
import { useStoredWidth } from "../components/resize";
import { useNow } from "../components/ui";
import { OverlapPopup } from "../overlaps/Overlaps";
import { useLive } from "../tree";
import { Plus, type Made } from "./Actions";
import { restoreAll } from "./Archived";
import { Canvas, type Flight } from "./canvas/Canvas";
import { buildCards, buildTeams, cardOf, find, onOneMachine, teamIdOf, type Hit } from "./cards";
import { FilterRow, isFiltering, passes, readLabels, useMapFilter, type Labels, type MapFilter } from "./Filter";
import { Inspector, PANEL_DEFAULT } from "./Inspector";
import { MapMenu, type MenuTarget } from "./MapMenu";
import { attentionOrder, groupOfOrchestrator, heatOf, type Heat } from "./model";
import { keepView, useSpot, wide, type Spot, type View } from "./nav";
import { Overview, type Hands } from "./Overview";
import { HEAT_LOOK, type OpenMenu, type OpenOverlap, type Place, type Selection } from "./parts";
import { ProjectScreen } from "./ProjectScreen";
import { Rail } from "./Rail";
import { buildRows } from "./rows";
import { TasksView } from "./TasksView";
import { DesktopBar, HitList, MOST_HITS, PhoneBar, SearchField, ViewSwitch, type Makes } from "./TopBar";

const NONE: Machine[] = [];

/** Every project and session at a glance, and each up close, with what's open
 * on the right. Either on a canvas you arrange yourself, or in lists: what
 * wants you on the left, the projects or the tasks in the middle. On a
 * phone, one column, with what's open over it. */
export function MapPage() {
  const { tree, online } = useLive();
  const navigate = useNavigate();
  const now = useNow(15_000);
  const [spot, go] = useSpot();
  const { view, selection } = spot;
  const onCanvas = view === "canvas";
  // Where the canvas goes next: set with whatever is picked.
  const [flight, setFlight] = useState<Flight | null>(null);
  const fly = useCallback((to: Flight["to"], how: Flight["how"] = "fly") => setFlight({ to, how, at: Date.now() }), []);

  // -- labels, kept on the PC so every screen has the same --

  const [labels, setLabels] = useState<Labels | null>(null);
  const [labelsDirty, setLabelsDirty] = useState(0);
  // Until they're read they can't be edited: a save sends them all, and would
  // drop the ones it never saw. So one that fails is tried again.
  useEffect(() => {
    let timer: number | undefined;
    let gone = false;
    const load = () =>
      api<{ labels?: unknown }>("/api/map/layout").then(
        (l) => !gone && setLabels(readLabels(l.labels)),
        () => {
          if (!gone) timer = window.setTimeout(load, 5000);
        },
      );
    load();
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }, []);
  // The server keeps what a save leaves out.
  useEffect(() => {
    if (labelsDirty === 0 || !labels) return;
    const t = setTimeout(() => api("/api/map/layout", { body: { version: 1, labels } }).catch(() => toast("Couldn't save the labels", true)), 300);
    return () => clearTimeout(t);
  }, [labelsDirty]);

  // -- what there is --

  const rows = useMemo(() => (tree ? buildRows(tree) : []), [tree]);
  const cards = useMemo(() => (tree ? buildCards(tree, rows, labels ?? {}) : []), [tree, rows, labels]);
  const teams = useMemo(() => (tree ? buildTeams(tree, rows) : []), [tree, rows]);
  /** The project filling the map. */
  const project = useMemo(() => (spot.project ? cardOf(cards, spot.project) : undefined), [cards, spot.project]);
  /** The orchestrator whose sessions do. */
  const team = useMemo(() => (view === "projects" && !spot.project && teams.find((t) => t.id === spot.team)) || null, [teams, view, spot.project, spot.team]);

  /** Labels a project, on every machine it's on: they're one card. */
  const setProjectLabels = useCallback(
    (projectId: string, list: string[]) => {
      const ids = cardOf(cards, projectId)?.projects.map((p) => p.id) ?? [projectId];
      setLabels((all) => {
        const next = { ...all };
        for (const id of ids) {
          if (list.length > 0) next[id] = list;
          else delete next[id];
        }
        return next;
      });
      setLabelsDirty((d) => d + 1);
    },
    [cards],
  );
  /** Each project's labels as its card has them. */
  const cardLabels = useMemo(() => (labels ? Object.fromEntries(cards.flatMap((c) => c.projects.map((p) => [p.id, c.labels]))) : null), [labels, cards]);
  /** Every label on a project still in nebula, with how many have it. */
  const knownLabels = useMemo(() => {
    const count = new Map<string, number>();
    for (const c of cards) for (const l of c.labels) count.set(l, (count.get(l) ?? 0) + 1);
    return [...count].sort(([a], [b]) => a.localeCompare(b));
  }, [cards]);
  const labelNames = useMemo(() => knownLabels.map(([l]) => l), [knownLabels]);

  // -- which of it shows --

  const [stored, storeFilter] = useMapFilter();
  /** A new filter frames what it leaves on the canvas. */
  const setFilter = useCallback(
    (f: MapFilter) => {
      storeFilter(f);
      fly("everything");
    },
    [storeFilter, fly],
  );
  const machines = tree?.machines ?? NONE;
  // A machine that was unlinked and a label no project has (or none yet, as
  // they load) can't be picked off, so they don't count.
  const filter = useMemo(
    () => ({
      ...stored,
      labels: stored.labels.filter((l) => labelNames.includes(l)),
      machine: machines.some((m) => m.id === stored.machine) || stored.machine === "" ? stored.machine : null,
    }),
    [stored, machines, labelNames],
  );
  const filtering = isFiltering(filter);
  // What's selected stays on the map, so nothing vanishes from under you.
  const pinned = useMemo(() => cardOf(cards, projectOf(selection, tree))?.id, [cards, selection, tree]);
  const shown = useMemo(
    () => cards.filter((c) => passes(c, filter) || c.id === pinned).map((c) => (tree && filter.machine !== null ? onOneMachine(tree, c, filter.machine) : c)),
    [cards, filter, pinned, tree],
  );
  const shownRows = useMemo(() => (filtering ? shown.flatMap((c) => c.rows) : rows), [filtering, shown, rows]);
  const hiddenNeeds = useMemo(() => {
    const there = new Set(shownRows.map((r) => r.agent.id));
    return rows.filter((r) => r.heat === "needs" && !there.has(r.agent.id)).length;
  }, [rows, shownRows]);
  // Picking labels or a machine leaves the orchestrators with work there.
  const shownTeams = useMemo(() => {
    if (filter.labels.length === 0 && filter.machine === null) return teams;
    const there = new Set(shownRows.map((r) => r.agent.id));
    const projects = new Set(shown.flatMap((c) => c.projects.map((p) => p.id)));
    return teams.filter((t) => !t.group || t.workers.some((r) => there.has(r.agent.id)) || (t.leader && there.has(t.leader.id)) || t.group.projects.some((id) => projects.has(id)));
  }, [teams, filter, shown, shownRows]);

  // -- finding --

  const [query, setQueryState] = useState("");
  const [at, setAt] = useState(0);
  const setQuery = useCallback((q: string) => {
    setQueryState(q);
    setAt(0);
  }, []);
  const found = useMemo(() => (query.trim() ? find(cards, teams, query) : null), [cards, teams, query]);
  const hitAt = found ? Math.min(at, found.hits.length - 1, onCanvas ? MOST_HITS - 1 : Infinity) : 0;
  const hit = found?.hits[hitAt];
  const desktopSearch = useRef<HTMLInputElement>(null);
  const phoneSearch = useRef<HTMLInputElement>(null);

  // -- toasts --

  type Toast = { id: number; text: string; error?: boolean; action?: { label: string; run: () => void } };
  const [toasts, setToasts] = useState<Toast[]>([]);
  const toast = useCallback((text: string, error?: boolean, action?: Toast["action"]) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-2), { id, text, error, action }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), error || action ? 6000 : 2500);
  }, []);

  // -- going places --

  /** `panel`: opens it even where that covers the map. */
  const select = useCallback(
    (sel: Selection, { panel = false, how = "fly" }: { panel?: boolean; how?: Flight["how"] } = {}) => {
      if (sel?.kind === "agent" && tree) {
        // A group's orchestrator is its group's panel.
        const group = groupOfOrchestrator(tree, sel.id);
        if (group) return select({ kind: "group", id: group.id }, { panel, how });
      }
      fly(sel, how);
      if (onCanvas) {
        setQuery("");
        return go({ selection: sel });
      }
      if (sel?.kind === "group" && view === "projects") {
        // The sessions linked to it fill the map, with its chat beside them.
        // On a phone that would cover them: it's a tap away.
        setQuery("");
        return go({ team: sel.id, project: null, selection: panel || wide() ? sel : null });
      }
      if (sel?.kind === "agent") {
        // Out of the orchestrator's sessions, for one that isn't among them.
        const works = tree && teamIdOf(tree, rows, sel.id);
        return go((s) => ({ selection: sel, team: s.team === works ? s.team : null }));
      }
      if (sel?.kind !== "project") return go({ selection: sel });
      setQuery("");
      const card = cardOf(cards, sel.id);
      const id = card?.id ?? sel.id;
      if (sel.issue !== undefined || sel.tab) return go({ project: id, selection: sel });
      // Into the project. What's open stays beside it when it's the
      // project's and there's room: on a phone it would cover it.
      const own = (s: Selection) => (s?.kind === "agent" || s?.kind === "worktree") && card?.projects.some((p) => p.id === projectOf(s, tree));
      go((s) => ({ project: id, selection: wide() && own(s.selection) ? s.selection : null }));
    },
    [tree, rows, cards, view, onCanvas, go, fly, setQuery],
  );
  const openAgent = useCallback((id: string) => select({ kind: "agent", id }), [select]);
  const openTeam = useCallback((id: string) => select({ kind: "group", id }, { panel: true }), [select]);
  /** Something clicked on the canvas: it's in view already, or nearly. */
  const pick = useCallback((sel: Selection) => select(sel, { how: "reveal" }), [select]);
  const onFind = useCallback((sel: Selection) => select(sel), [select]);
  const close = useCallback(() => go({ selection: null }), [go]);
  const goHome = useCallback(() => {
    setQuery("");
    // On a phone what's open covers the map: going to it closes that.
    // An orchestrator's own panel goes with its sessions.
    go((s) => ({ team: null, project: null, selection: wide() && !(s.selection?.kind === "group" && s.selection.id === s.team) ? s.selection : null }));
    // On the canvas that's all of it, but for what a phone was showing over it.
    if (wide() || !selection) fly("everything");
  }, [selection, go, fly, setQuery]);
  const lastList = useRef<View>("projects");
  if (!onCanvas) lastList.current = view;
  /** The same things another way: what you were on, you're on there too. */
  const setView = useCallback(
    (v: View) => {
      keepView(v);
      setQuery("");
      const on: Selection = selection ?? (v !== "canvas" ? null : spot.project ? { kind: "project", id: spot.project } : spot.team ? { kind: "group", id: spot.team } : null);
      if (v === "canvas" && on && wide()) fly(on);
      else setFlight(null);
      go({ view: v, project: null, team: v === "projects" && on?.kind === "group" ? on.id : null, selection: wide() ? on : selection });
    },
    [selection, spot, go, fly, setQuery],
  );

  const openHit = useCallback(
    (h: Hit | undefined) => {
      if (!h) return;
      setQuery("");
      select({ kind: h.kind, id: h.id });
    },
    [select, setQuery],
  );

  // Something made from the map: once nebula reports it, go to it.
  const [made, setMade] = useState<(Made & { at: number }) | null>(null);
  const onCreated = useCallback((m: Made) => setMade({ ...m, at: Date.now() }), []);
  useEffect(() => {
    if (!made || !tree) return;
    const all: { id: string }[] = { agent: tree.agents, worktree: tree.worktrees, group: tree.groups, project: tree.projects }[made.kind];
    if (all.some((x) => x.id === made.id)) {
      setMade(null);
      select({ kind: made.kind, id: made.id }, { panel: true });
      if (made.note) toast(made.note, true);
      return;
    }
    const t = setTimeout(
      () => {
        setMade(null);
        toast("It was made, but nebula hasn't shown it yet", true);
      },
      Math.max(0, made.at + 20_000 - Date.now()),
    );
    return () => clearTimeout(t);
  }, [made, tree, select, toast]);

  /** `n`: a new session where you're looking. */
  const newSession = useCallback(
    (place?: Place & { task?: string }) => {
      if (place) return go({ selection: { kind: "new", ...place } });
      const sel = selection;
      const worktree = worktreeOf(sel, tree);
      // On a task's panel: a session for that task.
      const task = sel?.kind === "group" && tree?.groups.some((g) => g.id === sel.id && g.kind === "task") ? sel.id : undefined;
      const inProject = sel?.kind === "project" ? sel.id : !worktree && !task ? project?.project.id : undefined;
      go({ selection: { kind: "new", worktree, project: inProject, task } });
    },
    [selection, tree, project, go],
  );
  /** `t`: a terminal in the checkout you're on, as nebula's `t` opens one. */
  const openTerminal = useCallback(() => {
    const root = selection?.kind === "project" ? selection.id : project?.project.id;
    const worktree = worktreeOf(selection, tree) ?? tree?.worktrees.find((w) => w.project_id === root && w.is_main)?.id;
    if (worktree) go({ selection: { kind: "worktree", id: worktree, terminal: Date.now() } });
    else toast("Pick a branch or a session first, for its terminal");
  }, [selection, tree, project, go, toast]);

  // Right-click on something, or its ⋯: its actions, there.
  const [menu, setMenu] = useState<MenuTarget | null>(null);
  const onMenu = useCallback<OpenMenu>((target, x, y) => setMenu({ ...target, x, y }), []);
  const closeMenu = useCallback(() => setMenu(null), []);
  const [overlap, setOverlap] = useState<{ worktreeId: string; x: number; y: number } | null>(null);
  const onOverlap = useCallback<OpenOverlap>((worktreeId, x, y) => setOverlap({ worktreeId, x, y }), []);
  const closeOverlap = useCallback(() => setOverlap(null), []);
  const onArchived = useCallback(
    (ids: string[], text: string) => {
      // The panel follows a session it was showing to its branch.
      go(({ selection: sel }) => {
        const worktree = sel?.kind === "agent" && ids.includes(sel.id) ? worktreeOf(sel, tree) : undefined;
        return worktree ? { selection: { kind: "worktree", id: worktree } } : {};
      });
      toast(text, false, {
        label: "Undo",
        run: () => restoreAll(ids).catch(() => toast("Couldn't restore them", true)),
      });
    },
    [tree, go, toast],
  );

  // `?agent=<id>`: open on that session (one just started elsewhere), once
  // the tree has it.
  const [params] = useSearchParams();
  const arriving = params.get("agent");
  useEffect(() => {
    if (!arriving || !tree?.agents.some((a) => a.id === arriving)) return;
    const group = groupOfOrchestrator(tree, arriving);
    const sel: Selection = group ? { kind: "group", id: group.id } : { kind: "agent", id: arriving };
    fly(sel);
    go((s) => ({ selection: sel, team: group && s.view === "projects" ? group.id : null, project: group ? null : s.project }), true);
  }, [arriving, tree, go, fly]);

  /** `.` and `,`: the next session that wants you, or that's in one state,
   * as the left list has them. */
  const jump = useCallback(
    (step: 1 | -1, heat?: Heat) => {
      if (!tree) return;
      const list = attentionOrder(tree).filter((a) => !heat || heatOf(a) === heat);
      if (list.length === 0) return toast(heat ? `Nothing ${HEAT_LOOK[heat].label}` : "Nothing needs you right now");
      const current = selection?.kind === "agent" ? selection.id : selection?.kind === "group" ? tree.groups.find((g) => g.id === selection.id)?.orchestrator : null;
      const from = current ? list.findIndex((a) => a.id === current) : -1;
      openAgent(list[from === -1 ? (step === 1 ? 0 : list.length - 1) : (from + step + list.length) % list.length].id);
    },
    [tree, selection, openAgent, toast],
  );

  const onJump = useCallback((heat: Heat) => jump(1, heat), [jump]);
  const clearQuery = useCallback(() => setQuery(""), [setQuery]);
  const onError = useCallback((text: string) => toast(text, true), [toast]);

  const onKey = (e: KeyboardEvent) => {
    if ((e.target as HTMLElement).closest("input, textarea, select, [contenteditable=true]")) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    switch (e.key) {
      case "/":
        e.preventDefault();
        (wide() ? desktopSearch : phoneSearch).current?.focus();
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
      case "h":
        if (onCanvas) {
          setFilter({ ...filter, hideEmpty: !filter.hideEmpty });
          toast(filter.hideEmpty ? "Showing empty projects" : "Hiding projects with no sessions");
        } else {
          setFilter({ ...filter, hideQuiet: !filter.hideQuiet });
          toast(filter.hideQuiet ? "Showing quiet projects" : "Hiding quiet projects");
        }
        break;
      case "v":
        setView(onCanvas ? lastList.current : "canvas");
        break;
      case "k":
        navigate("/kitchen");
        break;
      case "Escape":
        if (query) setQuery("");
        else if (selection) close();
        else if (spot.project) go({ project: null });
        else if (spot.team) go({ team: null });
        break;
    }
  };
  const keys = useRef(onKey);
  keys.current = onKey;
  useEffect(() => {
    const on = (e: KeyboardEvent) => keys.current(e);
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, []);

  // -- pointing at things, and the lines that show who works for whom --

  const [pointed, setPointed] = useState<string | null>(null);
  const [pointedTeam, setPointedTeam] = useState<string | null>(null);
  // What Enter would open is pointed at too.
  const hover = pointed ?? (hit?.kind === "agent" ? hit.id : null);
  const [linksOn, setLinksOn] = useState(false);
  const focus = useMemo(() => {
    if (!tree) return null;
    const open = selection?.kind === "group" ? selection.id : teamIdOf(tree, rows, selection?.kind === "agent" ? selection.id : null);
    return pointedTeam ?? teamIdOf(tree, rows, pointed) ?? open;
  }, [tree, rows, selection, pointed, pointedTeam]);
  const [unfolded, setUnfolded] = useState<Set<string>>(new Set());
  const onUnfold = useCallback(
    (id: string) =>
      setUnfolded((all) => {
        const next = new Set(all);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    [],
  );

  // -- scrolling --

  const main = useRef<HTMLElement>(null);
  // Each screen keeps its place, so coming back out of a project finds the
  // map where it was.
  const screen = found ? "search" : (spot.project ?? team?.id ?? view);
  const places = useRef(new Map<string, number>());
  useLayoutEffect(() => {
    if (main.current) main.current.scrollTop = found ? 0 : (places.current.get(screen) ?? 0);
  }, [screen]);
  // What's opened from the left list, or found, comes into view: the panel
  // opening beside it moves the cards too.
  const lit = selection?.kind === "agent" ? selection.id : hit?.kind === "agent" ? hit.id : null;
  useEffect(() => {
    if (lit && wide()) main.current?.querySelector(`[data-row="${CSS.escape(lit)}"]`)?.scrollIntoView({ block: "nearest" });
  }, [lit]);

  const [panelWidth, setPanelWidth] = useStoredWidth("map:panel-width", PANEL_DEFAULT);
  const onResize = (width: number, done: boolean) => {
    setPanelWidth(width, done);
    // A wider panel leaves the canvas less: what's open may be off it now.
    if (done) fly(selection, "reveal");
  };

  // -- drawing --

  const makes: Makes = {
    onNewSession: () => newSession(),
    onAddProject: () => go({ selection: { kind: "add-project" } }),
    onNewTask: () => go({ selection: { kind: "new-task", projects: project ? [project.project.id] : undefined } }),
    onNewGroup: () => go({ selection: { kind: "new-group", projects: project ? [project.project.id] : undefined } }),
  };
  const search = (input: typeof desktopSearch) => (
    <div className="relative">
      <SearchField
        input={input}
        query={query}
        onQuery={setQuery}
        onStep={(by) => found && setAt(Math.max(0, Math.min(found.hits.length - 1, hitAt + by)))}
        onEnter={() => openHit(hit)}
      />
      {onCanvas && found && <HitList hits={found.hits} at={hitAt} query={query.trim()} onPick={openHit} />}
    </div>
  );
  /** The project or orchestrator filling the map. */
  const place = spot.project ? (project?.name ?? "") : (team?.name ?? null);
  const needs = useMemo(() => tree?.agents.filter((a) => heatOf(a) === "needs").length ?? 0, [tree]);
  const active = useMemo(() => cards.filter((c) => c.id === project?.id || c.rows.some((r) => r.heat !== "idle")), [cards, project]);

  const notice = !online ? "Reconnecting to your PC…" : tree && !tree.connected ? "nebula isn't running on your PC" : null;

  let body: ReactNode = null;
  if (!tree) body = <p className="py-16 text-center text-sm text-muted">Loading the map…</p>;
  else {
    const hands: Hands = { tree, now, selection, hover, onSelect: onFind, onOpen: openAgent, onOpenTeam: openTeam, onNew: newSession, onMenu, onOverlap, onHover: setPointed };
    const overview = (what: Pick<Parameters<typeof Overview>[0], "cards" | "teams" | "team" | "searching">) => (
      <Overview hands={hands} {...what} everyCard={cards} onLeaveTeam={goHome} linksOn={linksOn} onLinksOn={setLinksOn} focus={focus} onHoverTeam={setPointedTeam} unfolded={unfolded} onUnfold={onUnfold} />
    );
    const tasks = (some: typeof rows, narrowed: boolean) => (
      <TasksView tree={tree} rows={some} all={rows} filtering={narrowed} now={now} selection={selection} onSelect={onFind} onNew={newSession} onMenu={onMenu} onHover={setPointed} />
    );
    if (onCanvas && (cards.length > 0 || teams.length > 0)) {
      body = (
        <Canvas
          tree={tree}
          now={now}
          selection={selection}
          flight={flight}
          labels={cardLabels}
          knownLabels={knownLabels}
          filter={filter}
          onFilter={setFilter}
          onPick={pick}
          onSelect={onFind}
          onNew={newSession}
          onMenu={onMenu}
          onOverlap={onOverlap}
          onJump={onJump}
          onTouch={clearQuery}
          onError={onError}
        />
      );
    } else if (found) {
      body = (
        <>
          <FoundLine hits={found.hits} hit={hit} query={query.trim()} onOpen={() => openHit(hit)} />
          {found.hits.length > 0 &&
            (view === "tasks" && !spot.project && found.rows.some((r) => r.team || r.heat !== "idle")
              ? tasks(found.rows, true)
              : overview({ cards: found.cards, teams: teams.filter((t) => found.teams.has(t.id)), team: null, searching: true }))}
        </>
      );
    } else if (spot.project) {
      body = project ? (
        <ProjectScreen
          key={project.id}
          hands={hands}
          card={project}
          cards={active}
          labels={cardLabels?.[project.project.id] ?? null}
          knownLabels={labelNames}
          onLabels={(l) => setProjectLabels(project.project.id, l)}
        />
      ) : (
        <Empty text="This project isn't in nebula any more." action="Show everything" onAction={goHome} />
      );
    } else if (cards.length === 0 && teams.length === 0) {
      body = <Empty text="No projects yet. Add a repo, and its sessions show here." action="Add a project" onAction={makes.onAddProject} />;
    } else {
      body = (
        <>
          <FilterRow filter={filter} onChange={setFilter} known={knownLabels} machines={machines} total={cards.length} shown={shown.length} hiddenNeeds={hiddenNeeds} />
          {filtering && shown.length === 0 && !team ? (
            <Empty text={`The filter hides all ${cards.length === 1 ? "the project" : `${cards.length} projects`}.`} action="Show every project" onAction={() => setFilter({ ...filter, labels: [], machine: null, hideQuiet: false })} />
          ) : view === "tasks" ? (
            tasks(shownRows, filter.labels.length > 0 || filter.machine !== null)
          ) : (
            overview({ cards: shown, teams: team && !shownTeams.includes(team) ? [...shownTeams, team] : shownTeams, team, searching: false })
          )}
        </>
      );
    }
  }

  return (
    <div className="fixed inset-0 flex flex-col overflow-hidden bg-bg pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]">
      <PhoneBar
        needs={needs}
        place={place}
        onMap={goHome}
        onPlace={() => {
          setQuery("");
          close();
        }}
        makes={makes}
      />
      <DesktopBar place={place} onHome={goHome} view={view} onView={setView} search={search(desktopSearch)} makes={makes} />
      <div className="relative flex min-h-0 flex-1">
        {!onCanvas && (
          <aside aria-label="Sessions that want you" className="hidden w-76 shrink-0 border-r border-line bg-surface lg:block">
            {tree && <Rail tree={tree} rows={rows} now={now} selected={openId(selection, tree)} onOpen={openAgent} onMenu={onMenu} onHover={setPointed} />}
          </aside>
        )}
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="relative z-20 flex shrink-0 items-center gap-2 border-b border-line bg-surface px-3 py-2 lg:hidden">
            <ViewSwitch view={view} onView={setView} />
            <div className="min-w-0 flex-1">{search(phoneSearch)}</div>
          </div>
          {notice && (
            <div role="status" className="shrink-0 bg-amber/15 px-3 py-1.5 text-center text-xs text-amber">
              {notice}
            </div>
          )}
          <main
            ref={main}
            onScroll={(e) => !found && places.current.set(screen, e.currentTarget.scrollTop)}
            className={onCanvas ? "relative min-h-0 flex-1" : "@container min-h-0 flex-1 overflow-y-auto pt-3 pr-3.5 pb-8 pl-[22px] lg:px-6 lg:pt-5"}
          >
            {body}
          </main>
        </div>
        {tree && selection && (
          <Inspector
            tree={tree}
            rows={rows}
            selection={selection}
            width={panelWidth}
            labels={cardLabels}
            knownLabels={labelNames}
            onLabels={setProjectLabels}
            onResize={onResize}
            onSelect={onFind}
            onCreated={onCreated}
            onClose={close}
          />
        )}
      </div>

      {tree && overlap && (
        <OverlapPopup
          key={`${overlap.worktreeId}:${overlap.x}:${overlap.y}`}
          tree={tree}
          worktreeId={overlap.worktreeId}
          x={overlap.x}
          y={overlap.y}
          onSelect={onFind}
          onClose={closeOverlap}
        />
      )}
      {tree && menu && (
        <MapMenu
          key={`${menu.kind}:${menu.id}:${menu.x}:${menu.y}`}
          tree={tree}
          target={menu}
          onSelect={onFind}
          onNew={newSession}
          onArchived={onArchived}
          onError={(text) => toast(text, true)}
          onClose={closeMenu}
        />
      )}

      <div role="status" className="pointer-events-none absolute inset-x-3 bottom-[calc(1rem+env(safe-area-inset-bottom))] z-40 flex flex-col items-center gap-2">
        {toasts.map((t) => (
          <div key={t.id} className={`flex max-w-full items-center gap-3 rounded-lg px-3 py-2 text-sm shadow-lg ${t.error ? "bg-red text-white" : "bg-text text-bg"}`}>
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

/** What a search came to, and what Enter opens. */
function FoundLine({ hits, hit, query, onOpen }: { hits: Hit[]; hit?: Hit; query: string; onOpen: () => void }) {
  const count = (kind: Hit["kind"], one: string, many: string) => {
    const n = hits.filter((h) => h.kind === kind).length;
    return n > 0 && `${n} ${n === 1 ? one : many}`;
  };
  const what = [count("agent", "session", "sessions"), count("worktree", "empty branch", "empty branches"), count("project", "project", "projects"), count("group", "task or group", "tasks or groups")].filter(Boolean);
  return (
    <p role="status" className="mb-5 flex flex-wrap items-center gap-x-3 gap-y-1 text-[13px] text-muted">
      <span>{what.length > 0 ? `${what.join(", ")} with “${query}”` : `Nothing with “${query}”.`}</span>
      {hit && (
        <button onClick={onOpen} className="flex min-h-10 min-w-0 items-center gap-1.5 hover:text-text lg:min-h-0">
          <kbd className="hidden rounded border border-line px-1.5 font-mono text-xs lg:inline">Enter</kbd> opens
          <span className="max-w-72 truncate font-medium text-text">{hit.label}</span>
        </button>
      )}
    </p>
  );
}

function Empty({ text, action, onAction }: { text: string; action: string; onAction: () => void }) {
  return (
    <div className="flex flex-col items-center gap-3 py-16 text-center">
      <p className="text-sm text-muted">{text}</p>
      <button onClick={onAction} className="flex h-10 items-center gap-1.5 rounded-lg bg-surface-2 px-3.5 text-sm font-medium hover:bg-line lg:h-9">
        {action === "Add a project" && <Plus className="size-3.5" />}
        {action}
      </button>
    </div>
  );
}

/** The session the panel is on: a group's panel is on its orchestrator. */
function openId(sel: Spot["selection"], tree: Tree): string | null {
  if (sel?.kind === "agent") return sel.id;
  const group = sel?.kind === "group" ? tree.groups.find((g) => g.id === sel.id) : undefined;
  return (!group?.lead && group?.orchestrator) || null;
}

/** The checkout a selection is in. */
function worktreeOf(sel: Selection, tree: Tree | null): string | undefined {
  if (sel?.kind === "worktree") return sel.id;
  if (sel?.kind === "agent") return tree?.agents.find((a) => a.id === sel.id)?.worktree_id;
  return undefined;
}

/** The project a selection is in. */
function projectOf(sel: Selection, tree: Tree | null): string | undefined {
  if (!sel || !tree) return undefined;
  if (sel.kind === "project") return sel.id;
  if (sel.kind === "new" && sel.project) return sel.project;
  const worktree = sel.kind === "new" ? sel.worktree : worktreeOf(sel, tree);
  return tree.worktrees.find((w) => w.id === worktree)?.project_id;
}
