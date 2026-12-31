import { useEffect, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { backgroundOf, inBackground, type Agent } from "../api";
import { useLive } from "../tree";

/** Nebula's own card colors: red asks, blue is an unread finish, amber is working.
 * Green, which nebula doesn't show, is a turn that ended with agents or
 * shells still at work. */
export function statusLook(agent: Pick<Agent, "status" | "unseen" | "background">) {
  const background = inBackground(agent);
  if (background && !(agent.status === "finished" && agent.unseen)) {
    return { label: "In background", dot: "bg-green work-spin work-green", edge: "border-l-green", text: "text-green" };
  }
  switch (agent.status) {
    case "needs_feedback":
      return { label: "Needs you", dot: "bg-red", edge: "border-l-red", text: "text-red" };
    case "running":
      return { label: "Working", dot: "bg-amber work-spin", edge: "border-l-amber", text: "text-amber" };
    case "finished":
      return agent.unseen
        ? { label: "Done", dot: background ? "bg-blue work-spin work-green" : "bg-blue", edge: "border-l-blue", text: "text-blue" }
        : { label: "Idle", dot: "bg-muted/50", edge: "border-l-line", text: "text-muted" };
    case "fresh":
      return { label: "New", dot: "bg-muted/50", edge: "border-l-line", text: "text-muted" };
    case "terminated":
      return { label: "Exited", dot: "bg-muted/30", edge: "border-l-line", text: "text-muted" };
    case "disconnected":
      return { label: "Disconnected", dot: "bg-muted/30", edge: "border-l-line", text: "text-muted" };
  }
}

export function StatusDot({ agent }: { agent: Pick<Agent, "status" | "unseen" | "background"> }) {
  return <span className={`inline-block size-2.5 shrink-0 rounded-full ${statusLook(agent).dot}`} title={backgroundOf(agent)?.title} />;
}

/** "1 agent · 2 shells" in green, when its turn is over and they're not. */
export function BackgroundNote({ agent, className = "text-xs" }: { agent: Pick<Agent, "status" | "background">; className?: string }) {
  const work = inBackground(agent) ? backgroundOf(agent) : null;
  if (!work) return null;
  return (
    <span className={`shrink-0 text-green ${className}`} title={work.title}>
      {work.text}
    </span>
  );
}

/** Re-renders every `ms`, for relative times. */
export function useNow(ms = 30_000) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(t);
  }, [ms]);
  return now;
}

export function Header({
  title,
  back,
  right,
  below,
}: {
  title: ReactNode;
  /** A back button: to the inbox, or to this path. */
  back?: boolean | string;
  right?: ReactNode;
  below?: ReactNode;
}) {
  return (
    <header className="sticky top-0 z-10 border-b border-line bg-bg/90 backdrop-blur">
      <div className="flex h-14 items-center gap-2 px-4">
        {back && (
          <Link to={typeof back === "string" ? back : "/"} className="-ml-2 grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Back">
            <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="2">
              <path d="M15 18l-6-6 6-6" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
          </Link>
        )}
        <div className="min-w-0 flex-1">{title}</div>
        {right}
      </div>
      {below}
      <ConnectionBar />
    </header>
  );
}

function ConnectionBar() {
  const { tree, online } = useLive();
  if (!online)
    return <div className="bg-amber/15 px-4 py-1.5 text-xs text-amber">Reconnecting to your PC…</div>;
  if (tree && !tree.connected)
    return <div className="bg-red/15 px-4 py-1.5 text-xs text-red">nebula isn't running on your PC</div>;
  return null;
}

export function Button({
  children,
  onClick,
  kind = "primary",
  disabled,
  type = "button",
}: {
  children: ReactNode;
  onClick?: () => void;
  kind?: "primary" | "quiet";
  disabled?: boolean;
  type?: "button" | "submit";
}) {
  const look =
    kind === "primary"
      ? "bg-accent text-white dark:text-bg active:opacity-80"
      : "bg-surface-2 text-text active:bg-line";
  return (
    <button
      type={type}
      onClick={onClick}
      disabled={disabled}
      className={`h-10 rounded-lg px-4 text-sm font-medium disabled:opacity-50 ${look}`}
    >
      {children}
    </button>
  );
}

export function Card({ children, className = "" }: { children: ReactNode; className?: string }) {
  return <div className={`rounded-xl border border-line bg-surface p-4 ${className}`}>{children}</div>;
}

export function BellIcon({ off, className }: { off?: boolean; className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9" />
      <path d="M10.3 21a1.94 1.94 0 0 0 3.4 0" />
      {off && <path d="M3 3l18 18" />}
    </svg>
  );
}

/** A worktree's RUN TERMINAL at work: three green bars bouncing. Size it
 * with a class; the bars fill the box. */
export function RunBars({ className = "size-3", title }: { className?: string; title?: string }) {
  return (
    <span className={`run-bars inline-flex shrink-0 items-end gap-[15%] ${className}`} title={title} role={title ? "img" : undefined} aria-label={title}>
      <span />
      <span />
      <span />
    </span>
  );
}

export function HourglassIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
      <path d="M6 3h12M6 21h12" />
      <path d="M7 3c0 5 10 6 10 9s-10 4-10 9M17 3c0 5-10 6-10 9s10 4 10 9" />
    </svg>
  );
}

export function ProjectsLink() {
  return (
    <Link to="/projects" className="grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Projects">
      <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="1.8">
        <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" strokeLinejoin="round" />
      </svg>
    </Link>
  );
}

/** Open pull requests, to review. */
export function PullRequestsLink({ projectId }: { projectId?: string }) {
  return (
    <Link to={projectId ? `/prs?project=${projectId}` : "/prs"} className="grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Pull requests">
      <PullRequestIcon className="size-5" />
    </Link>
  );
}

export function PullRequestIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="6" cy="6" r="2.5" />
      <circle cx="6" cy="18" r="2.5" />
      <circle cx="18" cy="18" r="2.5" />
      <path d="M6 8.5v7M18 15.5V10a3 3 0 0 0-3-3h-4M13 4.5 10.5 7 13 9.5" />
    </svg>
  );
}

/** Open GitHub issues, to start sessions on. */
export function IssuesLink() {
  return (
    <Link to="/issues" className="grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Issues">
      <IssueIcon className="size-5" />
    </Link>
  );
}

export function IssueIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.8">
      <circle cx="12" cy="12" r="8.5" />
      <circle cx="12" cy="12" r="1.6" fill="currentColor" stroke="none" />
    </svg>
  );
}

/** A project's notes, to jot down what's next. */
export function NotesLink() {
  return (
    <Link to="/notes" className="grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Notes">
      <NotesIcon className="size-5" />
    </Link>
  );
}

export function NotesIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M6 3h9l4 4v13a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z" />
      <path d="M9 10h6M9 14h6M9 18h3" />
    </svg>
  );
}

/** The map of every project — made for the PC's big screen. */
export function MapLink() {
  return (
    <Link to="/map" className="grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Map">
      <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round">
        <path d="M9 4 3 6.5v13.5l6-2.5 6 2.5 6-2.5V4l-6 2.5z" />
        <path d="M9 4v13.5M15 6.5V20" />
      </svg>
    </Link>
  );
}

/** What's being worked on as an animation, to leave up on a screen. */
export function KitchenLink({ className = "" }: { className?: string }) {
  return (
    <Link to="/kitchen" className={`size-10 place-items-center rounded-full active:bg-surface-2 ${className || "grid"}`} aria-label="Kitchen" title="Kitchen: what's cooking, to leave up on a screen">
      <PotIcon className="size-5" />
    </Link>
  );
}

export function PotIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 11h14v6a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3zM2.5 13H5M19 13h2.5" />
      <path d="M9 7.5q-1.5-1.5 0-3M14 7.5q-1.5-1.5 0-3" />
    </svg>
  );
}

export function GearLink() {
  return (
    <Link to="/settings" className="-mr-2 grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Settings">
      <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="1.8">
        <circle cx="12" cy="12" r="3" />
        <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
      </svg>
    </Link>
  );
}
