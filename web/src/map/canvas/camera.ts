import { useCallback, useEffect, useRef, useState } from "react";
import type { Rect } from "./layout";

/** screen = world × k + (x, y) */
export interface Camera {
  x: number;
  y: number;
  k: number;
}

export const MIN_K = 0.06;
export const MAX_K = 2.5;

/** How much the map shows, from the zoom: project names and dots far out,
 * cards in the middle, the last thing each session was asked up close. */
export type Detail = "far" | "mid" | "near";

export function detailAt(k: number): Detail {
  return k < 0.32 ? "far" : k < 0.8 ? "mid" : "near";
}

const clampK = (k: number) => Math.min(MAX_K, Math.max(MIN_K, k));

/** Zooms by `factor`, keeping the world point under (sx, sy) where it is. */
export function zoomAt(cam: Camera, sx: number, sy: number, factor: number): Camera {
  const k = clampK(cam.k * factor);
  const f = k / cam.k;
  return { k, x: sx - (sx - cam.x) * f, y: sy - (sy - cam.y) * f };
}

/** The camera that fits `rect` into the viewport `view` (screen pixels),
 * zoomed in no further than `maxK`. */
export function fit(rect: Rect, view: Rect, maxK = 1, pad = 60): Camera {
  const k = clampK(Math.min((view.w - pad * 2) / rect.w, (view.h - pad * 2) / rect.h, maxK));
  return {
    k,
    x: view.x + view.w / 2 - (rect.x + rect.w / 2) * k,
    y: view.y + view.h / 2 - (rect.y + rect.h / 2) * k,
  };
}

const ease = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);

const STORE = "map:camera";

function stored(): Camera | null {
  try {
    const cam = JSON.parse(localStorage.getItem(STORE) ?? "null");
    return cam && [cam.x, cam.y, cam.k].every(Number.isFinite) ? cam : null;
  } catch {
    return null;
  }
}

/** The camera, kept per screen in localStorage, with animated moves. */
export function useCamera() {
  const restored = useRef(stored());
  const [cam, setCamState] = useState<Camera>(restored.current ?? { x: 80, y: 80, k: 0.5 });
  const camRef = useRef(cam);
  const anim = useRef<number | null>(null);

  const setCam = useCallback((next: Camera | ((c: Camera) => Camera)) => {
    if (anim.current !== null) {
      cancelAnimationFrame(anim.current);
      anim.current = null;
    }
    const value = typeof next === "function" ? next(camRef.current) : next;
    camRef.current = value;
    setCamState(value);
  }, []);

  /** Animates to `target`. The world point at `center` (screen pixels; the
   * window's middle by default) travels in a straight line while the zoom
   * changes evenly in log space, so big zooms don't swing sideways. */
  const flyTo = useCallback((target: Camera, center?: { x: number; y: number }, ms = 420) => {
    if (anim.current !== null) cancelAnimationFrame(anim.current);
    const from = camRef.current;
    const cx = center?.x ?? window.innerWidth / 2;
    const cy = center?.y ?? window.innerHeight / 2;
    const w0 = { x: (cx - from.x) / from.k, y: (cy - from.y) / from.k };
    const w1 = { x: (cx - target.x) / target.k, y: (cy - target.y) / target.k };
    const lk0 = Math.log(from.k);
    const lk1 = Math.log(target.k);
    const start = performance.now();
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / ms);
      const e = ease(t);
      const k = Math.exp(lk0 + (lk1 - lk0) * e);
      const wx = w0.x + (w1.x - w0.x) * e;
      const wy = w0.y + (w1.y - w0.y) * e;
      const value = t < 1 ? { k, x: cx - wx * k, y: cy - wy * k } : target;
      camRef.current = value;
      setCamState(value);
      anim.current = t < 1 ? requestAnimationFrame(step) : null;
    };
    anim.current = requestAnimationFrame(step);
  }, []);

  // Saved a moment after it settles.
  useEffect(() => {
    const t = setTimeout(() => {
      try {
        localStorage.setItem(STORE, JSON.stringify(cam));
      } catch {
        // Private mode: the view just isn't remembered.
      }
    }, 400);
    return () => clearTimeout(t);
  }, [cam]);

  return { cam, camRef, setCam, flyTo, restored: restored.current !== null };
}
