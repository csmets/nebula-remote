import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { ago, api, apiPath, ApiError, errorText, projectsByActivity, type Note, type Notes, type Tree } from "../api";
import { Header, StatusDot, useNow } from "../components/ui";
import { useEscape } from "../map/panel";
import { useLive } from "../tree";

/** A note to start a session from, and the text it starts with. */
export type FromNote = { project: string; note: string; prompt: string };

const LAST_PROJECT = "nebula-remote.notes.project";

/** A project's notes, kept fresh while they're on screen: the phone and the
 * PC can both be writing them. */
export function useNotes(projectId: string) {
  const [data, setData] = useState<Notes | null>(null);
  const [error, setError] = useState<string | null>(null);
  // A load that started before a change would bring back the notes as they
  // were: it's dropped, and the one after the change counts.
  const changes = useRef(0);

  const load = useCallback(async () => {
    const at = changes.current;
    try {
      const fresh = await api<Notes>(apiPath`/api/projects/${projectId}/notes`);
      if (changes.current === at) setData(fresh);
      setError(null);
    } catch (e) {
      setError(errorText(e));
    }
  }, [projectId]);

  useEffect(() => {
    setData(null);
    load();
    const visible = () => document.visibilityState === "visible" && load();
    const t = setInterval(visible, 5000);
    document.addEventListener("visibilitychange", visible);
    window.addEventListener("focus", visible);
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", visible);
      window.removeEventListener("focus", visible);
    };
  }, [load]);

  const change = useCallback(
    async <T,>(request: () => Promise<T>, local: (notes: Note[], result: T) => Note[]) => {
      changes.current++;
      try {
        const result = await request();
        setData((d) => d && { ...d, notes: local(d.notes, result) });
        return result;
      } finally {
        load();
      }
    },
    [load],
  );

  const add = (text: string) =>
    change(
      () => api<Note>(apiPath`/api/projects/${projectId}/notes`, { body: { text } }),
      (notes, note) => [...notes, note],
    );
  const edit = (id: string, body: { text?: string; base?: number; done?: boolean }) =>
    change(
      () => api<Note>(apiPath`/api/projects/${projectId}/notes/${id}`, { body }),
      (notes, note) => notes.map((n) => (n.id === note.id ? note : n)),
    );
  const remove = (id: string) =>
    change(
      () => api(apiPath`/api/projects/${projectId}/notes/${id}/delete`, { method: "POST" }),
      (notes) => notes.filter((n) => n.id !== id),
    );

  return { projectId, notes: data?.notes ?? null, error, add, edit, remove, reload: load };
}

export type NotesState = ReturnType<typeof useNotes>;

/** How many notes are still to do. */
export const openCount = (state: NotesState) => state.notes?.filter((n) => !n.done).length ?? 0;

/** The text selected inside one note, if any: what a session would start
 * with. A selection that runs past the note is cut to it. */
function useNoteSelection(root: RefObject<HTMLElement | null>) {
  const [picked, setPicked] = useState<{ note: string; text: string } | null>(null);
  useEffect(() => {
    const read = () => {
      const s = document.getSelection();
      if (!s || s.isCollapsed || s.rangeCount === 0 || !root.current) return setPicked(null);
      const range = s.getRangeAt(0);
      const touched = [...root.current.querySelectorAll<HTMLElement>("[data-note-text]")].filter((el) => range.intersectsNode(el));
      if (touched.length !== 1) return setPicked(null);
      const el = touched[0];
      const whole = document.createRange();
      whole.selectNodeContents(el);
      const part = range.cloneRange();
      if (part.compareBoundaryPoints(Range.START_TO_START, whole) < 0) part.setStart(whole.startContainer, whole.startOffset);
      if (part.compareBoundaryPoints(Range.END_TO_END, whole) > 0) part.setEnd(whole.endContainer, whole.endOffset);
      const text = part.toString().trim();
      setPicked(text ? { note: el.dataset.noteText!, text } : null);
    };
    document.addEventListener("selectionchange", read);
    return () => document.removeEventListener("selectionchange", read);
  }, [root]);
  return picked;
}

/** A button that acts before a tap can clear the text selection it's
 * about: on the press, not the release. The keyboard still clicks it. */
function PressButton({ onPress, className, children, title }: { onPress: () => void; className: string; children: React.ReactNode; title?: string }) {
  return (
    <button
      type="button"
      title={title}
      className={className}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        onPress();
      }}
      onClick={(e) => e.detail === 0 && onPress()}
    >
      {children}
    </button>
  );
}

/** A project's notes: a box to jot one down, the ones still to do, then
 * the done ones. Select some of a note's text to start a session on it. */
export function NoteList({
  projectId,
  state,
  onStart,
  openSession,
}: {
  projectId: string;
  state: NotesState;
  onStart: (from: FromNote) => void;
  openSession: (agentId: string) => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const picked = useNoteSelection(root);
  const [showDone, setShowDone] = useState(false);
  const { notes, error } = state;

  const open = (notes ?? []).filter((n) => !n.done).sort((a, b) => b.created_at - a.created_at);
  const done = (notes ?? []).filter((n) => n.done).sort((a, b) => b.updated_at - a.updated_at);
  const start = (note: Note, text?: string) => onStart({ project: projectId, note: note.id, prompt: text ?? note.text });
  const card = (n: Note) => (
    <NoteCard
      key={n.id}
      note={n}
      state={state}
      selected={picked?.note === n.id ? picked.text : null}
      onStart={(text) => start(n, text)}
      openSession={openSession}
    />
  );

  return (
    <div ref={root} className="space-y-3">
      <NewNote onAdd={state.add} />
      {error && <p className="rounded-lg bg-red/10 p-3 text-sm text-red">{error}</p>}
      {notes && notes.length === 0 && (
        <p className="px-1 py-4 text-center text-sm text-muted">
          No notes yet. Jot down what to do next; select some of a note later to start a session on it.
        </p>
      )}
      {open.length > 0 && <ul className="space-y-2">{open.map(card)}</ul>}
      {notes && open.length === 0 && done.length > 0 && <p className="px-1 text-sm text-muted">Everything here is done.</p>}
      {done.length > 0 && (
        <section className="space-y-2">
          <button
            type="button"
            onClick={() => setShowDone(!showDone)}
            aria-expanded={showDone}
            className="flex items-center gap-1 px-1 text-xs font-semibold tracking-wide text-muted uppercase hover:text-text"
          >
            <svg
              viewBox="0 0 24 24"
              className={`size-3.5 transition-transform ${showDone ? "rotate-90" : ""}`}
              fill="none"
              stroke="currentColor"
              strokeWidth="2.4"
            >
              <path d="M9 6l6 6-6 6" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
            Done <span className="font-normal">{done.length}</span>
          </button>
          {showDone && <ul className="space-y-2">{done.map(card)}</ul>}
        </section>
      )}
      {picked && (
        <div className="sticky bottom-0 pt-1 pb-[max(0.5rem,env(safe-area-inset-bottom))]">
          <PressButton
            onPress={() => {
              const note = notes?.find((n) => n.id === picked.note);
              if (note) start(note, picked.text);
            }}
            className="flex h-11 w-full items-center justify-center gap-2 rounded-xl bg-accent px-4 text-sm font-medium text-white shadow-lg dark:text-bg"
          >
            <PlayIcon />
            <span className="truncate">Start a session on “{oneLine(picked.text)}”</span>
          </PressButton>
        </div>
      )}
    </div>
  );
}

const oneLine = (text: string, max = 40) => {
  const line = text.replace(/\s+/g, " ").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
};

function PlayIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0" fill="currentColor">
      <path d="M8 5.5v13a1 1 0 001.5.86l11-6.5a1 1 0 000-1.72l-11-6.5A1 1 0 008 5.5z" />
    </svg>
  );
}

/** A textarea that grows with what's typed into it. */
export function GrowingText({
  value,
  onChange,
  onSubmit,
  onCancel,
  placeholder,
  autoFocus,
}: {
  value: string;
  onChange: (v: string) => void;
  onSubmit: () => void;
  onCancel?: () => void;
  placeholder?: string;
  autoFocus?: boolean;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight + 2, 480)}px`;
  }, [value]);
  useEffect(() => {
    const el = ref.current;
    if (autoFocus && el) {
      el.focus();
      el.setSelectionRange(el.value.length, el.value.length);
    }
  }, [autoFocus]);
  useEscape(Boolean(onCancel), () => onCancel?.());
  return (
    <textarea
      ref={ref}
      rows={2}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
          e.preventDefault();
          onSubmit();
        }
      }}
      placeholder={placeholder}
      className="block w-full resize-none rounded-lg border border-line bg-surface px-3 py-2.5 text-[15px] leading-relaxed outline-none focus:border-accent"
    />
  );
}

function NewNote({ onAdd }: { onAdd: (text: string) => Promise<Note> }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const add = async () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      await onAdd(text);
      setText("");
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="space-y-2">
      <GrowingText value={text} onChange={setText} onSubmit={add} placeholder="Jot down something to do… (Ctrl+Enter to add)" />
      {error && <p className="text-sm text-red">{error}</p>}
      {text.trim() && (
        <div className="flex justify-end">
          <button
            type="button"
            onClick={add}
            disabled={busy}
            className="h-9 rounded-lg bg-accent px-4 text-sm font-medium text-white disabled:opacity-50 dark:text-bg"
          >
            {busy ? "Adding…" : "Add note"}
          </button>
        </div>
      )}
    </div>
  );
}

function NoteCard({
  note,
  state,
  selected,
  onStart,
  openSession,
}: {
  note: Note;
  state: NotesState;
  /** The text selected in it, if any. */
  selected: string | null;
  onStart: (text?: string) => void;
  openSession: (agentId: string) => void;
}) {
  const now = useNow();
  const [editing, setEditing] = useState<{ draft: string; base: number; theirs?: string } | null>(null);
  const [deleting, setDeleting] = useState(false);
  const hadSelection = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const act = async (run: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await run();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    if (!editing || !editing.draft.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await state.edit(note.id, { text: editing.draft, base: editing.base });
      setEditing(null);
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        // Changed on the other screen meanwhile: keep this draft, show
        // theirs, and let a second save put this one over it.
        const fresh = await api<Notes>(apiPath`/api/projects/${state.projectId}/notes`).catch(() => null);
        const current = fresh?.notes.find((n) => n.id === note.id);
        if (current) {
          setEditing({ ...editing, base: current.updated_at, theirs: current.text });
          setError("Changed on another screen while you were editing. Save again to keep yours.");
        } else setError(errorText(e));
      } else setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <li className={`rounded-xl border border-line bg-surface ${note.done ? "opacity-70" : ""}`}>
      <div className="flex gap-3 p-3">
        <button
          type="button"
          role="checkbox"
          aria-checked={note.done}
          aria-label={note.done ? "Mark as not done" : "Mark as done"}
          disabled={busy}
          onClick={() => act(() => state.edit(note.id, { done: !note.done }))}
          className={`mt-0.5 grid size-5 shrink-0 place-items-center rounded-md border-2 ${note.done ? "border-accent bg-accent text-white dark:text-bg" : "border-muted/60 hover:border-accent"}`}
        >
          {note.done && (
            <svg
              viewBox="0 0 24 24"
              className="size-3.5"
              fill="none"
              stroke="currentColor"
              strokeWidth="3.2"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d="M5 12.5l4.5 4.5L19 7.5" />
            </svg>
          )}
        </button>
        <div className="min-w-0 flex-1">
          {editing ? (
            <div className="space-y-2">
              <GrowingText
                value={editing.draft}
                onChange={(draft) => setEditing({ ...editing, draft })}
                onSubmit={save}
                onCancel={() => {
                  setEditing(null);
                  setError(null);
                }}
                autoFocus
              />
              {editing.theirs !== undefined && (
                <div className="rounded-lg border border-line bg-surface-2 p-2.5 text-sm">
                  <div className="mb-1 text-xs font-semibold tracking-wide text-muted uppercase">It now reads</div>
                  <div className="break-words whitespace-pre-wrap">{editing.theirs}</div>
                </div>
              )}
              {error && <p className="text-sm text-red">{error}</p>}
              <div className="flex gap-2">
                <button
                  type="button"
                  onClick={save}
                  disabled={busy || !editing.draft.trim()}
                  className="h-9 rounded-lg bg-accent px-4 text-sm font-medium text-white disabled:opacity-50 dark:text-bg"
                >
                  {busy ? "Saving…" : "Save"}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setEditing(null);
                    setError(null);
                  }}
                  className="h-9 rounded-lg bg-surface-2 px-3 text-sm hover:bg-line"
                >
                  Cancel
                </button>
              </div>
            </div>
          ) : (
            <>
              <div
                data-note-text={note.id}
                onPointerDown={() => {
                  hadSelection.current = document.getSelection()?.isCollapsed === false;
                }}
                onClick={() => {
                  // A click that ends a selection, or a tap that clears
                  // one, is about the selection, not editing.
                  if (hadSelection.current || document.getSelection()?.isCollapsed === false) return;
                  setEditing({ draft: note.text, base: note.updated_at });
                }}
                className={`cursor-text text-[15px] leading-relaxed break-words whitespace-pre-wrap ${note.done ? "text-muted line-through" : ""}`}
              >
                {note.text}
              </div>
              <Sessions ids={note.sessions} openSession={openSession} />
              {deleting ? (
                <div className="mt-2 flex items-center gap-2 text-sm">
                  <span className="flex-1">Delete this note?</span>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={async () => (await act(() => state.remove(note.id))) || setDeleting(false)}
                    className="h-8 rounded-lg bg-red px-3 font-medium text-white disabled:opacity-50 dark:text-bg"
                  >
                    Delete
                  </button>
                  <button type="button" onClick={() => setDeleting(false)} className="h-8 rounded-lg bg-surface-2 px-3 hover:bg-line">
                    Keep
                  </button>
                </div>
              ) : (
                <div className="mt-2 flex items-center gap-1 text-xs text-muted">
                  <span className="mr-auto" title={new Date(note.updated_at).toLocaleString()}>
                    {ago(note.updated_at, now)}
                    {note.updated_at !== note.created_at && " · edited"}
                  </span>
                  {!note.done && (
                    <PressButton
                      onPress={() => onStart(selected ?? undefined)}
                      title={selected ? "Start a session on the selected text" : "Start a session on this note"}
                      className="flex h-8 items-center gap-1.5 rounded-lg px-2 font-medium text-accent hover:bg-surface-2"
                    >
                      <PlayIcon />
                      {selected ? "Start on selection" : "Start session"}
                    </PressButton>
                  )}
                  <button
                    type="button"
                    onClick={() => setEditing({ draft: note.text, base: note.updated_at })}
                    className="h-8 rounded-lg px-2 hover:bg-surface-2 hover:text-text"
                  >
                    Edit
                  </button>
                  <button type="button" onClick={() => setDeleting(true)} className="h-8 rounded-lg px-2 hover:bg-surface-2 hover:text-red">
                    Delete
                  </button>
                </div>
              )}
              {error && <p className="mt-1 text-sm text-red">{error}</p>}
            </>
          )}
        </div>
      </div>
    </li>
  );
}

/** The sessions a note led to, to open. */
function Sessions({ ids, openSession }: { ids: string[]; openSession: (agentId: string) => void }) {
  const { tree } = useLive();
  if (!tree || ids.length === 0) return null;
  const shown = ids
    .map((id) => sessionOf(tree, id))
    .filter((s) => s !== null)
    .reverse();
  if (shown.length === 0) return null;
  return (
    <div className="mt-2 flex flex-wrap gap-1.5">
      {shown.map((s) =>
        s.live ? (
          <button
            key={s.id}
            type="button"
            onClick={() => openSession(s.id)}
            className="flex max-w-full items-center gap-1.5 rounded-full bg-surface-2 py-1 pr-2.5 pl-2 text-xs hover:bg-line"
          >
            <StatusDot agent={s.live} />
            <span className="truncate">{s.name}</span>
          </button>
        ) : (
          <span
            key={s.id}
            className="flex max-w-full items-center gap-1.5 rounded-full border border-line py-1 pr-2.5 pl-2 text-xs text-muted"
            title="Archived"
          >
            <span className="truncate">{s.name}</span>
            <span>· archived</span>
          </span>
        ),
      )}
    </div>
  );
}

function sessionOf(tree: Tree, id: string) {
  const live = tree.agents.find((a) => a.id === id);
  if (live) return { id, name: live.name, live };
  const archived = tree.archived.find((a) => a.id === id);
  if (archived) return { id, name: archived.name, live: null };
  return null;
}

/** A project's notes, on a page of their own: for the phone. */
export function NotesPage() {
  const { id = "" } = useParams();
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const { tree } = useLive();
  const state = useNotes(id);
  const from = params.get("from");
  const project = tree?.projects.find((p) => p.id === id);

  useEffect(() => {
    try {
      localStorage.setItem(LAST_PROJECT, id);
    } catch {
      // Private mode: the notes button opens the busiest project instead.
    }
  }, [id]);

  const projects = tree ? projectsByActivity(tree) : [];
  const title = (
    <div className="min-w-0">
      <div className="text-xs text-muted">Notes</div>
      {projects.length > 1 ? (
        <select
          value={id}
          onChange={(e) => navigate(`/p/${e.target.value}/notes${from ? `?from=${from}` : ""}`, { replace: true })}
          className="-ml-1 max-w-full truncate rounded bg-transparent px-1 font-semibold outline-none focus:bg-surface-2"
          aria-label="Project"
        >
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      ) : (
        <div className="truncate font-semibold">{project?.name ?? ""}</div>
      )}
    </div>
  );

  if (tree && !project)
    return (
      <>
        <Header back="/" title="Notes" />
        <p className="p-8 text-center text-sm text-muted">This project was removed.</p>
      </>
    );

  return (
    <>
      <Header back={from === "inbox" ? "/" : `/p/${id}`} title={title} />
      <main className="mx-auto max-w-2xl px-4 py-4 pb-10">
        <NoteList
          projectId={id}
          state={state}
          onStart={(start) => navigate(`/new?project=${start.project}`, { state: { fromNote: start } })}
          openSession={(agent) => navigate(`/s/${agent}`)}
        />
      </main>
    </>
  );
}

/** The notes button: the project last written in, else the busiest. */
export function NotesHome() {
  const { tree } = useLive();
  if (!tree) return <Header back title="Notes" />;
  let last: string | null = null;
  try {
    last = localStorage.getItem(LAST_PROJECT);
  } catch {
    // Unavailable: fall through to the busiest project.
  }
  const id = tree.projects.some((p) => p.id === last) ? last : projectsByActivity(tree)[0]?.id;
  if (!id)
    return (
      <>
        <Header back title="Notes" />
        <p className="p-8 text-center text-sm text-muted">Add a project first: notes are kept per project.</p>
      </>
    );
  return <Navigate to={`/p/${id}/notes?from=inbox`} replace />;
}
