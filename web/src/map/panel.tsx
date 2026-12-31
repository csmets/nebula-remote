import { useEffect, useRef, useState, type ReactNode } from "react";
import { errorText } from "../api";

/** Esc closes the innermost thing first: a capturing listener on the
 * document runs before the map's own (on the window) and stops it. */
export function useEscape(active: boolean, onEscape: () => void) {
  const ref = useRef(onEscape);
  ref.current = onEscape;
  useEffect(() => {
    if (!active) return;
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      ref.current();
    };
    document.addEventListener("keydown", key, true);
    return () => document.removeEventListener("keydown", key, true);
  }, [active]);
}

export function PanelHeader({
  title,
  subtitle,
  lead,
  actions,
  onClose,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  lead?: ReactNode;
  actions?: ReactNode;
  onClose: () => void;
}) {
  return (
    <header className="flex items-center gap-3 border-b border-line px-4 py-3">
      {lead}
      <div className="min-w-0 flex-1">
        <div className="truncate font-semibold">{title}</div>
        {subtitle && <div className="truncate text-xs text-muted">{subtitle}</div>}
      </div>
      {actions}
      <button onClick={onClose} className="-mr-1 grid size-10 shrink-0 place-items-center rounded-lg text-muted hover:bg-surface-2 lg:mr-0 lg:size-8" aria-label="Close" title="Close (Esc)">
        <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round">
          <path d="M6 6l12 12M18 6L6 18" />
        </svg>
      </button>
    </header>
  );
}

export function Tabs<T extends string>({ value, options, onChange }: { value: T; options: [T, ReactNode][]; onChange: (v: T) => void }) {
  return (
    <nav className="flex border-b border-line px-2">
      {options.map(([v, label]) => (
        <button
          key={v}
          onClick={() => onChange(v)}
          className={`border-b-2 px-3 py-2 text-sm font-medium ${v === value ? "border-accent text-text" : "border-transparent text-muted hover:text-text"}`}
        >
          {label}
        </button>
      ))}
    </nav>
  );
}

/** A subtitle of crumbs: each shrinks with its own ellipsis. */
export function Crumbs({ children }: { children: ReactNode }) {
  return <span className="flex min-w-0 items-baseline gap-1 [&>*:first-child]:shrink-0">{children}</span>;
}

/** A link-like button inside a subtitle: to the project, or the branch. */
export function Crumb({ onClick, mono, children }: { onClick: () => void; mono?: boolean; children: ReactNode }) {
  return (
    <button onClick={onClick} className={`min-w-0 truncate text-left hover:text-text hover:underline ${mono ? "font-mono" : ""}`}>
      {children}
    </button>
  );
}

export interface MenuItem {
  label: string;
  hint?: string;
  keys?: string;
  danger?: boolean;
  onClick: () => void;
}

/** A button and a panel under it, closed by Esc or a click outside. */
export function Popover({
  button,
  label,
  buttonClass,
  role = "dialog",
  align = "right",
  width = "w-64",
  children,
}: {
  button: ReactNode;
  label: string;
  buttonClass: string;
  role?: "menu" | "dialog";
  align?: "left" | "right";
  width?: string;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEscape(open, () => setOpen(false));
  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => ref.current?.contains(e.target as Node) || setOpen(false);
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, [open]);
  return (
    <div ref={ref} className="relative">
      <button onClick={() => setOpen(!open)} aria-label={label} title={label} aria-haspopup={role} aria-expanded={open} className={buttonClass}>
        {button}
      </button>
      {open && (
        <div
          role={role}
          aria-label={label}
          className={`absolute top-full z-50 mt-1 ${width} overflow-hidden rounded-xl border border-line bg-surface shadow-xl ${align === "right" ? "right-0" : "left-0"}`}
        >
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

/** A button and the actions under it. */
export function Menu({
  items,
  label = "More actions",
  align = "right",
  button,
  buttonClass = "grid size-10 shrink-0 place-items-center rounded-lg text-muted hover:bg-surface-2 lg:size-8",
}: {
  items: (MenuItem | false | null | undefined)[];
  label?: string;
  align?: "left" | "right";
  button?: ReactNode;
  buttonClass?: string;
}) {
  const shown = items.filter((i): i is MenuItem => Boolean(i));
  return (
    <Popover
      label={label}
      role="menu"
      align={align}
      buttonClass={buttonClass}
      button={
        button ?? (
          <svg viewBox="0 0 24 24" className="size-4" fill="currentColor">
            <circle cx="5" cy="12" r="1.8" />
            <circle cx="12" cy="12" r="1.8" />
            <circle cx="19" cy="12" r="1.8" />
          </svg>
        )
      }
    >
      {(close) => (
        <div className="py-1">
          {shown.map((i) => (
            <button
              key={i.label}
              role="menuitem"
              onClick={() => {
                close();
                i.onClick();
              }}
              className={`flex w-full items-start gap-3 px-3.5 py-2 text-left text-sm hover:bg-surface-2 ${i.danger ? "text-red" : ""}`}
            >
              <span className="min-w-0 flex-1">
                {i.label}
                {i.hint && <span className="block text-xs text-muted">{i.hint}</span>}
              </span>
              {i.keys && <kbd className="mt-0.5 rounded border border-line px-1 font-mono text-[11px] text-muted">{i.keys}</kbd>}
            </button>
          ))}
        </div>
      )}
    </Popover>
  );
}

/** Asks before an action that can't be taken back, in the panel itself. */
export function Confirm({
  title,
  detail,
  yes,
  danger = true,
  onYes,
  onCancel,
}: {
  title: ReactNode;
  detail?: ReactNode;
  yes: string;
  danger?: boolean;
  onYes: () => Promise<unknown>;
  onCancel: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEscape(!busy, onCancel);
  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      await onYes();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };
  return (
    <div className={`space-y-2 border-b px-4 py-3 text-sm ${danger ? "border-red/30 bg-red/10" : "border-line bg-surface-2"}`}>
      <div className="font-medium">{title}</div>
      {detail && <div className="text-muted">{detail}</div>}
      {error && <div className="text-red">{error}</div>}
      <div className="flex gap-2 pt-0.5">
        <button
          autoFocus
          disabled={busy}
          onClick={run}
          className={`h-8 rounded-lg px-3 font-medium disabled:opacity-50 ${danger ? "bg-red text-white dark:text-bg" : "bg-accent text-white dark:text-bg"}`}
        >
          {busy ? `${yes}…` : yes}
        </button>
        <button disabled={busy} onClick={onCancel} className="h-8 rounded-lg bg-surface px-3 hover:bg-line">
          Cancel
        </button>
      </div>
    </div>
  );
}

/** A title turned into a field: Enter saves, Esc or leaving it cancels. */
export function RenameField({
  initial,
  placeholder,
  allowEmpty,
  onSave,
  onDone,
}: {
  initial: string;
  placeholder?: string;
  allowEmpty?: boolean;
  onSave: (name: string) => Promise<unknown>;
  onDone: () => void;
}) {
  const [value, setValue] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEscape(!busy, onDone);
  const save = async () => {
    const name = value.trim();
    if (name === initial.trim()) return onDone();
    if (!name && !allowEmpty) return setError("It needs a name");
    setBusy(true);
    setError(null);
    try {
      await onSave(name);
      onDone();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };
  return (
    <form
      className="min-w-0"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <input
        autoFocus
        value={value}
        disabled={busy}
        onChange={(e) => setValue(e.target.value)}
        onFocus={(e) => e.target.select()}
        onBlur={() => !busy && !error && onDone()}
        placeholder={placeholder}
        aria-label="New name"
        className="w-full rounded-md border border-accent bg-bg px-1.5 py-0.5 font-semibold outline-none"
      />
      <div className={`text-xs font-normal ${error ? "text-red" : "text-muted"}`}>{error ?? "Enter to save · Esc to cancel"}</div>
    </form>
  );
}
