import { useEffect, useRef, useState } from "react";
import { Link, NavLink, useNavigate } from "react-router";
import { api, apiPath, errorText, placeOf, type Agent } from "../api";
import { codeUrl } from "../code/url";
import { issueNumber } from "../issues/Issues";
import { useLive } from "../tree";
import { StatusDot } from "./ui";

export function SessionTitle({ agent }: { agent: Agent }) {
  const { tree } = useLive();
  const { project, branch, isMain } = placeOf(tree!, agent);
  const issue = issueNumber(agent.issue_url);
  const projectId = tree?.worktrees.find((w) => w.id === agent.worktree_id)?.project_id;
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-2">
        <StatusDot agent={agent} />
        <span className="truncate font-semibold">{agent.name}</span>
      </div>
      <div className="truncate text-xs text-muted">
        {project}
        {!isMain && <span className="font-mono"> · {branch}</span>}
        {agent.led_by && ` · for ${agent.led_by.task} on ${agent.led_by.machine}`}
        {issue !== null && projectId && (
          <>
            {" · "}
            <Link to={`/issues/${projectId}/${issue}`} className="text-accent">
              issue #{issue}
            </Link>
          </>
        )}
      </div>
    </div>
  );
}

export function SessionTabs({ id }: { id: string }) {
  const worktreeId = useLive().tree?.agents.find((a) => a.id === id)?.worktree_id;
  const tab = ({ isActive }: { isActive: boolean }) =>
    `flex-1 py-2 text-center text-sm font-medium border-b-2 ${isActive ? "border-accent text-text" : "border-transparent text-muted"}`;
  return (
    <nav className="flex px-4">
      <NavLink to={`/s/${id}`} end className={tab} replace>
        Chat
      </NavLink>
      <NavLink to={`/s/${id}/changes`} className={tab} replace>
        Changes
      </NavLink>
      <NavLink to={`/s/${id}/terminal`} className={tab} replace>
        Terminal
      </NavLink>
      {worktreeId && (
        <Link to={codeUrl(worktreeId, { agent: id })} className={tab({ isActive: false })}>
          Code
        </Link>
      )}
    </nav>
  );
}

/** Interrupt, restart, archive — the session-level actions. */
export function SessionMenu({ agent }: { agent: Agent }) {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const navigate = useNavigate();
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => ref.current?.contains(e.target as Node) || setOpen(false);
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, [open]);

  const act = (path: "keys" | "restart" | "archive" | "take-back", confirmText?: string, body?: unknown, after?: () => void) => async () => {
    if (confirmText && !confirm(confirmText)) return;
    setOpen(false);
    setError(null);
    try {
      await api(apiPath`/api/agents/${agent.id}/${path}`, { method: "POST", body });
      after?.();
    } catch (e) {
      setError(errorText(e));
    }
  };

  const item = "block w-full px-4 py-3 text-left text-sm active:bg-surface-2";
  return (
    <div ref={ref} className="relative -mr-2">
      <button onClick={() => setOpen(!open)} className="grid size-10 place-items-center rounded-full active:bg-surface-2" aria-label="Session actions">
        <svg viewBox="0 0 24 24" className="size-5" fill="currentColor">
          <circle cx="5" cy="12" r="1.8" />
          <circle cx="12" cy="12" r="1.8" />
          <circle cx="19" cy="12" r="1.8" />
        </svg>
      </button>
      {open && (
        <div className="absolute top-11 right-0 z-20 w-56 overflow-hidden rounded-xl border border-line bg-surface shadow-lg">
          {agent.status === "running" && (
            <button className={item} onClick={act("keys", undefined, { data: "\u001b" })}>
              Interrupt
              <div className="text-xs text-muted">Stops the current turn (Esc)</div>
            </button>
          )}
          {agent.led_by && (
            <button className={item} onClick={act("take-back")}>
              Take it back from {agent.led_by.machine}
              <div className="text-xs text-muted">Its orchestrator can't read or message it any more</div>
            </button>
          )}
          <button className={item} onClick={act("restart", `Restart “${agent.name}”? Its CLI is killed and resumed.`)}>
            Restart session
          </button>
          <button
            className={`${item} text-red`}
            onClick={act("archive", `Archive “${agent.name}”?`, undefined, () => navigate("/", { replace: true }))}
          >
            Archive session
          </button>
        </div>
      )}
      {error && (
        <div className="absolute top-11 right-0 z-20 w-64 rounded-lg bg-red/15 p-3 text-xs text-red" onClick={() => setError(null)}>
          {error}
        </div>
      )}
    </div>
  );
}
