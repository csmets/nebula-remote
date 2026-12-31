import { useCallback, useState } from "react";
import type { Machine } from "../api";
import { Switch } from "../components/form";
import { isQuiet, type ProjectCard } from "./cards";
import { Popover } from "./panel";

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
  /** Leave off the projects where nothing is going on: the lists' own. */
  hideQuiet: boolean;
  /** Leave off the projects with no sessions and no side worktrees: the
   * canvas's own, where the quiet ones keep their place. */
  hideEmpty: boolean;
}

const STORE = "map:filter";
const EVERYTHING: MapFilter = { labels: [], machine: null, hideQuiet: false, hideEmpty: false };

/** Whether the lists leave anything off. */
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
      return { labels: strings(f?.labels), machine: typeof f?.machine === "string" ? f.machine : null, hideQuiet: f?.hideQuiet === true, hideEmpty: f?.hideEmpty === true };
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

/** What both filters pick from: labels, then machines. */
interface Picks {
  filter: MapFilter;
  onChange: (f: MapFilter) => void;
  /** Every label in use, with how many projects have it. */
  known: [string, number][];
  /** The machines linked to this one. */
  machines: Machine[];
}

/** The labels to pick: one stays listed after its last project drops it, so
 * it can be unpicked. */
const listed = ({ filter, known }: Picks): [string, number][] => [
  ...known,
  ...filter.labels.filter((l) => !known.some(([k]) => k === l)).map((l): [string, number] => [l, 0]),
];

function LabelPills(picks: Picks) {
  const { filter, onChange } = picks;
  const toggle = (label: string) =>
    onChange({ ...filter, labels: filter.labels.includes(label) ? filter.labels.filter((l) => l !== label) : [...filter.labels, label] });
  return listed(picks).map(([label, count]) => (
    <button key={label} onClick={() => toggle(label)} aria-pressed={filter.labels.includes(label)} className={pill(filter.labels.includes(label))}>
      {label}
      <span className="font-normal text-muted">{count}</span>
    </button>
  ));
}

function MachinePills({ filter, onChange, machines }: Picks) {
  return [{ id: "", name: "This one", online: true }, ...machines].map((m) => (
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
  ));
}

const needing = (n: number) => (n === 1 ? "1 hidden session needs you" : `${n} hidden sessions need you`);

/** The filters over the lists: labels, machines, and the quiet projects. On
 * a phone they're one row to swipe. */
export function FilterRow({
  total,
  shown,
  hiddenNeeds,
  ...picks
}: Picks & {
  /** How many projects there are, and how many the filter leaves. */
  total: number;
  shown: number;
  /** Sessions waiting on you in the projects it leaves off. */
  hiddenNeeds: number;
}) {
  const { filter, onChange, machines } = picks;
  const caption = "hidden shrink-0 text-[13px] text-muted lg:inline";
  return (
    <div role="group" aria-label="Filter projects" className="mb-4 flex flex-wrap items-center gap-x-5 gap-y-2 lg:mb-5">
      <div className="-mx-4 flex min-w-0 basis-[calc(100%+2rem)] items-center gap-1.5 overflow-x-auto px-4 [scrollbar-width:none] lg:mx-0 lg:basis-auto lg:flex-wrap lg:gap-x-5 lg:gap-y-2 lg:overflow-visible lg:px-0">
        {listed(picks).length > 0 && (
          <div role="group" aria-label="Label" className="flex items-center gap-1.5 lg:flex-wrap">
            <span className={caption}>Label</span>
            <LabelPills {...picks} />
          </div>
        )}
        {machines.length > 0 && (
          <div role="group" aria-label="Machine" className="flex items-center gap-1.5 lg:flex-wrap">
            <span className={caption}>Machine</span>
            <MachinePills {...picks} />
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
          {hiddenNeeds > 0 && <span className="font-medium text-red">{needing(hiddenNeeds)}</span>}
          <button onClick={() => onChange({ ...filter, labels: [], machine: null, hideQuiet: false })} className="min-h-10 font-medium text-accent hover:underline lg:min-h-0">
            Show every project
          </button>
        </div>
      )}
    </div>
  );
}

/** The canvas's filter, folded into a button: the canvas has the room. */
export function FilterButton({
  empty,
  hidden,
  hiddenNeeds,
  ...picks
}: Picks & {
  /** How many projects have no sessions and no side worktrees. */
  empty: number;
  /** How many projects the filter leaves off. */
  hidden: number;
  /** Sessions waiting on you in those. */
  hiddenNeeds: number;
}) {
  const { filter, onChange, machines } = picks;
  const on = filter.hideEmpty || filter.labels.length > 0 || filter.machine !== null;
  const caption = "mb-2 text-xs font-semibold tracking-wide text-muted uppercase";
  return (
    <Popover
      label="Filter the canvas"
      align="left"
      width="w-[min(20rem,calc(100vw-2rem))]"
      buttonClass={`flex min-h-9 items-center gap-1.5 rounded-lg px-2 text-sm hover:bg-surface-2 lg:min-h-7 ${on ? "font-medium text-accent" : "text-muted"}`}
      button={
        <>
          <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" aria-hidden>
            <path d="M4 5h16l-6 7.5V19l-4-2v-4.5z" />
          </svg>
          {on ? `${hidden} hidden` : "Filter"}
          {hiddenNeeds > 0 && <span className="size-2 rounded-full bg-red" title={needing(hiddenNeeds)} />}
        </>
      }
    >
      {() => (
        <div className="space-y-4 p-3.5 text-sm whitespace-normal">
          <div className="flex items-start gap-3">
            <div className="min-w-0 flex-1">
              <div className="font-medium">
                Hide empty projects <kbd className="ml-1 rounded border border-line px-1 font-mono text-[11px] font-normal text-muted">h</kbd>
              </div>
              <p className="text-xs text-muted">{empty === 1 ? "1 project has" : `${empty} projects have`} no sessions or worktrees</p>
            </div>
            <Switch label="Hide empty projects" checked={filter.hideEmpty} onChange={(hideEmpty) => onChange({ ...filter, hideEmpty })} />
          </div>
          <div>
            <div className={caption}>Only with a label</div>
            {listed(picks).length === 0 ? (
              <p className="text-xs text-muted">Label projects from their panel, then pick a label here to show only those.</p>
            ) : (
              <div className="flex flex-wrap gap-1.5">
                <LabelPills {...picks} />
              </div>
            )}
          </div>
          {machines.length > 0 && (
            <div>
              <div className={caption}>Only on a machine</div>
              <div className="flex flex-wrap gap-1.5">
                <MachinePills {...picks} />
              </div>
            </div>
          )}
          {hiddenNeeds > 0 && <p className="text-xs text-red">{needing(hiddenNeeds)}.</p>}
          {on && (
            <button onClick={() => onChange({ ...filter, labels: [], machine: null, hideEmpty: false })} className="h-9 w-full rounded-lg bg-surface-2 font-medium hover:bg-line">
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
