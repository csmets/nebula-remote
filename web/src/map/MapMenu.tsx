import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { api, apiPath, errorText, setProjectMuted, taskLedBy, type Tree, type WorktreeCheck } from "../api";
import { DeleteConfirm } from "../pages/Projects";
import { archivable, archiveAll, archivedIn } from "./Archived";
import { ColorPicker, colorName } from "./colors";
import type { Place, Selection } from "./parts";
import { leadItem } from "./Actions";
import { Confirm, RenameField, useEscape, type MenuItem } from "./panel";

/** What was right-clicked (or long-pressed) on the map, and where. */
export type MenuTarget = { kind: "agent" | "worktree" | "project"; id: string; x: number; y: number };

type Mode = "menu" | "rename" | "restart" | "remove" | "delete" | "color";

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** Opens the color picker for a worktree, or a session's worktree. */
const colorItem = (color: string | null, onClick: () => void, ofSession = false): MenuItem => ({
  label: ofSession ? (color ? "Change its worktree's color…" : "Color its worktree…") : color ? "Change color…" : "Color…",
  hint: color ? `Now ${colorName(color)}` : "Shows worktrees that belong together as one",
  onClick,
});

/** Nebula's actions for a session, a checkout or a project, right where it
 * sits on the map. */
export function MapMenu({
  tree,
  target,
  onSelect,
  onNew,
  onArchived,
  onError,
  onClose,
}: {
  tree: Tree;
  target: MenuTarget;
  onSelect: (sel: Selection) => void;
  onNew: (place: Place) => void;
  /** Archived from the menu: say so, with an undo. */
  onArchived: (ids: string[], text: string) => void;
  onError: (text: string) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<Mode>("menu");
  const [check, setCheck] = useState<WorktreeCheck | "checking">("checking");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Kept on screen: flipped above the pointer, or left of it, when it
  // would run off an edge.
  const [pos, setPos] = useState({ left: target.x, top: target.y });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const left = target.x + width + 8 > window.innerWidth ? Math.max(8, target.x - width) : target.x;
    const top = target.y + height + 8 > window.innerHeight ? Math.max(8, Math.min(target.y, window.innerHeight - 8) - height) : target.y;
    setPos({ left, top });
  }, [target.x, target.y, mode, check, error]);

  // A click elsewhere, or moving the map under it, closes it.
  useEffect(() => {
    const outside = (e: Event) => ref.current?.contains(e.target as Node) || onClose();
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", outside, { passive: true });
    window.addEventListener("resize", onClose);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("wheel", outside);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);
  useEscape(mode === "menu" || mode === "delete" || mode === "color", mode === "menu" ? onClose : () => setMode("menu"));

  const attempt = (work: () => Promise<unknown>) => async () => {
    setError(null);
    try {
      await work();
    } catch (e) {
      onError(errorText(e));
    }
  };
  const archive = (ids: string[], text: string) =>
    attempt(async () => {
      onClose();
      await archiveAll(ids);
      onArchived(ids, text);
    });

  let title: ReactNode = null;
  let subtitle: ReactNode = null;
  let items: (MenuItem | false | null | undefined)[] = [];
  let body: ReactNode = null;

  if (target.kind === "agent") {
    const agent = tree.agents.find((a) => a.id === target.id);
    if (!agent) return null;
    const w = tree.worktrees.find((x) => x.id === agent.worktree_id);
    title = agent.name;
    subtitle = w && (w.is_main ? "root" : w.branch);
    items = [
      { label: "Open", onClick: () => (onClose(), onSelect({ kind: "agent", id: agent.id })) },
      { label: "Rename…", onClick: () => setMode("rename") },
      agent.status === "running" && {
        label: "Interrupt",
        hint: "Stops the current turn",
        keys: "Esc",
        onClick: attempt(async () => {
          onClose();
          await api(apiPath`/api/agents/${agent.id}/keys`, { body: { data: "\u001b" } });
        }),
      },
      { label: "Restart…", hint: "Its CLI is killed and resumed", onClick: () => setMode("restart") },
      w && { label: "New session beside it", hint: "In the same checkout", onClick: () => (onClose(), onNew({ worktree: w.id })) },
      w && { label: "Terminal in its checkout", hint: "A shell, as nebula opens one", onClick: () => (onClose(), onSelect({ kind: "worktree", id: w.id, terminal: Date.now() })) },
      w && colorItem(w.color, () => setMode("color"), true),
      leadItem(tree, agent, (sel) => (onClose(), onSelect(sel))),
      {
        label: "Archive",
        hint: taskLedBy(tree, agent.id) ? "The task it leads is left without a leader" : agent.status === "running" ? "Stops it mid-turn · restore it from its branch" : "Restore it from its branch",
        danger: true,
        onClick: archive([agent.id], `Archived “${agent.name}”`),
      },
    ];
    if (mode === "rename")
      body = (
        <div className="px-3 py-2.5">
          <RenameField initial={agent.name} onSave={(name) => api(apiPath`/api/agents/${agent.id}/rename`, { body: { name } })} onDone={onClose} />
        </div>
      );
    if (mode === "color" && w) body = <ColorPicker tree={tree} worktreeId={w.id} onDone={onClose} />;
    if (mode === "restart")
      body = (
        <Confirm
          danger={false}
          title={`Restart “${agent.name}”?`}
          detail="Its CLI is killed and started again, resuming the same conversation."
          yes="Restart"
          onYes={async () => {
            await api(apiPath`/api/agents/${agent.id}/restart`, { method: "POST" });
            onClose();
          }}
          onCancel={() => setMode("menu")}
        />
      );
  } else if (target.kind === "worktree") {
    const w = tree.worktrees.find((x) => x.id === target.id);
    if (!w) return null;
    const agents = tree.agents.filter((a) => a.worktree_id === w.id);
    const done = archivable(tree, agents);
    const archived = archivedIn(tree, [w.id]).length;
    title = <span className="font-mono">{w.is_main ? "root" : w.branch}</span>;
    subtitle = tree.projects.find((p) => p.id === w.project_id)?.name;
    const startDelete = async () => {
      setMode("delete");
      setCheck("checking");
      try {
        setCheck(await api<WorktreeCheck>(apiPath`/api/worktrees/${w.id}/check`));
      } catch (e) {
        setError(errorText(e));
        setMode("menu");
      }
    };
    items = [
      { label: "New session here", keys: "N", onClick: () => (onClose(), onNew({ worktree: w.id })) },
      { label: "Open", hint: "Its sessions and changes", onClick: () => (onClose(), onSelect({ kind: "worktree", id: w.id })) },
      { label: "Open a terminal", hint: "A shell in this checkout", keys: "T", onClick: () => (onClose(), onSelect({ kind: "worktree", id: w.id, terminal: Date.now() })) },
      done.length > 0 && {
        label: done.length === agents.length ? `Archive ${done.length === 1 ? "its session" : `all ${done.length} sessions`}` : `Archive ${plural(done.length, "finished session")}`,
        hint: done.length < agents.length ? "Leaves the ones working or waiting on you" : undefined,
        onClick: archive(
          done.map((a) => a.id),
          `Archived ${plural(done.length, "session")}`,
        ),
      },
      archived > 0 && { label: `Archived sessions (${archived})`, hint: "Restore or delete them", onClick: () => (onClose(), onSelect({ kind: "worktree", id: w.id })) },
      colorItem(w.color, () => setMode("color")),
      !w.is_main && { label: "Delete worktree…", hint: "Checks for unsaved work first", danger: true, onClick: startDelete },
    ];
    if (mode === "color") body = <ColorPicker tree={tree} worktreeId={w.id} onDone={onClose} />;
    if (mode === "delete")
      body = (
        <div className="p-2">
          <DeleteConfirm
            check={check}
            sessions={agents.length}
            busy={busy}
            onCancel={() => setMode("menu")}
            onDelete={async (force) => {
              setBusy(true);
              try {
                await api(apiPath`/api/worktrees/${w.id}/delete`, { body: { force } });
                onClose();
              } catch (e) {
                setError(errorText(e));
                setBusy(false);
              }
            }}
          />
        </div>
      );
  } else {
    const project = tree.projects.find((p) => p.id === target.id);
    if (!project) return null;
    const worktreeIds = tree.worktrees.filter((w) => w.project_id === project.id).map((w) => w.id);
    const agents = tree.agents.filter((a) => worktreeIds.includes(a.worktree_id));
    const done = archivable(tree, agents);
    const archived = archivedIn(tree, worktreeIds).length;
    title = project.name;
    subtitle = <span className="font-mono">{project.path}</span>;
    items = [
      { label: "New session", keys: "N", onClick: () => (onClose(), onNew({ project: project.id })) },
      { label: "Open", hint: "Its sessions, branches, notes and issues", onClick: () => (onClose(), onSelect({ kind: "project", id: project.id })) },
      done.length > 0 && {
        label: `Archive ${plural(done.length, "finished session")}`,
        hint: "In every branch · leaves the ones working or waiting on you",
        onClick: archive(
          done.map((a) => a.id),
          `Archived ${plural(done.length, "session")} in ${project.name}`,
        ),
      },
      archived > 0 && { label: `Archived sessions (${archived})`, hint: "Restore or delete them", onClick: () => (onClose(), onSelect({ kind: "project", id: project.id, tab: "branches" })) },
      { label: "Rename…", hint: "Only nebula's label: the folder keeps its name", onClick: () => setMode("rename") },
      {
        label: project.muted ? "Unmute notifications" : "Mute notifications",
        onClick: attempt(async () => {
          onClose();
          await setProjectMuted(project.id, !project.muted, project.machine);
        }),
      },
      { label: "Remove from nebula…", hint: "The folder stays on disk", danger: true, onClick: () => setMode("remove") },
    ];
    if (mode === "rename")
      body = (
        <div className="px-3 py-2.5">
          <RenameField
            initial={project.name}
            placeholder="Empty: back to the folder's name"
            allowEmpty
            onSave={(name) => api(apiPath`/api/projects/${project.id}/rename`, { body: { name } })}
            onDone={onClose}
          />
        </div>
      );
    if (mode === "remove")
      body = (
        <Confirm
          title={`Remove “${project.name}” from nebula?`}
          detail={
            <>
              {agents.length > 0 && `Its ${plural(agents.length, "session")} stop and go away. `}
              The folder, its worktrees and their files stay on disk, and you can add it back.
            </>
          }
          yes="Remove"
          onYes={async () => {
            await api(apiPath`/api/projects/${project.id}/remove`, { method: "POST" });
            onClose();
          }}
          onCancel={() => setMode("menu")}
        />
      );
  }

  const shown = items.filter((i): i is MenuItem => Boolean(i));
  return (
    <div
      ref={ref}
      role="menu"
      aria-label="Actions"
      onContextMenu={(e) => e.preventDefault()}
      className="fixed z-50 w-72 overflow-hidden rounded-xl border border-line bg-surface shadow-2xl"
      style={pos}
    >
      <div className="border-b border-line px-3.5 py-2">
        <div className="truncate text-sm font-semibold">{title}</div>
        {subtitle && <div className="truncate text-xs text-muted">{subtitle}</div>}
      </div>
      {error && <div className="border-b border-red/30 bg-red/10 px-3.5 py-2 text-sm text-red">{error}</div>}
      {mode === "menu" ? (
        <div className="py-1">
          {shown.map((i) => (
            <button
              key={i.label}
              role="menuitem"
              onClick={i.onClick}
              className={`flex w-full items-start gap-3 px-3.5 py-2 text-left text-sm hover:bg-surface-2 ${i.danger ? "text-red" : ""}`}
            >
              <span className="min-w-0 flex-1">
                {i.label}
                {i.hint && <span className="block text-xs text-muted">{i.hint}</span>}
              </span>
              {i.keys && <kbd className="mt-0.5 rounded border border-line px-1 font-mono text-[11px] text-muted">{i.keys}</kbd>}
            </button>
          ))}
        </div>
      ) : (
        body
      )}
    </div>
  );
}
