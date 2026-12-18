import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { api, apiPath, errorText, type ShellOutput } from "../api";
import { FONT, THEME } from "../pages/Terminal";

/** How often a running shell's output is fetched. */
const POLL_MS = 1000;

/** A background shell's output in a read-only terminal, following it as it
 * prints until it ends. It fills its flex-column parent. */
export default function ShellOutputPane({ agentId, shellId }: { agentId: string; shellId: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<"loading" | "running" | "finished">("loading");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const term = new Terminal({
      fontSize: 12,
      fontFamily: FONT,
      theme: THEME,
      disableStdin: true,
      cursorBlink: false,
      // Output files hold bare \n line ends: no PTY turned them into \r\n.
      convertEol: true,
      scrollback: 20_000,
    });
    term.open(host.current!);
    const fit = () => {
      const el = host.current;
      if (!el) return;
      const ctx = document.createElement("canvas").getContext("2d")!;
      ctx.font = `12px ${FONT}`;
      const cell = ctx.measureText("W".repeat(20)).width / 20;
      term.resize(Math.max(20, Math.floor(el.clientWidth / cell) - 1), Math.max(8, Math.floor(el.clientHeight / 15)));
    };
    fit();
    const resized = new ResizeObserver(fit);
    resized.observe(host.current!);

    let next: number | null = null;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      if (stopped) return;
      if (document.visibilityState === "visible") {
        try {
          const from = next === null ? "" : `?from=${next}`;
          const out = await api<ShellOutput>(apiPath`/api/agents/${agentId}/shells/${shellId}/output` + from);
          if (stopped) return;
          if (out.reset) term.reset();
          if (out.text) term.write(out.text);
          next = out.next;
          setError(null);
          setState(out.running ? "running" : "finished");
          // Ended, and all of it shown: nothing more will come.
          if (!out.running && !out.text) return;
        } catch (e) {
          if (stopped) return;
          setError(errorText(e));
        }
      }
      timer = setTimeout(poll, POLL_MS);
    };
    poll();
    return () => {
      stopped = true;
      clearTimeout(timer);
      resized.disconnect();
      term.dispose();
    };
  }, [agentId, shellId]);

  return (
    <div className="flex min-h-0 flex-1 flex-col" style={{ background: THEME.background }}>
      <div className="min-h-0 flex-1 overflow-hidden p-2" ref={host} />
      <div className="flex items-center gap-2 border-t border-line bg-surface px-3 py-1.5 text-xs text-muted">
        {state === "running" && (
          <>
            <span className="size-1.5 animate-pulse rounded-full bg-green" /> Running · read-only
          </>
        )}
        {state === "finished" && (
          <>
            <span className="size-1.5 rounded-full bg-muted" /> Finished
          </>
        )}
        {state === "loading" && "Loading…"}
        {error && <span className="ml-auto text-red">{error}</span>}
      </div>
    </div>
  );
}
