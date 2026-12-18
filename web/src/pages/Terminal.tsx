import { useEffect, useRef, useState } from "react";
import { useParams } from "react-router";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { apiPath } from "../api";
import { SessionMenu, SessionTabs, SessionTitle } from "../components/session";
import { Header } from "../components/ui";
import { useLive } from "../tree";

type Link = "connecting" | "live" | "dead" | "exited" | "closed";

export const FONT = 'ui-monospace, "Droid Sans Mono", "DejaVu Sans Mono", Menlo, monospace';
export const THEME = { background: "#0b0d12", foreground: "#e6e9f0", cursor: "#7c9cff" };

function pref(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function setPref(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Not remembered in private mode.
  }
}

/** How many cells fit in `el` at this font size. */
function fitGrid(el: HTMLElement, fontSize: number) {
  const ctx = document.createElement("canvas").getContext("2d")!;
  ctx.font = `${fontSize}px ${FONT}`;
  const cell = ctx.measureText("W".repeat(20)).width / 20;
  return {
    cols: Math.max(20, Math.floor(el.clientWidth / cell) - 1),
    rows: Math.max(8, Math.floor(el.clientHeight / Math.ceil(fontSize * 1.25))),
  };
}

export default function TerminalPage() {
  const { id = "" } = useParams();
  const { tree } = useLive();
  const agent = tree?.agents.find((a) => a.id === id);

  return (
    <div className="flex h-dvh flex-col">
      <Header
        back
        title={agent && <SessionTitle agent={agent} />}
        right={agent && <SessionMenu agent={agent} />}
        below={<SessionTabs id={id} />}
      />
      <TerminalPane key={id} src={apiPath`/api/agents/${id}/terminal`} />
    </div>
  );
}

/** Typed into with a keyboard, not a thumb: keys go straight to the terminal. */
const keyboard = () => window.matchMedia("(pointer: fine)").matches;

/** A live terminal: a session's, or a shell's. On a touch screen it has a row
 * of keys and a line to type into under it; with a keyboard, typing goes
 * straight in. It fills its flex-column parent. `src` is its socket's path;
 * `fitTo` names what "fit" fits; `fitPref` remembers that choice, on by
 * default when `fitByDefault`; `focus` takes the keyboard on opening. */
export function TerminalPane({
  src,
  fitTo = "phone",
  fitPref = "term:fit",
  fitByDefault = false,
  focus = false,
}: {
  src: string;
  fitTo?: string;
  fitPref?: string;
  fitByDefault?: boolean;
  focus?: boolean;
}) {
  const host = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const term = useRef<Terminal | null>(null);
  const socket = useRef<WebSocket | null>(null);
  const [typing] = useState(keyboard);

  const [link, setLink] = useState<Link>("connecting");
  const [error, setError] = useState<string | null>(null);
  const [fit, setFit] = useState(() => {
    const saved = pref(fitPref);
    return saved === null ? fitByDefault : saved === "1";
  });
  const [fontSize, setFontSize] = useState(() => Number(pref("term:font")) || 11);
  const [start, setStart] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [text, setText] = useState("");

  useEffect(() => {
    const t = new Terminal({
      fontSize,
      fontFamily: FONT,
      disableStdin: !typing,
      scrollback: 5000,
      theme: THEME,
    });
    t.open(host.current!);
    term.current = t;
    if (!typing) return () => t.dispose();
    const send = (data: string) => {
      if (socket.current?.readyState === WebSocket.OPEN) socket.current.send(new TextEncoder().encode(data));
    };
    const typed = t.onData(send);
    // Ctrl+C stays an interrupt: copying a selection is Ctrl+Shift+C, and
    // Ctrl+Shift+V is left to the browser, whose paste xterm reads.
    t.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown" || !e.ctrlKey || !e.shiftKey) return true;
      if (e.code === "KeyC") {
        if (t.hasSelection()) navigator.clipboard?.writeText(t.getSelection()).catch(() => {});
        return false;
      }
      return e.code !== "KeyV";
    });
    if (focus) t.focus();
    return () => {
      typed.dispose();
      t.dispose();
    };
    // The terminal is made once; font changes go through options below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (term.current) term.current.options.fontSize = fontSize;
    setPref("term:font", String(fontSize));
  }, [fontSize]);

  // One socket per connection attempt; a fitted grid depends on the font size.
  const fitKey = fit ? fontSize : 0;
  useEffect(() => {
    const t = term.current!;
    const params = new URLSearchParams();
    if (start) params.set("start", "true");
    if (fit && scroller.current) {
      const { cols, rows } = fitGrid(scroller.current, fontSize);
      params.set("fit", `${cols}x${rows}`);
    }
    const ws = new WebSocket(`wss://${location.host}${src}?${params}`);
    ws.binaryType = "arraybuffer";
    socket.current = ws;
    setLink("connecting");
    setError(null);
    ws.onmessage = (e) => {
      if (typeof e.data !== "string") {
        t.write(new Uint8Array(e.data));
        return;
      }
      const msg = JSON.parse(e.data);
      if (msg.type === "hello") {
        t.reset();
        t.resize(msg.cols, msg.rows);
        setLink("live");
        requestAnimationFrame(() => {
          const s = scroller.current;
          if (s) s.scrollTop = s.scrollHeight;
        });
      } else if (msg.type === "reset") t.reset();
      else if (msg.type === "dead") setLink("dead");
      else if (msg.type === "exited") setLink("exited");
      else if (msg.type === "error") setError(msg.message);
    };
    ws.onclose = () => setLink((l) => (l === "dead" || l === "exited" ? l : "closed"));
    return () => ws.close();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [src, attempt, start, fit, fitKey]);

  // A fitted grid follows its pane as the window or the panel is resized.
  useEffect(() => {
    const el = scroller.current;
    if (!fit || !el) return;
    let timer = 0;
    const refit = () => {
      clearTimeout(timer);
      timer = window.setTimeout(() => {
        const t = term.current;
        const ws = socket.current;
        if (!t || ws?.readyState !== WebSocket.OPEN) return;
        const { cols, rows } = fitGrid(el, fontSize);
        if (cols === t.cols && rows === t.rows) return;
        t.resize(cols, rows);
        ws.send(JSON.stringify({ type: "resize", cols, rows }));
      }, 150);
    };
    const watcher = new ResizeObserver(refit);
    watcher.observe(el);
    return () => {
      clearTimeout(timer);
      watcher.disconnect();
    };
  }, [fit, fontSize, link]);

  // A phone that slept comes back to a closed socket.
  useEffect(() => {
    const wake = () => {
      if (document.visibilityState === "visible" && socket.current?.readyState === WebSocket.CLOSED) setAttempt((a) => a + 1);
    };
    document.addEventListener("visibilitychange", wake);
    return () => document.removeEventListener("visibilitychange", wake);
  }, []);

  const send = (data: string) => {
    if (socket.current?.readyState === WebSocket.OPEN) socket.current.send(new TextEncoder().encode(data));
  };
  const arrow = (key: "A" | "B" | "C" | "D") => send(term.current?.modes.applicationCursorKeysMode ? `\u001bO${key}` : `\u001b[${key}`);
  const submit = () => {
    if (!text) return;
    send(text);
    setTimeout(() => send("\r"), 60);
    setText("");
  };

  const keys: [string, () => void][] = [
    ["Esc", () => send("\u001b")],
    ["Tab", () => send("\t")],
    ["↑", () => arrow("A")],
    ["↓", () => arrow("B")],
    ["←", () => arrow("D")],
    ["→", () => arrow("C")],
    ["⏎", () => send("\r")],
    ["^C", () => send("\u0003")],
    ["1", () => send("1")],
    ["2", () => send("2")],
    ["3", () => send("3")],
  ];

  return (
    <>
      <div className="flex items-center gap-2 border-b border-line px-3 py-1.5 text-xs text-muted">
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            checked={fit}
            onChange={(e) => {
              setFit(e.target.checked);
              setPref(fitPref, e.target.checked ? "1" : "0");
            }}
          />
          Fit to {fitTo}
        </label>
        <span className="truncate">{fit ? "· resizes it on your PC while open" : ""}</span>
        {typing && <span className="hidden truncate lg:inline">· Ctrl+Shift+C / V to copy and paste</span>}
        <span className="ml-auto flex gap-1">
          <button onClick={() => setFontSize((s) => Math.max(7, s - 1))} className="h-7 w-8 rounded bg-surface-2 active:bg-line">
            A−
          </button>
          <button onClick={() => setFontSize((s) => Math.min(18, s + 1))} className="h-7 w-8 rounded bg-surface-2 active:bg-line">
            A+
          </button>
        </span>
      </div>

      <div ref={scroller} onClick={() => typing && term.current?.focus()} className="relative min-h-0 flex-1 overflow-auto bg-[#0b0d12]">
        <div ref={host} className="inline-block p-1" />
        {link !== "live" && (
          <div className="absolute inset-0 grid place-items-center bg-[#0b0d12]/85 p-6 text-center text-sm text-[#e6e9f0]">
            <div className="space-y-3">
              {link === "connecting" && <p>Connecting…</p>}
              {link === "dead" && (
                <>
                  <p>This session isn't running.</p>
                  <button
                    onClick={() => {
                      setStart(true);
                      setAttempt((a) => a + 1);
                    }}
                    className="h-10 rounded-lg bg-[#7c9cff] px-4 font-medium text-[#0b0d12]"
                  >
                    Start it
                  </button>
                </>
              )}
              {(link === "closed" || link === "exited") && (
                <>
                  <p>{link === "exited" ? "Its process exited." : "Disconnected."}</p>
                  <button onClick={() => setAttempt((a) => a + 1)} className="h-10 rounded-lg bg-[#7c9cff] px-4 font-medium text-[#0b0d12]">
                    Reconnect
                  </button>
                </>
              )}
              {error && <p className="text-[#ff6b6b]">{error}</p>}
            </div>
          </div>
        )}
      </div>

      <div className={`border-t border-line bg-bg ${typing ? "hidden" : ""}`} style={{ paddingBottom: "env(safe-area-inset-bottom)" }}>
        <div className="flex gap-1.5 overflow-x-auto px-2 py-2">
          {keys.map(([label, press]) => (
            <button
              key={label}
              onClick={press}
              className="h-9 min-w-10 shrink-0 rounded-lg bg-surface-2 px-2.5 font-mono text-sm active:bg-line"
            >
              {label}
            </button>
          ))}
        </div>
        <form
          className="flex gap-2 px-2 pb-2"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <input
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="Type, then send with Enter"
            autoCapitalize="off"
            autoCorrect="off"
            className="h-10 min-w-0 flex-1 rounded-lg border border-line bg-surface px-3 font-mono text-sm outline-none focus:border-accent"
          />
          <button disabled={!text} className="h-10 rounded-lg bg-accent px-4 text-sm font-medium text-white disabled:opacity-40 dark:text-bg">
            Send
          </button>
        </form>
      </div>
    </>
  );
}
