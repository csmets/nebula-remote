import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { ago, api, apiPath, errorText, type Agent, type Dialog, type Screen, type Tree } from "../api";
import { useScreen } from "../pages/Session";
import { heatOf, type Heat } from "./model";
import { HEAT_LOOK, menuOn, type OpenMenu } from "./parts";
import { isOrchestrator, stateOf, type Row } from "./rows";

const SECTIONS: { heat: Exclude<Heat, "idle">; title: string }[] = [
  { heat: "needs", title: "Needs you" },
  { heat: "done", title: "Finished" },
  { heat: "running", title: "Working" },
  { heat: "background", title: "In background" },
];

/** More options than this are answered in the panel. */
const MAX_OPTIONS = 5;

/** How long the agent takes to move on from an answer. */
const MOVE_ON_MS = 800;

/** The left list: every session that wants you, whatever the map shows. */
export function Rail({
  tree,
  rows,
  now,
  selected,
  onOpen,
  onMenu,
  onHover,
}: {
  tree: Tree;
  /** Every session, unfiltered: `buildRows(tree)`. */
  rows: Row[];
  now: number;
  /** The session open in the panel. */
  selected: string | null;
  /** Opens a session, or an orchestrator, in the panel. */
  onOpen: (agentId: string) => void;
  onMenu: OpenMenu;
  /** The session under the pointer, so the map can point it out. */
  onHover: (agentId: string | null) => void;
}) {
  const items = [
    ...rows.map((r) => ({ agent: r.agent, place: r.machine ? `${r.project.name} on ${r.machine.name}` : r.project.name })),
    ...tree.agents.filter((a) => isOrchestrator(tree, a)).map((agent) => ({ agent, place: "Orchestrator" })),
  ].sort((a, b) => b.agent.status_changed_at - a.agent.status_changed_at);
  const sections = SECTIONS.map((s) => ({ ...s, items: items.filter((i) => heatOf(i.agent) === s.heat) })).filter((s) => s.items.length > 0);

  return (
    <div className="h-full space-y-5 overflow-y-auto px-2 py-4">
      {sections.length === 0 && <p className="px-2 text-[13px] text-muted">Nothing wants you right now.</p>}
      {sections.map((s) => (
        <section key={s.heat}>
          <h2 className={`px-2 pb-1 text-[13px] font-semibold ${HEAT_LOOK[s.heat].text}`}>
            {s.title} <span className="font-normal text-muted">{s.items.length}</span>
          </h2>
          {s.items.map(({ agent, place }) => (
            <Item
              key={agent.id}
              agent={agent}
              place={place}
              now={now}
              selected={selected === agent.id}
              onOpen={onOpen}
              onMenu={onMenu}
              onHover={onHover}
            />
          ))}
        </section>
      ))}
    </div>
  );
}

/** Tells the map which session is under the mouse; a tap would leave it
 * pointed at, so touch doesn't count. One that goes away from under the
 * mouse gets no leave event: that is told too. */
export function useHover(id: string, onHover: (id: string | null) => void) {
  const over = useRef(false);
  const latest = useRef(onHover);
  latest.current = onHover;
  useEffect(
    () => () => {
      if (over.current) latest.current(null);
    },
    [],
  );
  return {
    onPointerEnter: (e: ReactPointerEvent) => {
      if (e.pointerType !== "mouse") return;
      over.current = true;
      onHover(id);
    },
    onPointerLeave: () => {
      if (!over.current) return;
      over.current = false;
      onHover(null);
    },
  };
}

function Item({
  agent,
  place,
  now,
  selected,
  onOpen,
  onMenu,
  onHover,
}: {
  agent: Agent;
  /** Its project, and the machine that's on. */
  place: string;
  now: number;
  selected: boolean;
  onOpen: (agentId: string) => void;
  onMenu: OpenMenu;
  onHover: (agentId: string | null) => void;
}) {
  const hover = useHover(agent.id, onHover);
  const heat = heatOf(agent);
  const state = heat === "running" || heat === "background" ? stateOf(agent, now) : null;
  return (
    <div {...hover} className={`rounded-lg hover:bg-surface-2 ${selected ? "bg-surface-2" : ""}`}>
      <button
        type="button"
        onClick={() => onOpen(agent.id)}
        onContextMenu={menuOn(onMenu, "agent", agent.id)}
        aria-current={selected || undefined}
        className="block w-full rounded-lg px-2 py-1.5 text-left"
      >
        <span className="flex items-baseline gap-2">
          <span className="min-w-0 flex-1 truncate text-sm font-medium" title={agent.name}>
            {agent.name}
          </span>
          <span className="shrink-0 text-xs text-muted">{ago(agent.status_changed_at, now)}</span>
        </span>
        <span className="block truncate text-[13px] text-muted" title={state?.title}>
          {place}
          {state && ` · ${state.text}`}
        </span>
      </button>
      {heat === "needs" && <Waiting id={agent.id} onOpen={onOpen} />}
    </div>
  );
}

/** What a dialog asks, wherever its cursor is: two that differ here are two
 * questions, even when both say "Yes" and "No". */
const askedBy = (d: Dialog) => JSON.stringify([d.prompt, d.multi, d.options.map((o) => [o.label, o.detail])]);

/** What a waiting session asks, answered in place. Only these read their
 * screens, so it's a component of its own. */
function Waiting({ id, onOpen }: { id: string; onOpen: (agentId: string) => void }) {
  const [screen, refresh] = useScreen(id, "slow");
  const dialog = screen?.dialog ?? null;
  const [busy, setBusy] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The question that shows in full. Nothing is approved with part of it out
  // of sight.
  const [seen, setSeen] = useState<string | null>(null);
  const sending = useRef(false);

  // An answer shows once the screen is read again: until then, stay busy.
  useEffect(() => {
    if (!sending.current) setBusy(null);
  }, [dialog]);

  const choose = async (asked: Dialog, index: number) => {
    if (sending.current) return;
    sending.current = true;
    setBusy(index);
    setError(null);
    try {
      // The question shown can be seconds old, and the server checks only the
      // label: the "Yes" to one command must not answer the next one's.
      const current = await api<Screen>(apiPath`/api/agents/${id}/screen`);
      if (!current.dialog || askedBy(current.dialog) !== askedBy(asked)) throw new Error("The question changed. Have another look.");
      await api(apiPath`/api/agents/${id}/choose`, { body: { index, label: asked.options[index].label } });
      setTimeout(refresh, MOVE_ON_MS);
    } catch (e) {
      setError(errorText(e));
      setBusy(null);
      refresh();
    } finally {
      sending.current = false;
    }
  };

  if (!dialog && !error) return null;
  const prompt = dialog?.prompt.map((l) => l.trim()).filter(Boolean).join("\n");
  const inPanel = dialog && (dialog.multi || dialog.options.length > MAX_OPTIONS);
  const small = "max-w-full rounded-lg border border-line bg-surface px-2.5 py-1 text-left text-[13px] break-words hover:border-accent disabled:opacity-50";
  return (
    <div className="space-y-2 px-2 pb-2">
      {prompt && <Prompt key={prompt} text={prompt} onSeen={setSeen} />}
      {dialog && (inPanel || !prompt || seen === prompt) && (
        <div className="flex flex-wrap gap-1.5">
          {inPanel ? (
            <button type="button" onClick={() => onOpen(id)} className={small}>
              Open to answer
            </button>
          ) : (
            <>
              {dialog.options.map(
                (option, i) =>
                  !option.free_text && (
                    <button
                      key={i}
                      type="button"
                      disabled={busy !== null}
                      aria-busy={busy === i}
                      title={option.detail || undefined}
                      onClick={() => choose(dialog, i)}
                      className={small}
                    >
                      {option.label}
                      {busy === i && (
                        <span className="ml-1.5 inline-block size-3 animate-spin rounded-full border-2 border-accent border-t-transparent align-[-2px]" />
                      )}
                    </button>
                  ),
              )}
              {dialog.options.some((o) => o.free_text) && (
                <button type="button" disabled={busy !== null} onClick={() => onOpen(id)} className={small}>
                  Answer in chat
                </button>
              )}
            </>
          )}
        </div>
      )}
      {error && (
        <p role="alert" className="text-[13px] break-words text-red">
          {error}
        </p>
      )}
    </div>
  );
}

/** The question, in four lines. A longer one opens up. `onSeen` hears its
 * text while all of it shows, and null while some is folded away or it isn't
 * known yet: only then can it be answered. */
function Prompt({ text, onSeen }: { text: string; onSeen: (text: string | null) => void }) {
  const box = useRef<HTMLParagraphElement>(null);
  const [all, setAll] = useState(false);
  const [cut, setCut] = useState<boolean | null>(null);
  useEffect(() => {
    const el = box.current;
    if (!el || all) return;
    // Again when its size changes: the list has none while it's hidden.
    const measure = new ResizeObserver(() => setCut(el.clientHeight === 0 ? null : el.scrollHeight > el.clientHeight + 1));
    measure.observe(el);
    return () => measure.disconnect();
  }, [all]);
  const seen = all || cut === false;
  useEffect(() => {
    onSeen(seen ? text : null);
    return () => onSeen(null);
  }, [seen, text, onSeen]);
  return (
    <div className="text-[13px]">
      <p ref={box} className={`break-words whitespace-pre-line ${all ? "" : "line-clamp-4"}`}>
        {text}
      </p>
      {cut && (
        <button type="button" onClick={() => setAll(!all)} aria-expanded={all} className="text-left text-accent hover:underline">
          {all ? "Show less" : "Show all of it to answer"}
        </button>
      )}
    </div>
  );
}
