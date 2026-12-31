import { useCallback, useState } from "react";
import type { Machine } from "../api";
import { isQuiet, type ProjectCard } from "./cards";

/** Labels by project id: set from a project's panel and kept on the PC, so
 * every screen has the same ones. */
export type Labels = Record<string, string[]>;

/** Which projects the map shows. Kept per screen: the phone can show less
 * than the desk does. */
export interface MapFilter {
  /** Only the projects with one of these labels; none means any project. */
  labels: string[];
  /** Only what's on this linked machine ("" is this one); null: on any. */
  machine: string | null;
  /** Leave off the projects where nothing is going on. */
  hideQuiet: boolean;
}

const STORE = "map:filter";
export const EVERYTHING: MapFilter = { labels: [], machine: null, hideQuiet: false };

export const isFiltering = (f: MapFilter) => f.hideQuiet || f.labels.length > 0 || f.machine !== null;

export function passes(card: ProjectCard, f: MapFilter) {
  if (f.hideQuiet && isQuiet(card)) return false;
  if (f.machine !== null && !card.projects.some((p) => (p.machine ?? "") === f.machine)) return false;
  return f.labels.length === 0 || f.labels.some((l) => card.labels.includes(l));
}

export function useMapFilter() {
  const [filter, setState] = useState<MapFilter>(() => {
    try {
      const f = JSON.parse(localStorage.getItem(STORE) ?? "null");
      return { labels: strings(f?.labels), machine: typeof f?.machine === "string" ? f.machine : null, hideQuiet: f?.hideQuiet === true };
    } catch {
      return EVERYTHING;
    }
  });
  const setFilter = useCallback((f: MapFilter) => {
    setState(f);
    try {
      localStorage.setItem(STORE, JSON.stringify(f));
    } catch {
      // Private mode: it lasts until the page closes.
    }
  }, []);
  return [filter, setFilter] as const;
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);

/** The labels as the PC keeps them, minus anything malformed. */
export function readLabels(raw: unknown): Labels {
  const out: Labels = {};
  if (raw && typeof raw === "object") {
    for (const [id, list] of Object.entries(raw)) {
      const l = strings(list);
      if (l.length > 0) out[id] = l;
    }
  }
  return out;
}

/** A label as kept: trimmed, single spaced, lower case, short. */
export const cleanLabel = (s: string) => s.trim().replace(/\s+/g, " ").toLowerCase().slice(0, 32);

const pill = (on: boolean) =>
  `flex h-10 shrink-0 items-center gap-1.5 rounded-full border px-3 text-[13px] font-medium whitespace-nowrap lg:h-[30px] ${
    on ? "border-accent bg-accent/15 text-accent" : "border-line hover:bg-surface-2"
  }`;

/** The filters over the map: labels, machines, and the quiet projects. On a
 * phone they're one row to swipe. */
export function FilterRow({
  filter,
  onChange,
  known,
  machines,
  total,
  shown,
  hiddenNeeds,
}: {
  filter: MapFilter;
  onChange: (f: MapFilter) => void;
  /** Every label in use, with how many projects have it. */
  known: [string, number][];
  /** The machines linked to this one. */
  machines: Machine[];
  /** How many projects there are, and how many the filter leaves. */
  total: number;
  shown: number;
  /** Sessions waiting on you in the projects it leaves off. */
  hiddenNeeds: number;
}) {
  const toggle = (label: string) =>
    onChange({ ...filter, labels: filter.labels.includes(label) ? filter.labels.filter((l) => l !== label) : [...filter.labels, label] });
  // A picked label stays listed after its last project drops it, so it can be unpicked.
  const listed: [string, number][] = [...known, ...filter.labels.filter((l) => !known.some(([k]) => k === l)).map((l): [string, number] => [l, 0])];
  const caption = "hidden shrink-0 text-[13px] text-muted lg:inline";
  return (
    <div role="group" aria-label="Filter projects" className="mb-4 flex flex-wrap items-center gap-x-5 gap-y-2 lg:mb-5">
      <div className="-mx-4 flex min-w-0 basis-[calc(100%+2rem)] items-center gap-1.5 overflow-x-auto px-4 [scrollbar-width:none] lg:mx-0 lg:basis-auto lg:flex-wrap lg:gap-x-5 lg:gap-y-2 lg:overflow-visible lg:px-0">
        {listed.length > 0 && (
          <div role="group" aria-label="Label" className="flex items-center gap-1.5 lg:flex-wrap">
            <span className={caption}>Label</span>
            {listed.map(([label, count]) => (
              <button key={label} onClick={() => toggle(label)} aria-pressed={filter.labels.includes(label)} className={pill(filter.labels.includes(label))}>
                {label}
                <span className="font-normal text-muted">{count}</span>
              </button>
            ))}
          </div>
        )}
        {machines.length > 0 && (
          <div role="group" aria-label="Machine" className="flex items-center gap-1.5 lg:flex-wrap">
            <span className={caption}>Machine</span>
            {[{ id: "", name: "This one", online: true }, ...machines].map((m) => (
              <button
                key={m.id}
                onClick={() => onChange({ ...filter, machine: filter.machine === m.id ? null : m.id })}
                aria-pressed={filter.machine === m.id}
                title={m.online ? undefined : `${m.name} can't be reached`}
                className={pill(filter.machine === m.id)}
              >
                {m.name}
                {!m.online && <span className="font-normal text-amber">offline</span>}
              </button>
            ))}
          </div>
        )}
        <button onClick={() => onChange({ ...filter, hideQuiet: !filter.hideQuiet })} aria-pressed={filter.hideQuiet} className={pill(filter.hideQuiet)}>
          Hide quiet projects
          <kbd className="hidden rounded border border-line px-1 font-mono text-[11px] font-normal text-muted lg:inline">h</kbd>
        </button>
      </div>
      {isFiltering(filter) && (
        <div role="status" className="flex flex-wrap items-center gap-x-3 text-[13px] text-muted">
          <span>
            {shown} of {total} projects
          </span>
          {hiddenNeeds > 0 && <span className="font-medium text-red">{hiddenNeeds === 1 ? "1 hidden session needs you" : `${hiddenNeeds} hidden sessions need you`}</span>}
          <button onClick={() => onChange(EVERYTHING)} className="min-h-10 font-medium text-accent hover:underline lg:min-h-0">
            Show every project
          </button>
        </div>
      )}
    </div>
  );
}

/** A project's labels, in its panel: add one, or take one off. */
export function LabelEditor({ labels, known, onChange }: { labels: string[]; known: string[]; onChange: (labels: string[]) => void }) {
  const [draft, setDraft] = useState("");
  const add = () => {
    const label = cleanLabel(draft);
    setDraft("");
    if (label && !labels.includes(label)) onChange([...labels, label].sort());
  };
  const suggestions = known.filter((l) => !labels.includes(l));
  return (
    <div className="px-4 pb-3">
      <div className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">Labels</div>
      <div className="flex flex-wrap items-center gap-1.5">
        {labels.map((l) => (
          <span key={l} className="flex items-center gap-1 rounded-full border border-line bg-surface-2 py-0.5 pr-1 pl-2.5 text-xs font-medium">
            {l}
            <button
              onClick={() => onChange(labels.filter((x) => x !== l))}
              aria-label={`Take off “${l}”`}
              title="Take it off"
              className="grid size-5 place-items-center rounded-full text-muted hover:bg-line hover:text-text"
            >
              <svg viewBox="0 0 24 24" className="size-3" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round">
                <path d="M6 6l12 12M18 6L6 18" />
              </svg>
            </button>
          </span>
        ))}
        <form
          className="min-w-32 flex-1"
          onSubmit={(e) => {
            e.preventDefault();
            add();
          }}
        >
          <input
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            list="map-labels"
            maxLength={32}
            placeholder={labels.length ? "Add another…" : "Add a label, like work…"}
            aria-label="Add a label"
            className="h-7 w-full rounded-full border border-dashed border-line bg-transparent px-2.5 text-xs outline-none placeholder:text-muted focus:border-accent focus:border-solid"
          />
          <datalist id="map-labels">
            {suggestions.map((l) => (
              <option key={l} value={l} />
            ))}
          </datalist>
        </form>
      </div>
    </div>
  );
}
