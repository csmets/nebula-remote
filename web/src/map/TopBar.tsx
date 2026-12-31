import { useEffect, useRef, type ReactNode, type RefObject } from "react";
import { Link, useNavigate } from "react-router";
import { DecisionsMapLink, useDecisionCount } from "../decisions/Decisions";
import { PotIcon } from "../components/ui";
import type { Hit } from "./cards";
import { VIEWS, type View } from "./nav";
import { Dot, DotsIcon, GroupIcon, PlusIcon } from "./parts";
import { Menu } from "./panel";

/** What the map can make. */
export interface Makes {
  onNewSession: () => void;
  onAddProject: () => void;
  onNewTask: () => void;
  onNewGroup: () => void;
}

/** What else can be made than a session. */
function useMakeItems({ onAddProject, onNewTask, onNewGroup }: Makes) {
  const navigate = useNavigate();
  return [
    { label: "Add a project", hint: "A repo on disk, or a new empty one", onClick: onAddProject },
    { label: "Task orchestrator", hint: "An orchestrator of its own for one piece of work", onClick: onNewTask },
    { label: "Group projects", hint: "Plan a feature across repos, with an orchestrator", onClick: onNewGroup },
    { label: "Link a machine", hint: "Another computer's sessions, here too", onClick: () => navigate("/settings#machines") },
  ];
}

const link = "flex items-center rounded-lg px-2 py-1.5 text-sm whitespace-nowrap text-muted hover:bg-surface-2 hover:text-text";

/** The bar across a wide screen: where you are, how it's arranged, finding
 * things, the other pages, and New. */
export function DesktopBar({
  place,
  onHome,
  view,
  onView,
  search,
  makes,
}: {
  /** The project or orchestrator filling the map. */
  place: string | null;
  onHome: () => void;
  view: View;
  onView: (view: View) => void;
  search: ReactNode;
  makes: Makes;
}) {
  const items = useMakeItems(makes);
  return (
    <header className="relative z-30 hidden h-14 shrink-0 items-center gap-3 border-b border-line bg-surface px-4 lg:flex">
      <nav aria-label="Where you are" className="flex min-w-0 items-center gap-2 text-[15px] font-semibold whitespace-nowrap xl:w-[276px] xl:shrink-0">
        <button onClick={onHome} aria-current={place === null ? "page" : undefined} className="py-1.5 hover:underline">
          Everything
        </button>
        {place !== null && (
          <>
            <span className="font-normal text-muted">/</span>
            <span className="max-w-44 min-w-0 truncate" aria-current="page">
              {place}
            </span>
          </>
        )}
      </nav>
      <ViewSwitch view={view} onView={onView} />
      <div className="max-w-[420px] min-w-32 flex-1">{search}</div>
      <nav aria-label="Other pages" className="ml-auto flex items-center">
        <Link to="/" className={link} title="What wants you, as your phone shows it">
          Inbox
        </Link>
        <Link to="/issues?from=map" className={link} title="Open GitHub issues, to start sessions on">
          Issues
        </Link>
        <Link to="/prs?from=map" className={link} title="Open pull requests, to review">
          Pull requests
        </Link>
        <DecisionsMapLink />
        <Link to="/tidy?from=map" className={link} title="Archive what's done with, and clean up merged worktrees">
          Tidy
        </Link>
        <Link to="/kitchen" className={link} aria-label="Kitchen" title="Kitchen: what's cooking, to leave up on a screen (K)">
          <PotIcon className="size-5" />
        </Link>
      </nav>
      <div className="flex shrink-0 items-center">
        <button
          onClick={makes.onNewSession}
          title="New session, where you're looking (N)"
          className="h-[34px] rounded-l-lg bg-accent pr-2.5 pl-3.5 text-sm font-semibold whitespace-nowrap text-white hover:opacity-90 dark:text-bg"
        >
          New session
        </button>
        <Menu
          label="New: a project, a task…"
          buttonClass="ml-px grid h-[34px] w-8 place-items-center rounded-r-lg bg-accent text-white hover:opacity-90 dark:text-bg"
          button={
            <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
              <path d="M6 9l6 6 6-6" />
            </svg>
          }
          items={items}
        />
      </div>
    </header>
  );
}

/** The bar on a phone: back to the inbox, to the map, to where you are on it. It
 * stays up over an open session, so each is always one tap away. */
export function PhoneBar({
  needs,
  place,
  onMap,
  onPlace,
  makes,
}: {
  /** Sessions waiting on you, on the way back to them. */
  needs: number;
  /** The project or orchestrator filling the map. */
  place: string | null;
  onMap: () => void;
  onPlace: () => void;
  makes: Makes;
}) {
  const navigate = useNavigate();
  const decisions = useDecisionCount();
  const items = useMakeItems(makes);
  const crumb = "flex h-11 min-w-0 items-center gap-1.5 rounded-lg px-2 text-[15px] font-semibold active:bg-surface-2";
  const icon = "grid size-11 place-items-center rounded-lg active:bg-surface-2";
  return (
    <header className="relative z-30 flex h-[52px] shrink-0 items-center border-b border-line bg-surface px-1.5 lg:hidden">
      <nav aria-label="Where you are" className="flex min-w-0 flex-1 items-center whitespace-nowrap">
        <Link to="/" className={`${crumb} shrink-0 pl-1 font-medium text-accent`} aria-label={needs ? `Inbox: ${needs === 1 ? "1 session needs" : `${needs} sessions need`} you` : "Inbox"}>
          <svg viewBox="0 0 24 24" className="size-[18px]" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="M15 18l-6-6 6-6" />
          </svg>
          Inbox
          {needs > 0 && <span className="min-w-5 rounded-full bg-red px-1.5 text-center text-xs leading-5 font-bold text-white dark:text-bg">{needs}</span>}
        </Link>
        <span className="text-muted">/</span>
        <button onClick={onMap} className={`${crumb} shrink-0`}>
          Map
        </button>
        {place !== null && (
          <>
            <span className="text-muted">/</span>
            <button onClick={onPlace} className={crumb}>
              <span className="truncate">{place}</span>
            </button>
          </>
        )}
      </nav>
      <button onClick={makes.onNewSession} aria-label="New session" className={`${icon} text-accent`}>
        <PlusIcon className="size-[22px]" />
      </button>
      <Menu
        label="More"
        buttonClass={icon}
        button={<DotsIcon className="size-5" />}
        items={[
          { label: "Issues", onClick: () => navigate("/issues?from=map") },
          { label: "Pull requests", onClick: () => navigate("/prs?from=map") },
          { label: decisions > 0 ? `Decisions (${decisions})` : "Decisions", onClick: () => navigate("/decisions?from=map") },
          { label: "Tidy", hint: "Archive what's done with", onClick: () => navigate("/tidy?from=map") },
          { label: "Kitchen", hint: "What's cooking, to leave up on a screen", onClick: () => navigate("/kitchen") },
          ...items,
        ]}
      />
    </header>
  );
}

const VIEW_HINT: Record<View, string> = {
  canvas: "Every project where you put it (V)",
  projects: "What's going on, project by project (V)",
  tasks: "What's going on, task by task",
};

/** The canvas, or the lists: by project, or by task. */
export function ViewSwitch({ view, onView }: { view: View; onView: (view: View) => void }) {
  return (
    <div role="group" aria-label="View" className="flex shrink-0 gap-0.5 rounded-[9px] bg-surface-2 p-[3px]">
      {VIEWS.map((v) => (
        <button
          key={v}
          onClick={() => onView(v)}
          aria-pressed={v === view}
          title={VIEW_HINT[v]}
          className={`h-[34px] rounded-[7px] px-2 text-sm font-medium capitalize lg:h-7 lg:px-3 ${v === view ? "bg-surface shadow-sm" : "text-muted hover:text-text"}`}
        >
          {v}
        </button>
      ))}
    </div>
  );
}

/** Find a session, branch, project or task: the map narrows to it as you
 * type. Enter opens the best match; ↓ and ↑ pick another. */
export function SearchField({
  input,
  query,
  onQuery,
  onStep,
  onEnter,
}: {
  input?: RefObject<HTMLInputElement | null>;
  query: string;
  onQuery: (query: string) => void;
  onStep: (by: 1 | -1) => void;
  onEnter: () => void;
}) {
  return (
    <label className="flex h-10 w-full min-w-0 items-center gap-2 rounded-[9px] border border-line bg-bg px-2.5 focus-within:border-accent lg:h-[34px]">
      <svg viewBox="0 0 24 24" className="size-[15px] shrink-0 text-muted" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" aria-hidden>
        <circle cx="11" cy="11" r="7" />
        <path d="M20 20l-3.5-3.5" />
      </svg>
      <input
        ref={input}
        value={query}
        onChange={(e) => onQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            onQuery("");
            e.currentTarget.blur();
          } else if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) {
            e.preventDefault();
            onStep(1);
          } else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) {
            e.preventDefault();
            onStep(-1);
          } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.currentTarget.blur();
            onEnter();
          }
        }}
        enterKeyHint="go"
        autoComplete="off"
        spellCheck={false}
        data-1p-ignore
        data-lpignore="true"
        aria-label="Find a session, branch or task"
        placeholder="Find a session, branch or task"
        className="min-w-0 flex-1 bg-transparent text-base text-ellipsis outline-none placeholder:text-muted lg:text-sm"
      />
      {query ? (
        <button type="button" onClick={() => onQuery("")} aria-label="Clear the search" className="-mr-1.5 grid size-8 place-items-center text-muted hover:text-text lg:size-6">
          <svg viewBox="0 0 24 24" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden>
            <path d="M6 6l12 12M18 6L6 18" />
          </svg>
        </button>
      ) : (
        <kbd className="hidden rounded border border-line px-1.5 font-mono text-xs text-muted lg:inline">/</kbd>
      )}
    </label>
  );
}

/** What a search came to, under its field: for the canvas, which has no list
 * to narrow. */
export function HitList({ hits, at, query, onPick }: { hits: Hit[]; at: number; query: string; onPick: (hit: Hit) => void }) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    list.current?.children[at]?.scrollIntoView({ block: "nearest" });
  }, [at]);
  return (
    <div className="absolute top-full right-0 z-40 mt-1.5 w-[min(560px,calc(100vw-1.5rem))] overflow-hidden rounded-xl border border-line bg-surface shadow-2xl lg:right-auto lg:left-0">
      {hits.length === 0 && (
        <p role="status" className="px-4 py-3 text-sm text-muted">
          Nothing with “{query}”.
        </p>
      )}
      <ul ref={list} aria-label="Found" className="max-h-[50vh] overflow-y-auto py-1 empty:hidden">
        {hits.slice(0, MOST_HITS).map((h, i) => (
          <li key={`${h.kind}:${h.id}`}>
            <button onClick={() => onPick(h)} aria-current={i === at || undefined} className={`flex min-h-11 w-full items-center gap-3 px-4 py-2 text-left hover:bg-surface-2 lg:min-h-0 ${i === at ? "bg-surface-2" : ""}`}>
              {h.agent ? (
                <Dot agent={h.agent} />
              ) : h.kind === "group" ? (
                <GroupIcon className="-mx-0.5 size-3.5 text-accent" />
              ) : (
                <span className="grid size-2.5 place-items-center text-[10px] text-muted">{h.kind === "project" ? "▣" : "⑂"}</span>
              )}
              <span className="min-w-0 flex-1 truncate text-sm">{h.label}</span>
              <span className="max-w-[45%] shrink-0 truncate text-xs text-muted">{h.sub}</span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** More than this, and typing another letter beats scrolling. */
export const MOST_HITS = 30;
