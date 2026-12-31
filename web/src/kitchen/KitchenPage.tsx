import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation, useNavigate } from "react-router";
import { ago, api, type Me } from "../api";
import { useNow } from "../components/ui";
import { wide } from "../map/nav";
import { useLive } from "../tree";
import { Burner, Served } from "./Burner";
import { Chef } from "./Chef";
import { ordersOf, type Mood, type Orders } from "./orders";
import "./kitchen.css";

const EVERYWHERE = "kitchen:everywhere";
/** A stream that drops for a moment isn't worth a change of scene. */
const LOST_AFTER_MS = 6_000;
const CONTROLS_MS = 3_000;
const MOST_SERVED = 4;

/** What this computer is working on, as a cook at a stove: left up on its
 * screen, to see from across the room. It only shows; it changes nothing. */
export default function KitchenPage() {
  const { tree, online } = useLive();
  const now = useNow(10_000);
  const [everywhere, setEverywhere] = useEverywhere();
  const [name, setName] = useState<string | null>(null);
  const cutOff = useLasting(!online, LOST_AFTER_MS);
  const awake = useControls();
  const leave = useLeave();
  const full = useFullscreen();
  const lit = useWakeLock(full.on);

  useEffect(() => {
    api<Me>("/api/me").then(
      (me) => setName(me.machine?.name ?? null),
      () => {}, // It goes without its name.
    );
  }, []);

  const machines = tree?.machines ?? [];
  const all = everywhere && machines.length > 0;
  const orders = tree && ordersOf(tree, all);
  const mood: Mood | null = cutOff ? "lost" : (orders?.mood ?? null);
  const unseen = all ? machines.filter((m) => !m.online || !m.connected).map((m) => m.name) : [];

  const most = wide() ? 8 : 6;
  const stove = mood === "lost" || !orders ? [] : orders.stove;
  const served = mood === "lost" || !orders ? [] : orders.served;
  const shown = stove.slice(0, stove.length > most ? most - 1 : most);

  return (
    <main className={`kitchen fixed inset-0 z-50 overflow-x-hidden overflow-y-auto bg-bg text-text ${awake ? "" : "cursor-none"}`}>
      <Sky dim={mood === "asleep" || mood === "lost"} />
      <div
        className={`fixed top-3 right-3 z-20 flex flex-wrap justify-end gap-1.5 transition-opacity duration-500 ${awake ? "" : "pointer-events-none opacity-0"}`}
      >
        {machines.length > 0 && (
          <Control on={all} onClick={() => setEverywhere(!everywhere)} title="Show linked computers' sessions too">
            All computers
          </Control>
        )}
        {lit.supported && (
          <Control on={lit.on} onClick={lit.toggle} title="Stops this screen from turning off, and from locking itself, while this page is showing">
            Keep screen on
          </Control>
        )}
        {full.supported && (
          <Control on={full.on} onClick={full.toggle} title="Fill the screen and keep it on, as a video does (F)">
            Full screen
          </Control>
        )}
        <Control onClick={leave} title="Leave the kitchen (Esc)">
          Leave
        </Control>
      </div>

      {mood && (
        <div className="k-drift relative flex flex-col items-center justify-center gap-[2vh] px-4 pt-28 pb-8 text-center lg:py-[2vh]" data-many={shown.length > 4 || undefined}>
          <div className="k-top">
            <Chef mood={mood} />
            <div role="status">
              <p className="k-small text-muted">{all ? "All computers" : (name ?? "This computer")}</p>
              <h1 className="k-headline font-bold tracking-tight text-balance">{headline(mood, orders)}</h1>
              <p className="k-small mt-1 text-muted">{subline(mood, orders, cutOff, now)}</p>
              {unseen.length > 0 && mood !== "lost" && <p className="k-small mt-1 text-amber">Can't see {unseen.join(", ")} right now</p>}
            </div>
          </div>
          {shown.length > 0 && tree && (
            <ul aria-label="On the stove" className="k-stove">
              {shown.map((a) => (
                <Burner key={a.id} agent={a} tree={tree} now={now} />
              ))}
              {stove.length > shown.length && <li className="k-headline self-center font-bold text-muted">+{stove.length - shown.length} more</li>}
            </ul>
          )}
          {served.length > 0 && tree && (
            <section className="flex max-w-full flex-wrap items-center justify-center gap-2" aria-label="Ready to serve">
              <h2 className="k-small mr-1 font-medium text-blue">Ready to serve</h2>
              <ul className="contents">
                {served.slice(0, MOST_SERVED).map((a) => (
                  <Served key={a.id} agent={a} tree={tree} />
                ))}
              </ul>
              {served.length > MOST_SERVED && <span className="k-small text-muted">+{served.length - MOST_SERVED} more</span>}
            </section>
          )}
        </div>
      )}
    </main>
  );
}

const things = (n: number) => (n === 1 ? "1 thing" : `${n} things`);

function headline(mood: Mood, orders: Orders | null) {
  const needs = orders?.stove.filter((a) => a.status === "needs_feedback").length ?? 0;
  if (mood === "lost") return "Can't see the kitchen";
  if (mood === "asleep") return "Fast asleep";
  if (mood === "waiting") return needs === 1 ? "1 session needs you" : `${needs} sessions need you`;
  return `Cooking ${things((orders?.stove.length ?? 0) - needs)}`;
}

function subline(mood: Mood, orders: Orders | null, cutOff: boolean, now: number) {
  const needs = orders?.stove.filter((a) => a.status === "needs_feedback").length ?? 0;
  if (mood === "lost") return cutOff ? "No connection to nebula-remote. Trying again…" : "nebula isn't running on this computer";
  if (mood === "cooking") return needs === 0 ? null : needs === 1 ? "and 1 session needs you" : `and ${needs} sessions need you`;
  if (mood === "waiting") return "Nothing cooks until you answer";
  if (!orders?.last) return "Nothing on the stove";
  const since = ago(orders.last, now);
  return `Nothing on the stove · ${since === "now" ? "just finished" : `quiet for ${since}`}`;
}

function Control({ on, onClick, title, children }: { on?: boolean; onClick: () => void; title: string; children: ReactNode }) {
  return (
    <button
      onClick={onClick}
      aria-pressed={on}
      title={title}
      className={`h-10 rounded-full border px-4 text-sm font-medium backdrop-blur ${on ? "border-accent bg-accent/20 text-text" : "border-line bg-surface/80 text-muted hover:text-text"}`}
    >
      {children}
    </button>
  );
}

/** Stars, in the same places every time. */
const STARS = Array.from({ length: 48 }, (_, i) => ({
  left: `${(i * 61.8034) % 100}%`,
  top: `${(i * i * 7.31 + i * 13.7) % 100}%`,
  size: 1.5 + ((i * 7) % 5) * 0.5,
  delay: `${-((i * 1.7) % 6)}s`,
}));

function Sky({ dim }: { dim: boolean }) {
  return (
    <div aria-hidden className="pointer-events-none fixed inset-0">
      <div className={`k-glow transition-opacity duration-[2s] ${dim ? "opacity-0" : ""}`} />
      {STARS.map((s, i) => (
        <span key={i} className="k-star" style={{ left: s.left, top: s.top, width: s.size, height: s.size, animationDelay: s.delay }} />
      ))}
    </div>
  );
}

/** Whether linked machines show too, kept in this browser. Off to start
 * with: the page is about the computer it's on. */
function useEverywhere() {
  const [on, setOn] = useState(() => {
    try {
      return localStorage.getItem(EVERYWHERE) === "1";
    } catch {
      return false; // Private mode.
    }
  });
  const set = useCallback((next: boolean) => {
    setOn(next);
    try {
      localStorage.setItem(EVERYWHERE, next ? "1" : "0");
    } catch {
      // Private mode: it lasts until the page closes.
    }
  }, []);
  return [on, set] as const;
}

/** True once `value` has been, for `ms` without a break. */
function useLasting(value: boolean, ms: number) {
  const [lasted, setLasted] = useState(false);
  useEffect(() => {
    if (!value) return setLasted(false);
    const t = setTimeout(() => setLasted(true), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return value && lasted;
}

/** The buttons and the pointer show while someone's there, then get out of
 * the way. */
function useControls() {
  const [awake, setAwake] = useState(true);
  useEffect(() => {
    let t: ReturnType<typeof setTimeout>;
    const stir = () => {
      setAwake(true);
      clearTimeout(t);
      t = setTimeout(() => setAwake(false), CONTROLS_MS);
    };
    stir();
    const events = ["pointermove", "pointerdown", "keydown", "focusin"] as const;
    for (const e of events) window.addEventListener(e, stir);
    return () => {
      clearTimeout(t);
      for (const e of events) window.removeEventListener(e, stir);
    };
  }, []);
  return awake;
}

/** Back to where it was opened from; the map, when it was opened directly. */
function useLeave() {
  const navigate = useNavigate();
  const direct = useLocation().key === "default";
  const leave = useCallback(() => (direct ? navigate("/map", { replace: true }) : navigate(-1)), [direct, navigate]);
  useEffect(() => {
    // In full screen the browser takes Esc for itself: the first one leaves
    // that, the next one leaves here.
    const on = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !document.fullscreenElement) leave();
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, [leave]);
  return leave;
}

function useFullscreen() {
  const [on, setOn] = useState(Boolean(document.fullscreenElement));
  const toggle = useCallback(() => {
    // Refused, the page is just not full screen.
    (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen()).catch(() => {});
  }, []);
  useEffect(() => {
    if (!document.fullscreenEnabled) return;
    const changed = () => setOn(Boolean(document.fullscreenElement));
    const key = (e: KeyboardEvent) => {
      if (e.key === "f" && !e.metaKey && !e.ctrlKey && !e.altKey) toggle();
    };
    document.addEventListener("fullscreenchange", changed);
    window.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("fullscreenchange", changed);
      window.removeEventListener("keydown", key);
    };
  }, [toggle]);
  // The other pages aren't for full screen.
  useEffect(
    () => () => {
      if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    },
    [],
  );
  return { supported: document.fullscreenEnabled, on, toggle };
}

/** Holds the screen on, as a playing video does: with full screen, or by its
 * own button. It also holds off the computer's own lock, so it's only ever on
 * when asked for, only while this page shows, and isn't remembered. */
function useWakeLock(full: boolean) {
  const supported = "wakeLock" in navigator;
  const [on, setOn] = useState(false);
  const wanted = useRef(false);
  wanted.current = on;
  // Full screen brings it along, both ways; the button still overrules it.
  useEffect(() => setOn(full), [full]);
  useEffect(() => {
    if (!on) return;
    let lock: WakeLockSentinel | null = null;
    let over = false;
    const hold = async () => {
      if (document.visibilityState !== "visible" || (lock && !lock.released)) return;
      try {
        const got = await navigator.wakeLock.request("screen");
        if (over) got.release().catch(() => {});
        else lock = got;
      } catch {
        // Refused, on a low battery say: don't claim it's held.
        if (!over && document.visibilityState === "visible") setOn(false);
      }
    };
    hold();
    // The browser lets go when the page is hidden.
    document.addEventListener("visibilitychange", hold);
    return () => {
      over = true;
      document.removeEventListener("visibilitychange", hold);
      lock?.release().catch(() => {});
    };
  }, [on]);
  return { supported, on, toggle: useCallback(() => setOn(!wanted.current), []) };
}
