import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { api, apiPath, errorText, type Shell, type Tree, type Worktree } from "../api";
import { RunBars } from "../components/ui";
import { Plus } from "./Actions";
import { Confirm, Menu, RenameField } from "./panel";

// xterm is heavy; it loads the first time a terminal opens.
const TerminalPane = lazy(() => import("../pages/Terminal").then((m) => ({ default: m.TerminalPane })));

/** A checkout's shells, as nebula keeps them. */
export function shellsIn(tree: Tree, worktreeId: string): Shell[] {
  return (tree.terminals ?? []).filter((t) => t.worktree_id === worktreeId);
}

/** Opens a shell in a checkout; it shows in nebula too. */
export async function openShell(worktreeId: string): Promise<string> {
  const made = await api<{ id: string }>(apiPath`/api/worktrees/${worktreeId}/terminals`, { method: "POST" });
  return made.id;
}

/** The terminals open in a checkout, the same ones nebula shows under it: a
 * tab for each, one live below, and a + for another. `start`: open one now
 * if it has none, as when asked for a terminal from a menu or with T. */
export function ShellsPane({ tree, worktree, start = false }: { tree: Tree; worktree: Worktree; start?: boolean }) {
  const shells = shellsIn(tree, worktree.id);
  const [picked, setPicked] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mode, setMode] = useState<"rename" | "close" | null>(null);
  // Opened here, so typing goes straight to it.
  const [fresh, setFresh] = useState<string | null>(null);
  // Made here, and not in the tree yet: it is a moment after its id comes back.
  const [pending, setPending] = useState<string | null>(null);
  const arrived = pending !== null && shells.some((s) => s.id === pending);
  useEffect(() => {
    if (arrived) setPending(null);
  }, [arrived]);

  const current = pending !== null && !arrived ? undefined : (shells.find((s) => s.id === picked) ?? shells[0]);

  const open = async () => {
    setBusy(true);
    setError(null);
    try {
      const id = await openShell(worktree.id);
      setPending(id);
      setPicked(id);
      setFresh(id);
      setMode(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const started = useRef(false);
  useEffect(() => {
    if (!start || started.current) return;
    started.current = true;
    if (shells.length === 0) open();
    else setFresh(shells[0].id);
    // Once, on opening.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [start]);

  return (
    <>
      {/* The ⋯ menu sits outside the scrolling tab strip: the strip's overflow would clip its dropdown. */}
      <div className="relative z-10 flex shrink-0 items-center gap-1 border-b border-line px-2 py-1.5">
        <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto">
          {shells.map((s) => (
            <button
              key={s.id}
              onClick={() => {
                setPicked(s.id);
                setFresh(s.id);
                setMode(null);
              }}
              title={s.run_command ? `Runs: ${s.run_command}` : s.alive ? "Running" : "Its shell exited: opening it starts a new one"}
              className={`flex h-7 shrink-0 items-center gap-1.5 rounded-lg px-2.5 font-mono text-xs ${
                s.id === current?.id ? "bg-surface-2 text-text" : "text-muted hover:bg-surface-2 hover:text-text"
              }`}
            >
              {s.run_command && s.alive ? (
                <RunBars className="size-2.5" />
              ) : (
                <span className={`size-1.5 rounded-full ${s.alive ? "bg-green" : "bg-line"}`} />
              )}
              {s.run_command && <span aria-label="Run terminal">▶</span>}
              {s.name}
            </button>
          ))}
          <button
            onClick={open}
            disabled={busy}
            title="Open another terminal in this checkout"
            aria-label="New terminal"
            className="grid size-7 shrink-0 place-items-center rounded-lg text-accent hover:bg-surface-2 disabled:opacity-50"
          >
            <Plus className="size-3.5" />
          </button>
        </div>
        {current && (
          <span className="shrink-0">
            <Menu
              label="Terminal actions"
              buttonClass="grid size-7 place-items-center rounded-lg text-muted hover:bg-surface-2"
              items={[
                { label: "Rename…", onClick: () => setMode("rename") },
                {
                  label: "Close terminal…",
                  hint: "Kills what it's running · in nebula too",
                  danger: true,
                  onClick: () => setMode("close"),
                },
              ]}
            />
          </span>
        )}
      </div>
      {mode === "rename" && current && (
        <div className="shrink-0 border-b border-line px-4 py-2">
          <RenameField
            initial={current.name}
            onSave={(name) => api(apiPath`/api/terminals/${current.id}/rename`, { body: { name } })}
            onDone={() => setMode(null)}
          />
        </div>
      )}
      {mode === "close" && current && (
        <Confirm
          title={`Close “${current.name}”?`}
          detail={current.alive ? "Whatever it's running is killed. It closes in nebula too." : "It closes in nebula too."}
          yes="Close"
          onYes={async () => {
            await api(apiPath`/api/terminals/${current.id}/close`, { method: "POST" });
            setPicked(null);
            setMode(null);
          }}
          onCancel={() => setMode(null)}
        />
      )}
      {error && (
        <button onClick={() => setError(null)} className="shrink-0 border-b border-red/30 bg-red/10 px-4 py-2 text-left text-sm text-red">
          {error}
        </button>
      )}
      {current ? (
        <Suspense fallback={<p className="py-8 text-center text-sm text-muted">Loading…</p>}>
          <TerminalPane
            key={current.id}
            src={apiPath`/api/terminals/${current.id}/terminal`}
            fitTo="panel"
            fitPref="term:fit:shell"
            fitByDefault
            focus={current.id === fresh}
          />
        </Suspense>
      ) : (
        <div className="grid flex-1 place-items-center p-6 text-center">
          {busy || pending ? (
            <p className="text-sm text-muted">Opening a terminal…</p>
          ) : (
            <div className="space-y-3">
              <p className="text-sm text-muted">No terminal open in this checkout.</p>
              <button onClick={open} className="h-9 rounded-lg bg-accent px-4 text-sm font-medium text-white dark:text-bg">
                Open a terminal
              </button>
            </div>
          )}
        </div>
      )}
    </>
  );
}
