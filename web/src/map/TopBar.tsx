import type { ReactNode, RefObject } from "react";
import { Link, useNavigate } from "react-router";
import { DecisionsMapLink, useDecisionCount } from "../decisions/Decisions";
import { DotsIcon, PlusIcon } from "./parts";
import { Menu } from "./panel";

export type View = "projects" | "tasks";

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
  project,
  onHome,
  view,
  onView,
  search,
  makes,
}: {
  /** The project filling the map. */
  project: string | null;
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
        <button onClick={onHome} aria-current={project === null ? "page" : undefined} className="py-1.5 hover:underline">
          Everything
        </button>
        {project !== null && (
          <>
            <span className="font-normal text-muted">/</span>
            <span className="max-w-44 min-w-0 truncate" aria-current="page">
              {project}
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

/** The bar on a phone: back to the inbox, to the map, to the project. It
 * stays up over an open session, so each is always one tap away. */
export function PhoneBar({
  needs,
  project,
  onMap,
  onProject,
  makes,
}: {
  /** Sessions waiting on you, on the way back to them. */
  needs: number;
  project: string | null;
  onMap: () => void;
  onProject: () => void;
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
        {project !== null && (
          <>
            <span className="text-muted">/</span>
            <button onClick={onProject} className={crumb}>
              <span className="truncate">{project}</span>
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
          ...items,
        ]}
      />
    </header>
  );
}

/** By project, or by task. */
export function ViewSwitch({ view, onView }: { view: View; onView: (view: View) => void }) {
  return (
    <div role="group" aria-label="Arrange by" className="flex shrink-0 gap-0.5 rounded-[9px] bg-surface-2 p-[3px]">
      {(["projects", "tasks"] as const).map((v) => (
        <button
          key={v}
          onClick={() => onView(v)}
          aria-pressed={v === view}
          className={`h-[34px] rounded-[7px] px-3 text-sm font-medium capitalize lg:h-7 lg:px-3.5 ${v === view ? "bg-surface shadow-sm" : "text-muted hover:text-text"}`}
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
