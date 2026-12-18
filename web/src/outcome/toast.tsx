import { useEffect, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import { api, apiPath } from "../api";

/** A toast with an action (Undo), shown wherever it was raised: the inbox,
 * triage or the map. It lives in a root of its own, so the card that raised
 * it can go away (an archived session leaves the list) and the undo stays. */
type Toast = { id: number; text: string; error?: boolean; action?: { label: string; run: () => void } };

let toasts: Toast[] = [];
let next = 1;
const listeners = new Set<() => void>();
let mounted = false;

function set(list: Toast[]) {
  toasts = list;
  listeners.forEach((l) => l());
}

export function showToast(text: string, opts: { error?: boolean; action?: Toast["action"] } = {}) {
  if (!mounted) {
    mounted = true;
    const host = document.createElement("div");
    document.body.appendChild(host);
    createRoot(host).render(<Toasts />);
  }
  const id = next++;
  set([...toasts.slice(-2), { id, text, ...opts }]);
  setTimeout(() => set(toasts.filter((t) => t.id !== id)), opts.action ? 8000 : opts.error ? 6000 : 2500);
}

/** Archives a session, with an undo that restores it. */
export async function archiveWithUndo(agent: { id: string; name: string }) {
  await api(apiPath`/api/agents/${agent.id}/archive`, { method: "POST" });
  showToast(`Archived “${agent.name}”`, {
    action: {
      label: "Undo",
      run: () =>
        api(apiPath`/api/agents/${agent.id}/unarchive`, { method: "POST" })
          .then(() => showToast("Restored"))
          .catch(() => showToast("Couldn't restore it", { error: true })),
    },
  });
}

function Toasts() {
  const list = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => toasts,
  );
  return (
    <div
      className="pointer-events-none fixed inset-x-0 z-50 flex flex-col items-center gap-2 px-4"
      // Pages with their own bar at the bottom raise this; see useToastLift.
      style={{ bottom: "calc(var(--toast-lift, 5.5rem) + env(safe-area-inset-bottom))" }}
    >
      {list.map((t) => (
        <div
          key={t.id}
          role="status"
          className={`pointer-events-auto flex max-w-md items-center gap-3 rounded-lg px-3 py-2 text-sm shadow-lg ${t.error ? "bg-red text-white" : "bg-text text-bg"}`}
        >
          <span className="min-w-0 truncate">{t.text}</span>
          {t.action && (
            <button
              onClick={() => {
                t.action!.run();
                set(toasts.filter((x) => x.id !== t.id));
              }}
              className="shrink-0 font-semibold underline underline-offset-2"
            >
              {t.action.label}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

/** Lifts toasts above a page's own bottom bar while it's mounted. */
export function useToastLift(lift: string) {
  useEffect(() => {
    const root = document.documentElement.style;
    root.setProperty("--toast-lift", lift);
    return () => {
      root.removeProperty("--toast-lift");
    };
  }, [lift]);
}
