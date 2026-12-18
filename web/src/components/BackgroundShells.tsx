import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { ago, api, apiPath, type BackgroundShell } from "../api";
import { useEscape } from "../map/panel";
import { useNow } from "./ui";

// xterm is heavy; it loads the first time a shell's output opens.
const ShellOutputPane = lazy(() => import("./ShellOutput"));

/** The shells a session has running in the background, kept current while
 * the page is in view. */
function useBackgroundShells(agentId: string): BackgroundShell[] {
  const [shells, setShells] = useState<BackgroundShell[]>([]);
  const load = useCallback(() => {
    api<BackgroundShell[]>(apiPath`/api/agents/${agentId}/shells`).then(setShells, () => {});
  }, [agentId]);
  useEffect(() => {
    setShells([]);
    load();
    const t = setInterval(() => document.visibilityState === "visible" && load(), 4000);
    const back = () => document.visibilityState === "visible" && load();
    document.addEventListener("visibilitychange", back);
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", back);
    };
  }, [load]);
  return shells;
}

/** "2 shells", as Claude shows it, when the session has commands running in
 * the background; a tap opens what they're printing. Nothing when it has none. */
export function ShellsChip({ agentId }: { agentId: string }) {
  const shells = useBackgroundShells(agentId);
  const [open, setOpen] = useState(false);
  if (shells.length === 0 && !open) return null;
  return (
    <>
      {shells.length > 0 && (
        <button
          onClick={() => setOpen(true)}
          className="ml-auto flex shrink-0 items-center gap-1.5 rounded-full border border-line bg-surface px-2.5 py-0.5 text-xs text-text hover:bg-surface-2 active:bg-surface-2"
          title={shells.map((s) => s.description ?? s.command).join("\n")}
        >
          <span className="size-1.5 animate-pulse rounded-full bg-green" />
          {shells.length === 1 ? "1 shell" : `${shells.length} shells`}
        </button>
      )}
      {open && <ShellsViewer agentId={agentId} shells={shells} onClose={() => setOpen(false)} />}
    </>
  );
}

/** A full-screen, read-only terminal following one background shell's
 * output, with a tab for each when there are several. A shell that ends
 * while open stays, marked finished, until another is picked or it closes. */
function ShellsViewer({ agentId, shells, onClose }: { agentId: string; shells: BackgroundShell[]; onClose: () => void }) {
  // Every shell seen while open, so one that ends doesn't vanish under you.
  const [seen, setSeen] = useState<BackgroundShell[]>(shells);
  useEffect(() => {
    setSeen((old) => [...old, ...shells.filter((s) => !old.some((o) => o.id === s.id))]);
  }, [shells]);
  const [picked, setPicked] = useState(shells[0]?.id ?? null);
  const current = seen.find((s) => s.id === picked) ?? seen[0];
  const runningIds = new Set(shells.map((s) => s.id));
  const now = useNow(15_000);
  const started = current?.started_at ? Date.parse(current.started_at) : NaN;
  useEscape(true, onClose);

  return createPortal(
    <div className="fixed inset-0 z-50 flex flex-col bg-bg" role="dialog" aria-label="Background shells">
      <div className="flex items-center gap-2 border-b border-line bg-surface px-3 py-2 pt-[max(0.5rem,env(safe-area-inset-top))]">
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium">{current ? (current.description ?? "Background shell") : "Background shells"}</div>
          {current && (
            <div className="truncate font-mono text-xs text-muted">
              $ {current.command}
              {!Number.isNaN(started) && <span className="font-sans"> · started {ago(started, now) === "now" ? "just now" : `${ago(started, now)} ago`}</span>}
            </div>
          )}
        </div>
        <button onClick={onClose} className="rounded-lg px-3 py-2 text-sm font-medium text-accent active:bg-surface-2">
          Close
        </button>
      </div>
      {seen.length > 1 && (
        <nav className="flex gap-1 overflow-x-auto border-b border-line px-2 py-1.5">
          {seen.map((s) => (
            <button
              key={s.id}
              onClick={() => setPicked(s.id)}
              className={`flex max-w-56 shrink-0 items-center gap-1.5 rounded-md px-2.5 py-1 text-xs ${
                s.id === current?.id ? "bg-surface-2 text-text" : "text-muted hover:bg-surface"
              }`}
            >
              <span className={`size-1.5 shrink-0 rounded-full ${runningIds.has(s.id) ? "bg-green" : "bg-muted"}`} />
              <span className="truncate">{s.description ?? s.command}</span>
            </button>
          ))}
        </nav>
      )}
      {current ? (
        <Suspense fallback={<p className="py-8 text-center text-sm text-muted">Loading…</p>}>
          <ShellOutputPane key={current.id} agentId={agentId} shellId={current.id} />
        </Suspense>
      ) : (
        <p className="py-8 text-center text-sm text-muted">No shells are running.</p>
      )}
    </div>,
    document.body,
  );
}
