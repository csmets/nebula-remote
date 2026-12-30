import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { api, apiPath, errorText, type Machine, type Tree } from "../api";
import { Popover } from "./panel";

/** The colors to pick from by name: the same list `nebula-remote color`
 * takes names from (server/src/colors.rs). Any other hex works too. */
export const PALETTE: { name: string; hex: string }[] = [
  { name: "red", hex: "#e5484d" },
  { name: "orange", hex: "#f76b15" },
  { name: "yellow", hex: "#e2b308" },
  { name: "lime", hex: "#7cb342" },
  { name: "green", hex: "#30a46c" },
  { name: "teal", hex: "#12a594" },
  { name: "cyan", hex: "#00a2c7" },
  { name: "blue", hex: "#0090ff" },
  { name: "indigo", hex: "#3e63dd" },
  { name: "violet", hex: "#6e56cf" },
  { name: "purple", hex: "#ab4aba" },
  { name: "pink", hex: "#d6409f" },
  { name: "brown", hex: "#a07553" },
  { name: "gray", hex: "#8b8d98" },
];

export const colorName = (hex: string) => PALETTE.find((p) => p.hex === hex.toLowerCase())?.name ?? hex;

/** A color faded into whatever is under it. */
export const tint = (hex: string, percent: number) => `color-mix(in srgb, ${hex} ${percent}%, transparent)`;

export function setWorktreeColor(worktreeId: string, color: string | null) {
  return api(apiPath`/api/worktrees/${worktreeId}/color`, { body: { color } });
}

/** A worktree's color as a dot; nothing when it has none. */
export function ColorDot({ color, className = "size-2.5", style }: { color?: string | null; className?: string; style?: CSSProperties }) {
  if (!color) return null;
  return <span className={`inline-block shrink-0 rounded-full ${className}`} style={{ background: color, ...style }} title={colorName(color)} />;
}

/** How long a custom color holds still before it's saved: the browser's
 * picker reports every step of a drag. */
const CUSTOM_SETTLE_MS = 350;

/** The palette, a custom color and, when `clearable`, none. A pick is saved
 * at once; `current` follows when the tree comes back. */
function Picker({
  current,
  clearable,
  onSave,
  onDone,
  note,
}: {
  current: string | null;
  clearable?: boolean;
  onSave: (color: string | null) => Promise<unknown>;
  onDone?: () => void;
  /** What's said under it about the color shown. */
  note: (shown: string | null) => ReactNode;
}) {
  const [shown, setShown] = useState(current);
  const [error, setError] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => setShown(current), [current]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const save = async (color: string | null, close: boolean) => {
    clearTimeout(timer.current);
    setShown(color);
    setError(null);
    try {
      await onSave(color);
      if (close) onDone?.();
    } catch (e) {
      setError(errorText(e));
      setShown(current);
    }
  };
  const custom = shown && !PALETTE.some((p) => p.hex === shown);

  return (
    <div className="space-y-3 p-3">
      <div className="grid grid-cols-7 gap-2" role="radiogroup" aria-label="Color">
        {PALETTE.map((p) => {
          const on = shown === p.hex;
          return (
            <button
              key={p.name}
              role="radio"
              aria-checked={on}
              aria-label={p.name}
              title={p.name}
              onClick={() => (on && clearable ? save(null, false) : save(p.hex, true))}
              className={`grid size-7 place-items-center rounded-full ring-offset-2 ring-offset-surface hover:scale-110 ${on ? "ring-2 ring-text" : ""}`}
              style={{ background: p.hex }}
            >
              {on && <Check />}
            </button>
          );
        })}
      </div>
      <div className="flex items-center gap-2">
        <label
          className={`flex h-8 cursor-pointer items-center gap-2 rounded-lg px-2.5 text-sm hover:bg-line ${custom ? "bg-surface-2 font-medium" : "bg-surface-2"}`}
          title="Any color"
        >
          <input
            type="color"
            value={shown ?? "#888888"}
            onChange={(e) => {
              const color = e.target.value;
              setShown(color);
              clearTimeout(timer.current);
              timer.current = setTimeout(() => save(color, false), CUSTOM_SETTLE_MS);
            }}
            aria-label="Custom color"
            className="size-5 cursor-pointer rounded border-0 bg-transparent p-0"
          />
          {custom ? shown : "Custom…"}
        </label>
        {shown && clearable && (
          <button onClick={() => save(null, true)} className="h-8 rounded-lg px-2.5 text-sm text-muted hover:bg-surface-2 hover:text-text">
            No color
          </button>
        )}
      </div>
      <p className={`text-xs ${error ? "text-red" : "text-muted"}`}>{error ?? note(shown)}</p>
    </div>
  );
}

/** The picker for one worktree. */
export function ColorPicker({ tree, worktreeId, onDone }: { tree: Tree; worktreeId: string; onDone?: () => void }) {
  // The other worktrees it's grouped with by color.
  const sharing = (color: string | null) =>
    color
      ? tree.worktrees
          .filter((w) => w.id !== worktreeId && w.color === color)
          .map((w) => {
            const project = tree.projects.find((p) => p.id === w.project_id)?.name ?? "";
            return `${project} · ${w.is_main ? "root" : w.branch}`;
          })
      : [];
  return (
    <Picker
      current={tree.worktrees.find((w) => w.id === worktreeId)?.color ?? null}
      clearable
      onSave={(color) => setWorktreeColor(worktreeId, color)}
      onDone={onDone}
      note={(shown) => {
        const others = sharing(shown);
        if (others.length === 0) return "Give worktrees that belong together one color, to see them as one on the map.";
        return `Same color as ${others.slice(0, 3).join(", ")}${others.length > 3 ? ` and ${others.length - 3} more` : ""}`;
      }}
    />
  );
}

/** A linked machine's color as a button, with the picker under it. */
export function MachineColorPopover({ machine, machines }: { machine: Machine; machines: Machine[] }) {
  const { color } = machine;
  // An older server has none to change.
  if (!color) return null;
  return (
    <Popover
      label={`${machine.name}'s color: ${colorName(color)}`}
      buttonClass="grid size-9 place-items-center rounded-lg bg-surface-2 hover:bg-line"
      width="w-72"
      button={<span className="size-4 rounded-full" style={{ background: color, boxShadow: `0 0 0 3px ${tint(color, 30)}` }} />}
    >
      {(close) => (
        <Picker
          current={color}
          onSave={(picked) => api(apiPath`/api/machines/${machine.id}/color`, { body: { color: picked } })}
          onDone={close}
          note={(shown) => {
            const same = machines.filter((m) => m.id !== machine.id && m.color === shown).map((m) => m.name);
            return same.length > 0 ? `Same color as ${same.join(", ")}` : "Pick one no other machine has, to tell its projects apart.";
          }}
        />
      )}
    </Popover>
  );
}

/** An outline in a linked machine's color, around a card about something on
 * it; none for this machine's own. A shadow, so it takes no room and leaves
 * the card's border to its status and its outline to keyboard focus. */
export function machineOutline(machine: Machine | undefined): CSSProperties | undefined {
  return machine?.color ? { boxShadow: `0 0 0 2px ${machine.color}` } : undefined;
}

function Check() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 text-white drop-shadow" fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 12.5l4.5 4.5L19 7.5" />
    </svg>
  );
}

/** A worktree's color as a button, with the picker under it. */
export function ColorPopover({ tree, worktreeId }: { tree: Tree; worktreeId: string }) {
  const color = tree.worktrees.find((w) => w.id === worktreeId)?.color;
  return (
    <Popover
      label={color ? `Color: ${colorName(color)}` : "Pick a color"}
      buttonClass="grid size-8 place-items-center rounded-lg hover:bg-surface-2"
      width="w-72"
      button={
        color ? (
          <span className="size-4 rounded-full" style={{ background: color, boxShadow: `0 0 0 3px ${tint(color, 30)}` }} />
        ) : (
          <span className="size-4 rounded-full border-2 border-dashed border-muted/60" />
        )
      }
    >
      {(close) => <ColorPicker tree={tree} worktreeId={worktreeId} onDone={close} />}
    </Popover>
  );
}
