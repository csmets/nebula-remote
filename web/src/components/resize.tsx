import { useCallback, useEffect, useState, type PointerEvent as ReactPointerEvent } from "react";

/** A panel's width, kept per browser under `key` once a drag ends. */
export function useStoredWidth(key: string, initial: number): [number, (width: number, done: boolean) => void] {
  const [width, setWidth] = useState(() => {
    const saved = Number(localStorage.getItem(key));
    return saved > 0 ? saved : initial;
  });
  const resize = useCallback(
    (w: number, done: boolean) => {
      setWidth(w);
      if (!done) return;
      try {
        localStorage.setItem(key, String(w));
      } catch {
        // Private mode: it's back to the usual width next time.
      }
    },
    [key],
  );
  return [width, resize];
}

/** A panel's edge to drag: double-click for its usual width, or focus it
 * and use the arrow keys. `edge` is the side of the panel it sits on, so
 * a panel on the right is resized from its left edge. Place it inside the
 * panel, which must be positioned. */
export function ResizeHandle({
  edge,
  width,
  clamp,
  initial,
  onResize,
  label = "Resize the panel",
  className = "",
}: {
  edge: "left" | "right";
  /** The width as drawn now. */
  width: number;
  /** Keeps a width within what the screen allows. */
  clamp: (width: number) => number;
  initial: number;
  onResize: (width: number, done: boolean) => void;
  label?: string;
  /** Where it shows, such as only on wide screens. */
  className?: string;
}) {
  const [dragging, setDragging] = useState(false);
  // Dragging away from the panel widens it.
  const sign = edge === "left" ? -1 : 1;

  const start = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const handle = e.currentTarget;
    const x0 = e.clientX;
    const w0 = width;
    const widthAt = (x: number) => Math.round(clamp(w0 + sign * (x - x0)));
    handle.setPointerCapture(e.pointerId);
    setDragging(true);
    document.body.style.cursor = "col-resize";
    const move = (ev: PointerEvent) => onResize(widthAt(ev.clientX), false);
    const end = (ev: PointerEvent) => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      document.body.style.cursor = "";
      setDragging(false);
      onResize(widthAt(ev.clientX), true);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  };

  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width}
      aria-valuemin={Math.round(clamp(0))}
      aria-valuemax={Math.round(clamp(1e6))}
      tabIndex={0}
      title="Drag to resize · double-click for the usual width"
      onPointerDown={start}
      onDoubleClick={() => onResize(Math.round(clamp(initial)), true)}
      onKeyDown={(e) => {
        const step = e.shiftKey ? 160 : 40;
        if (e.key === "ArrowLeft") onResize(Math.round(clamp(width - sign * step)), true);
        else if (e.key === "ArrowRight") onResize(Math.round(clamp(width + sign * step)), true);
        else return;
        e.preventDefault();
      }}
      className={`group absolute inset-y-0 z-20 w-2.5 cursor-col-resize touch-none outline-none ${edge === "left" ? "-left-1" : "-right-1"} ${className}`}
    >
      <div
        className={`absolute top-1/2 left-1/2 h-14 w-1 -translate-x-1/2 -translate-y-1/2 rounded-full transition-opacity ${
          dragging ? "bg-accent opacity-100" : "bg-muted/60 opacity-0 group-hover:opacity-100 group-focus-visible:bg-accent group-focus-visible:opacity-100"
        }`}
      />
    </div>
  );
}

/** The window's width, kept current as it's resized. */
export function useViewportWidth() {
  const [width, setWidth] = useState(() => window.innerWidth);
  useEffect(() => {
    const on = () => setWidth(window.innerWidth);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  return width;
}
