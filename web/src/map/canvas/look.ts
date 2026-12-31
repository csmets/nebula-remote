import type { Heat } from "../model";

/** How a project's region and its cards take on their state's color, beyond
 * the dots and text every view shares (`HEAT_LOOK`). */
export const REGION_LOOK: Record<Heat, { edge: string; glow: string; fill: string }> = {
  needs: { edge: "border-red/70", glow: "shadow-[0_0_70px_-6px_var(--red)]", fill: "bg-red/30" },
  running: { edge: "border-amber/60", glow: "shadow-[0_0_60px_-12px_var(--amber)]", fill: "bg-amber/25" },
  done: { edge: "border-blue/60", glow: "shadow-[0_0_50px_-14px_var(--blue)]", fill: "bg-blue/25" },
  background: { edge: "border-green/60", glow: "", fill: "bg-green/20" },
  idle: { edge: "border-line", glow: "", fill: "bg-surface-2" },
};
