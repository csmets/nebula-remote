import { useCallback, useState } from "react";
import { Switch } from "../components/form";
import { isEmpty, type ProjectNode } from "./model";
import { Popover } from "./panel";

/** Labels by project id: set from a project's panel and kept on the PC, so
 * every screen has the same ones. */
export type Labels = Record<string, string[]>;

/** Which projects the map shows. Kept per screen: the phone can show less
 * than the desk does. */
export interface MapFilter {
  /** Leave off the projects with no sessions and no side worktrees. */
  hideEmpty: boolean;
  /** Only the projects with one of these labels; none means any project. */
  labels: string[];
}

const STORE = "map:filter";
const EVERYTHING: MapFilter = { hideEmpty: false, labels: [] };

export const isFiltering = (f: MapFilter) => f.hideEmpty || f.labels.length > 0;

export function passes(node: ProjectNode, labels: string[] | undefined, f: MapFilter) {
  if (f.hideEmpty && isEmpty(node)) return false;
  return f.labels.length === 0 || f.labels.some((l) => labels?.includes(l));
}

export function useMapFilter() {
  const [filter, setState] = useState<MapFilter>(() => {
    try {
      const f = JSON.parse(localStorage.getItem(STORE) ?? "null");
      return { hideEmpty: f?.hideEmpty === true, labels: strings(f?.labels) };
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

const chip = (on: boolean) =>
  `flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium ${
    on ? "border-accent bg-accent/15 text-accent" : "border-line bg-surface-2 text-text hover:border-muted/50"
  }`;

/** The map's filter, in the top bar. */
export function FilterButton({
  filter,
  onChange,
  known,
  empty,
  hidden,
  hiddenNeeds,
}: {
  filter: MapFilter;
  onChange: (f: MapFilter) => void;
  /** Every label in use, with how many projects have it. */
  known: [string, number][];
  /** How many projects have no sessions and no side worktrees. */
  empty: number;
  /** How many projects the filter leaves off. */
  hidden: number;
  /** Sessions waiting on you in those. */
  hiddenNeeds: number;
}) {
  const on = isFiltering(filter);
  const toggle = (label: string) =>
    onChange({
      ...filter,
      labels: filter.labels.includes(label) ? filter.labels.filter((l) => l !== label) : [...filter.labels, label],
    });
  // A picked label stays listed after its last project drops it, so it can be unpicked.
  const listed: [string, number][] = [...known, ...filter.labels.filter((l) => !known.some(([k]) => k === l)).map((l): [string, number] => [l, 0])];
  return (
    <Popover
      label="Filter the map"
      align="left"
      width="w-[min(18rem,calc(100vw-2rem))]"
      buttonClass={`flex items-center gap-1.5 rounded-lg px-2 py-1 text-sm hover:bg-surface-2 ${on ? "font-medium text-accent" : "text-muted"}`}
      button={
        <>
          <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round">
            <path d="M4 5h16l-6 7.5V19l-4-2v-4.5z" />
          </svg>
          {on ? (
            <span className="tabular-nums">
              {hidden}
              <span className="hidden sm:inline"> hidden</span>
            </span>
          ) : (
            <span className="hidden sm:inline">Filter</span>
          )}
          {hiddenNeeds > 0 && <span className="size-2 rounded-full bg-red" title={`${hiddenNeeds} hidden session${hiddenNeeds === 1 ? "" : "s"} need you`} />}
        </>
      }
    >
      {() => (
        <div className="space-y-4 p-3.5 text-sm whitespace-normal">
          <div className="flex items-start gap-3">
            <div className="min-w-0 flex-1">
              <div className="font-medium">
                Hide empty projects <kbd className="ml-1 rounded border border-line px-1 font-mono text-[11px] font-normal text-muted">H</kbd>
              </div>
              <p className="text-xs text-muted">{empty === 1 ? "1 project has" : `${empty} projects have`} no sessions or worktrees</p>
            </div>
            <Switch label="Hide empty projects" checked={filter.hideEmpty} onChange={(hideEmpty) => onChange({ ...filter, hideEmpty })} />
          </div>
          <div>
            <div className="mb-2 text-xs font-semibold tracking-wide text-muted uppercase">Only with a label</div>
            {listed.length === 0 ? (
              <p className="text-xs text-muted">Label projects from their panel, then pick a label here to show only those.</p>
            ) : (
              <div className="flex flex-wrap gap-1.5">
                {listed.map(([label, count]) => (
                  <button key={label} onClick={() => toggle(label)} aria-pressed={filter.labels.includes(label)} className={chip(filter.labels.includes(label))}>
                    {label}
                    <span className="font-normal text-muted">{count}</span>
                  </button>
                ))}
              </div>
            )}
            {filter.labels.length > 1 && <p className="mt-2 text-xs text-muted">Showing projects with any of these.</p>}
          </div>
          {hiddenNeeds > 0 && (
            <p className="text-xs text-red">
              {hiddenNeeds === 1 ? "1 hidden session needs" : `${hiddenNeeds} hidden sessions need`} you.
            </p>
          )}
          {on && (
            <button onClick={() => onChange(EVERYTHING)} className="h-8 w-full rounded-lg bg-surface-2 font-medium hover:bg-line">
              Show every project
            </button>
          )}
        </div>
      )}
    </Popover>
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
