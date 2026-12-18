import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import Markdown from "react-markdown";
import { Link, useParams, useSearchParams } from "react-router";
import remarkGfm from "remark-gfm";
import { api, apiPath, ApiError, errorText, onMachine, type Agent, type Changes, type FileDiff, type LaunchOptions } from "../api";
import { ResizeHandle, useStoredWidth, useViewportWidth } from "../components/resize";
import { ChatPane } from "../map/Inspector";
import type { Scope } from "../pages/Changes";
import { useLive } from "../tree";
import { CodeEditor, type Composing, type EditorHandlers, type Jump, type Mark, type ThreadMark } from "./Editor";
import { place, useDiscussion, waiting, type PlacedThread, type Thread, type ThreadActions } from "./discussion";
import { ThreadCard, ThreadsPanel } from "./threads";
import { fileUrl, isImage, isMarkdown, listFiles, loadFile, openInEditor, saveFile, type Listing, type Loaded } from "./files";
import { filesIn, folderTree } from "./changetree";
import { ChangedList, FileTree, Icon, ICONS, PathLabel, QuickOpen, ReviewedBox, ReviewPanel, STATUS_LOOK } from "./parts";
import { formatReview, isReviewed, markReviewed, newId, reanchor, useReview, type ReviewComment } from "./review";

type Pane = "files" | "code" | "review" | "threads" | "chat";
/** The comment being written, on `file`. */
type Composer = Composing & { quote: string; file: string };

const FILES_W = 288;
const FILES_MIN = 200;
const SIDE_W = 400;
const SIDE_MIN = 300;
/** The code in the middle keeps at least this much, whatever the panels do. */
const CODE_MIN = 420;

function useWide() {
  const query = "(min-width: 1024px)";
  const [wide, setWide] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const m = window.matchMedia(query);
    const on = () => setWide(m.matches);
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, []);
  return wide;
}
const LAYOUT = "code.diffLayout";
type Layout = "unified" | "split";

/** One column or two for a diff, kept per browser. */
function useLayout(): [Layout, (l: Layout) => void] {
  const [layout, setLayout] = useState<Layout>(() => (localStorage.getItem(LAYOUT) === "split" ? "split" : "unified"));
  const set = useCallback((l: Layout) => {
    setLayout(l);
    try {
      localStorage.setItem(LAYOUT, l);
    } catch {
      // Private mode: one column again next time.
    }
  }, []);
  return [layout, set];
}

interface Toast {
  id: number;
  text: string;
  error?: boolean;
}

/** The code view: a worktree's files and changes, read (and edited) in
 * the browser, with comments collected into a review for its agent. */
export default function CodePage() {
  const { worktreeId = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const { tree } = useLive();
  const worktree = tree?.worktrees.find((w) => w.id === worktreeId);
  const project = tree?.projects.find((p) => p.id === worktree?.project_id);
  const agents = useMemo(
    () => (tree?.agents ?? []).filter((a) => a.worktree_id === worktreeId).sort((a, b) => b.status_changed_at - a.status_changed_at),
    [tree, worktreeId],
  );
  const path = params.get("file");
  const lineParam = Number(params.get("line")) || 0;

  const wide = useWide();

  // The side panels' widths, as last dragged in this browser. When the
  // window is too narrow for them, they give way so the code keeps room:
  // the file list first.
  const [filesSaved, setFilesWidth] = useStoredWidth("code:files-width", FILES_W);
  const [sideSaved, setSideWidth] = useStoredWidth("code:side-width", SIDE_W);
  const vw = useViewportWidth();
  const sideWidth = Math.max(SIDE_MIN, Math.min(sideSaved, vw - CODE_MIN - FILES_MIN));
  const filesWidth = Math.max(FILES_MIN, Math.min(filesSaved, vw - CODE_MIN - sideWidth));
  const clampFiles = (w: number) => Math.max(FILES_MIN, Math.min(w, vw - CODE_MIN - sideWidth));
  const clampSide = (w: number) => Math.max(SIDE_MIN, Math.min(w, vw - CODE_MIN - filesWidth));
  const [pane, setPane] = useState<Pane>(path ? "code" : "files");
  const [left, setLeft] = useState<"changes" | "files">("changes");
  const [right, setRight] = useState<"review" | "threads" | "chat">("review");
  const [quickOpen, setQuickOpen] = useState(false);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const toast = useCallback((text: string, error = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, text, error }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), error ? 6000 : 2800);
  }, []);

  const setParam = useCallback(
    (changes: Record<string, string | null>) =>
      setParams(
        (prev) => {
          const next = new URLSearchParams(prev);
          for (const [k, v] of Object.entries(changes)) {
            if (v === null) next.delete(k);
            else next.set(k, v);
          }
          return next;
        },
        { replace: true },
      ),
    [setParams],
  );

  // -- what changed --

  const [scope, setScope] = useState<Scope | null>(null);
  useEffect(() => {
    if (worktree && scope === null) setScope(worktree.is_main ? "uncommitted" : "branch");
  }, [worktree, scope]);
  const [changes, setChanges] = useState<Changes | null>(null);
  const [changesError, setChangesError] = useState<string | null>(null);
  const [loadingChanges, setLoadingChanges] = useState(false);
  const loadChanges = useCallback(async () => {
    if (!scope) return;
    setLoadingChanges(true);
    try {
      setChanges(await api<Changes>(`${apiPath`/api/worktrees/${worktreeId}/changes`}?scope=${scope}`));
      setChangesError(null);
    } catch (e) {
      setChangesError(errorText(e));
    } finally {
      setLoadingChanges(false);
    }
  }, [worktreeId, scope]);
  const activity = agents.map((a) => `${a.status}${a.status_changed_at}`).join();
  useEffect(() => {
    loadChanges();
  }, [loadChanges, activity]);
  useEffect(() => {
    const t = setInterval(() => document.visibilityState === "visible" && loadChanges(), 15_000);
    return () => clearInterval(t);
  }, [loadChanges]);
  const changed = useMemo(() => new Map((changes?.files ?? []).map((f) => [f.path, f])), [changes]);
  // In the order the folders show them, to step through.
  const changedPaths = useMemo(() => filesIn(folderTree(changes?.files ?? [])).map((f) => f.path), [changes]);
  const diff = path ? changed.get(path) : undefined;

  const [listing, setListing] = useState<Listing | null>(null);
  const [listingError, setListingError] = useState<string | null>(null);
  useEffect(() => {
    listFiles(worktreeId).then(
      (l) => {
        setListing((prev) => (prev && prev.files.length === l.files.length && prev.files.join("\n") === l.files.join("\n") ? prev : l));
        setListingError(null);
      },
      (e) => setListingError(errorText(e)),
    );
  }, [worktreeId, changedPaths.length]);

  // -- the open file --

  const image = path ? isImage(path) : false;
  const svg = path?.toLowerCase().endsWith(".svg") ?? false;
  const markdown = path ? isMarkdown(path) : false;
  const [mode, setMode] = useState<"diff" | "file">("diff");
  const [preview, setPreview] = useState(true);
  useEffect(() => {
    setMode("diff");
    setPreview(true);
  }, [path]);
  const showDiff = mode === "diff" && Boolean(diff) && diff?.status !== "deleted";
  // Two columns only where there's room for them.
  const [layout, setLayout] = useLayout();
  const split = layout === "split" && wide;

  const [current, setCurrent] = useState<Loaded | null>(null);
  const [base, setBase] = useState<Loaded | null>(null);
  const [imageVersion, setImageVersion] = useState(0);
  useEffect(() => setImageVersion((v) => v + 1), [changes]);

  // Edits in progress, by path: what the editor holds, and the file's tag
  // when editing began.
  const [edits, setEdits] = useState<Record<string, { etag: string; dirty: boolean }>>({});
  const editTexts = useRef(new Map<string, string>());
  const editing = path ? edits[path] : undefined;
  const [revision, setRevision] = useState(0);
  const [conflict, setConflict] = useState<string | null>(null);

  const needsText = Boolean(path) && (!image || svg);
  useEffect(() => {
    setCurrent(null);
    setConflict(null);
    if (!path || !needsText) return;
    let live = true;
    loadFile(worktreeId, path).then((l) => live && l && setCurrent(l));
    return () => {
      live = false;
    };
  }, [worktreeId, path, needsText]);

  // Follow the file as the agent changes it, unless it's being edited here.
  const currentRef = useRef(current);
  currentRef.current = current;
  useEffect(() => {
    if (!path || !needsText || editing) return;
    const t = setInterval(async () => {
      const now = currentRef.current;
      if (document.visibilityState !== "visible" || !now || now.kind === "error") return;
      const etag = now.kind === "text" || now.kind === "binary" ? now.etag : undefined;
      const next = await loadFile(worktreeId, path, null, etag);
      if (next && currentRef.current === now) setCurrent(next);
    }, 3000);
    return () => clearInterval(t);
  }, [worktreeId, path, needsText, editing]);

  const from = changes?.from;
  const baseStatus = diff?.status;
  const basePath = diff?.old_path ?? path;
  useEffect(() => {
    setBase(null);
    if (!path || !baseStatus || !needsText) return;
    if (baseStatus === "added" || baseStatus === "untracked" || !from) {
      setBase({ kind: "text", text: "", etag: "" });
      return;
    }
    let live = true;
    loadFile(worktreeId, basePath!, from).then((l) => live && setBase(l ?? { kind: "missing" }));
    return () => {
      live = false;
    };
  }, [worktreeId, path, basePath, baseStatus, from, needsText]);

  // -- the review --

  const { review, loaded: reviewLoaded, error: reviewError, update } = useReview(worktreeId);
  const [composer, setComposer] = useState<Composer | null>(null);
  const draftBody = useRef("");
  useEffect(() => setComposer((c) => (c && c.file !== path ? null : c)), [path]);
  const counts = useMemo(() => {
    const m = new Map<string, number>();
    for (const c of review.comments) m.set(c.path, (m.get(c.path) ?? 0) + 1);
    return m;
  }, [review.comments]);
  const reviewed = useCallback((f: FileDiff) => isReviewed(review, f), [review]);
  const setReviewed = useCallback((files: FileDiff[], on: boolean) => update((r) => markReviewed(r, files, on)), [update]);
  const fileComments = useMemo(() => review.comments.filter((c) => c.path === path), [review.comments, path]);
  const marks: Mark[] = useMemo(
    () =>
      fileComments
        .filter((c) => c.start > 0 && c.id !== composer?.id)
        .map((c) => ({ id: c.id, start: c.start, end: c.end, body: c.body, outdated: c.outdated })),
    [fileComments, composer?.id],
  );
  const lineComposer = useMemo(() => (composer && composer.file === path && composer.start > 0 ? composer : null), [composer, path]);

  // Comments follow their code as the file changes on disk.
  const shownText = current?.kind === "text" ? current.text : null;
  useEffect(() => {
    if (!path || shownText === null || !reviewLoaded || editing) return;
    const lines = shownText.split("\n");
    update((r) => {
      let moved = false;
      const comments = r.comments.map((c) => {
        if (c.path !== path) return c;
        const n = reanchor(c, lines);
        if (n !== c) moved = true;
        return n;
      });
      return moved ? { ...r, comments } : r;
    });
  }, [path, shownText, reviewLoaded, editing, update]);

  const target: Agent | undefined =
    agents.find((a) => a.id === params.get("agent")) ?? agents.find((a) => a.id === review.target) ?? agents[0];
  const chooseTarget = (id: string) => {
    setParam({ agent: id });
    update((r) => ({ ...r, target: id }));
  };

  // -- threads with the agent --

  const targetId = useRef<string | undefined>(undefined);
  targetId.current = target?.id;
  const getTarget = useCallback(() => targetId.current, []);
  const talk = useDiscussion(worktreeId, getTarget);
  // Who answers a thread: its own session while it's around, else the one
  // reviews go to (as the PC picks it too).
  const answerer = useCallback(
    (t: Thread) => agents.find((a) => a.id === t.agent) ?? target,
    [agents, target],
  );
  const threadActions: ThreadActions = useMemo(
    () => ({
      reply: talk.reply,
      resolve: talk.resolve,
      remove: talk.remove,
      fix: talk.fix,
      agentName: (t) => answerer(t)?.name,
      agentBusy: (t) => answerer(t)?.status === "running",
    }),
    [talk.reply, talk.resolve, talk.remove, talk.fix, answerer],
  );
  const openThreads = useMemo(() => {
    const m = new Map<string, number>();
    for (const t of talk.threads) if (!t.resolved) m.set(t.path, (m.get(t.path) ?? 0) + 1);
    return m;
  }, [talk.threads]);
  const openThreadCount = talk.threads.filter((t) => !t.resolved).length;
  // Placed in the open file as it reads now; elsewhere, where they were.
  const placedThreads: PlacedThread[] = useMemo(() => {
    const lines = shownText?.split("\n") ?? null;
    return talk.threads.map((t) => place(t, t.path === path ? lines : null));
  }, [talk.threads, shownText, path]);
  const fileThreads = useMemo(() => placedThreads.filter((p) => p.thread.path === path), [placedThreads, path]);
  const threadMarks: ThreadMark[] = useMemo(
    () =>
      fileThreads
        .filter((p) => p.start > 0)
        .map((p) => {
          const t = p.thread;
          const who = answerer(t);
          const last = t.messages[t.messages.length - 1];
          return {
            id: t.id,
            start: p.start,
            end: p.end,
            key: [t.messages.length, last?.id, t.resolved, t.title, t.severity, p.outdated, p.start, p.end, who?.name, who?.status].join("|"),
          };
        }),
    [fileThreads, answerer],
  );
  const placedById = useMemo(() => new Map(fileThreads.map((p) => [p.thread.id, p])), [fileThreads]);

  const [jump, setJump] = useState<Jump | null>(null);
  const jumpedFor = useRef<string | null>(null);
  useEffect(() => {
    if (!path || !lineParam || shownText === null) return;
    const key = `${path}:${lineParam}`;
    if (jumpedFor.current === key) return;
    jumpedFor.current = key;
    setJump({ line: lineParam, n: Date.now() });
  }, [path, lineParam, shownText]);

  const open = useCallback(
    (p: string, line?: number) => {
      jumpedFor.current = null;
      setParam({ file: p, line: line ? String(line) : null });
      setPane("code");
      setQuickOpen(false);
      if (line && p === path) setJump({ line, n: Date.now() });
    },
    [setParam, path],
  );

  const step = useCallback(
    (by: number) => {
      if (changedPaths.length === 0) return;
      const i = path ? changedPaths.indexOf(path) : -1;
      const next = changedPaths[(i + by + changedPaths.length) % changedPaths.length];
      open(next);
    },
    [changedPaths, path, open],
  );

  // -- editing --

  const startEdit = () => {
    if (!path || current?.kind !== "text") return;
    editTexts.current.set(path, current.text);
    setEdits((e) => ({ ...e, [path]: { etag: current.etag, dirty: false } }));
  };
  const stopEdit = (p: string) => {
    editTexts.current.delete(p);
    setEdits((e) => {
      const next = { ...e };
      delete next[p];
      return next;
    });
  };
  const discard = () => {
    if (!path) return;
    stopEdit(path);
    setConflict(null);
    setRevision((r) => r + 1);
  };
  const save = async (overwrite = false) => {
    if (!path || !edits[path]) return;
    const text = editTexts.current.get(path) ?? "";
    let etag = edits[path].etag;
    if (overwrite) {
      const now = await loadFile(worktreeId, path);
      if (now?.kind === "text" || now?.kind === "binary") etag = now.etag;
    }
    try {
      const tag = await saveFile(worktreeId, path, text, etag);
      setCurrent({ kind: "text", text, etag: tag });
      stopEdit(path);
      setConflict(null);
      // The comments quote the code as it now reads.
      const lines = text.split("\n");
      update((r) => ({
        ...r,
        comments: r.comments.map((c) =>
          c.path === path && c.start > 0 ? { ...c, quote: lines.slice(c.start - 1, c.end).join("\n"), outdated: false } : c,
        ),
      }));
      toast(`Saved ${path}`);
      loadChanges();
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) setConflict(e.message);
      else toast(`Couldn't save: ${errorText(e)}`, true);
    }
  };

  // -- comments --

  const askAgent = async (body: string) => {
    const c = composer;
    if (!c || !body.trim()) return;
    try {
      await talk.ask({ path: c.file, start: c.start, end: c.end, quote: c.quote }, body.trim());
      setComposer(null);
      toast(`Asked ${target?.name ?? "the agent"}: its answer lands in the thread`);
    } catch (e) {
      const err = e as { message: string; question: boolean };
      toast(err.question ? `${err.message}. Answer it in Chat first.` : `Couldn't ask: ${err.message}`, true);
    }
  };

  const handlers: EditorHandlers = {
    renderThread: (id) => {
      const p = placedById.get(id);
      return p ? <ThreadCard placed={p} actions={threadActions} /> : null;
    },
    ask: agents.length > 0 ? (body) => askAgent(body) : undefined,
    startComment: (start, end, quote) => {
      if (!path) return;
      draftBody.current = "";
      setComposer({ id: null, start, end, body: "", quote, file: path });
    },
    editComment: (id) => {
      const c = review.comments.find((x) => x.id === id);
      if (!c) return;
      draftBody.current = c.body;
      setComposer({ id, start: c.start, end: c.end, body: c.body, quote: c.quote, file: c.path });
    },
    removeComment: (id) => update((r) => ({ ...r, comments: r.comments.filter((c) => c.id !== id) })),
    draft: (body) => {
      draftBody.current = body;
    },
    submit: (body) => submitComment(body),
    cancel: () => setComposer(null),
    moved: (moved, comp) => {
      update((r) => {
        let any = false;
        const comments = r.comments.map((c) => {
          const m = c.path === path ? moved.find((x) => x.id === c.id) : undefined;
          if (!m || (m.start === c.start && m.end === c.end)) return c;
          any = true;
          return { ...c, start: m.start, end: m.end };
        });
        return any ? { ...r, comments } : r;
      });
      if (comp) setComposer((c) => (c && (c.start !== comp.start || c.end !== comp.end) ? { ...c, ...comp } : c));
    },
    changed: (text) => {
      if (!path || !edits[path] || current?.kind !== "text") return;
      editTexts.current.set(path, text);
      const dirty = text !== current.text;
      if (dirty !== edits[path].dirty) setEdits((e) => ({ ...e, [path]: { ...e[path], dirty } }));
    },
    save: () => {
      if (path && edits[path]) save();
    },
  };

  const submitComment = (body: string) => {
    const c = composer;
    if (!c || !body.trim()) return;
    if (c.id) {
      update((r) => ({ ...r, comments: r.comments.map((x) => (x.id === c.id ? { ...x, body: body.trim() } : x)) }));
    } else {
      const comment: ReviewComment = { id: newId(), path: c.file, start: c.start, end: c.end, quote: c.quote, body: body.trim(), at: Date.now() };
      update((r) => ({ ...r, comments: [...r.comments, comment] }));
    }
    setComposer(null);
  };

  const jumpToThread = (p: PlacedThread) => {
    if (p.thread.path !== path) open(p.thread.path, p.start || undefined);
    else if (p.start) setJump({ line: p.start, n: Date.now() });
    setPane("code");
  };

  const jumpTo = (c: ReviewComment) => {
    if (c.path !== path) open(c.path, c.start || undefined);
    else if (c.start) setJump({ line: c.start, n: Date.now() });
    setPane("code");
  };

  // -- sending --

  const [sending, setSending] = useState(false);
  const [sendError, setSendError] = useState<{ message: string; question: boolean } | null>(null);
  const where = worktree ? (worktree.is_main ? `${project?.name ?? "the project"} (main checkout)` : `branch ${worktree.branch}`) : "this worktree";
  const send = async (dismiss: boolean) => {
    if (!worktree) return;
    setSending(true);
    setSendError(null);
    const text = formatReview(review, where);
    try {
      let to = target;
      if (to) {
        await api(apiPath`/api/agents/${to.id}/send`, { body: { text, dismiss } });
      } else {
        const o = await api<LaunchOptions>(`/api/launch${onMachine(worktree.machine)}`);
        const harness = o.harnesses.find((h) => h.id === o.default_harness) ?? o.harnesses[0];
        const started = await api<{ agent_id: string }>("/api/sessions", {
          body: {
            project_id: worktree.project_id,
            place: { kind: "worktree", id: worktree.id },
            harness: harness.id,
            model: harness.default_model,
            effort: harness.default_effort,
            prompt: text,
            name: "",
            preset: null,
          },
        });
        setParam({ agent: started.agent_id });
      }
      update((r) => ({ ...r, comments: [], summary: "" }));
      toast(to ? `Review sent to ${to.name}` : "Started a session with your review");
      setRight("chat");
      if (!wide) setPane("chat");
    } catch (e) {
      setSendError({ message: errorText(e), question: e instanceof ApiError && e.status === 409 && !dismiss });
    } finally {
      setSending(false);
    }
  };

  // -- keys --

  const keyState = useRef({ step, editing: Boolean(editing), composer });
  keyState.current = { step, editing: Boolean(editing), composer };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === "p") {
        e.preventDefault();
        setQuickOpen(true);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        return;
      }
      if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return;
      const typing = el.closest("input, textarea, select") || (el.closest(".cm-editor") && keyState.current.editing);
      if (typing) return;
      if (e.key === "]") keyState.current.step(1);
      else if (e.key === "[") keyState.current.step(-1);
      else if (e.key === "Escape" && keyState.current.composer) setComposer(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const anyDirty = Object.values(edits).some((e) => e.dirty);
  useEffect(() => {
    if (!anyDirty) return;
    const warn = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [anyDirty]);

  const dirtyPaths = useMemo(() => new Set(Object.entries(edits).filter(([, e]) => e.dirty).map(([p]) => p)), [edits]);

  // -- layout --

  if (tree && !worktree) {
    return (
      <main className="mx-auto max-w-md px-4 py-16 text-center text-sm text-muted">
        This worktree is gone.{" "}
        <Link to="/map" className="text-accent">
          Back to the map
        </Link>
      </main>
    );
  }

  const fileNotes = fileComments.filter((c) => c.start === 0);
  const wholeFileThreads = fileThreads.filter((p) => p.start === 0);
  const fileComposer = composer && composer.file === path && composer.start === 0 ? composer : null;
  const canComment = Boolean(path) && diff?.status !== "deleted";
  const text = path && editing ? (editTexts.current.get(path) ?? "") : shownText;
  const deletedText = diff?.status === "deleted" && base?.kind === "text" ? base.text : null;

  return (
    <div className="fixed inset-0 flex flex-col bg-bg">
      {/* Top bar */}
      <header className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-2 md:px-3">
        <Link to="/map" className="flex items-center gap-1 rounded-lg px-2 py-1.5 text-sm text-muted hover:bg-surface-2 hover:text-text" title="Back to the map">
          <Icon d={ICONS.back} />
          <span className="hidden sm:inline">Map</span>
        </Link>
        <div className="flex min-w-0 items-baseline gap-2">
          <span className="truncate font-semibold">{project?.name ?? "…"}</span>
          {worktree && !worktree.is_main && <span className="truncate font-mono text-xs text-muted">{worktree.branch}</span>}
        </div>
        <div className="flex-1" />
        <button
          onClick={() => setQuickOpen(true)}
          className="flex items-center gap-2 rounded-lg border border-line px-2.5 py-1.5 text-sm text-muted hover:border-accent/60 hover:text-text"
        >
          <Icon d={ICONS.search} className="size-3.5" />
          <span className="hidden sm:inline">Go to file</span>
          <kbd className="hidden rounded bg-surface-2 px-1.5 text-[11px] md:inline">Ctrl P</kbd>
        </button>
        <button
          onClick={() =>
            openInEditor(worktreeId, path ?? undefined).then(
              () => toast("Opened in Zed on the PC"),
              (e) => toast(errorText(e), true),
            )
          }
          className="hidden rounded-lg px-2 py-1.5 text-xs text-muted hover:bg-surface-2 hover:text-text lg:block"
          title="Open in Zed on the PC"
        >
          <Icon d={ICONS.external} className="size-3.5" />
        </button>
      </header>

      <div className="flex min-h-0 flex-1">
        {/* Files */}
        <aside
          className={`relative min-h-0 w-full flex-col border-line lg:flex lg:w-(--files-w) lg:shrink-0 lg:border-r ${pane === "files" ? "flex" : "hidden"}`}
          style={{ "--files-w": `${filesWidth}px` } as CSSProperties}
        >
          <ResizeHandle
            edge="right"
            label="Resize the file list"
            width={filesWidth}
            clamp={clampFiles}
            initial={FILES_W}
            onResize={setFilesWidth}
            className="hidden lg:block"
          />
          <nav className="flex shrink-0 items-center border-b border-line px-1">
            {(
              [
                ["changes", `Changed${changes ? ` ${changes.files.length}` : ""}`],
                ["files", "All files"],
              ] as const
            ).map(([v, label]) => (
              <button
                key={v}
                onClick={() => setLeft(v)}
                className={`border-b-2 px-3 py-2 text-sm font-medium ${left === v ? "border-accent text-text" : "border-transparent text-muted hover:text-text"}`}
              >
                {label}
              </button>
            ))}
            <div className="flex-1" />
            <button onClick={loadChanges} className="grid size-8 place-items-center rounded-lg text-muted hover:bg-surface-2" title="Refresh" aria-label="Refresh">
              <Icon d={ICONS.refresh} className={`size-3.5 ${loadingChanges ? "animate-spin" : ""}`} />
            </button>
          </nav>
          {left === "changes" ? (
            <div className="flex min-h-0 flex-1 flex-col">
              {scope && worktree && (
                <div className="shrink-0 space-y-1 border-b border-line px-2 py-1.5 text-xs">
                  <div className="flex gap-1">
                    {(
                      [
                        ["branch", "Whole branch"],
                        ["uncommitted", "Uncommitted"],
                      ] as const
                    ).map(([v, label]) => (
                      <button
                        key={v}
                        onClick={() => setScope(v)}
                        className={`flex-1 rounded-md px-2 py-1 whitespace-nowrap ${scope === v ? "bg-surface-2 font-medium text-text" : "text-muted hover:text-text"}`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                  {changes && (
                    <p className="truncate px-1 text-[11px] text-muted">
                      {scope === "branch"
                        ? `Since it left ${changes.base} · ${changes.commits.length} commit${changes.commits.length === 1 ? "" : "s"}`
                        : "Since the last commit"}
                    </p>
                  )}
                </div>
              )}
              <div className="min-h-0 flex-1 overflow-y-auto">
                {changesError && <p className="m-3 rounded-lg bg-red/10 p-3 text-xs text-red">{changesError}</p>}
                {changes ? (
                  <ChangedList
                    files={changes.files}
                    current={path}
                    counts={counts}
                    threads={openThreads}
                    dirty={dirtyPaths}
                    reviewed={reviewed}
                    onReviewed={setReviewed}
                    onOpen={open}
                  />
                ) : (
                  !changesError && <p className="px-4 py-6 text-center text-sm text-muted">Loading…</p>
                )}
              </div>
            </div>
          ) : listing ? (
            <FileTree files={listing.files} current={path} changed={changed} counts={counts} threads={openThreads} onOpen={open} />
          ) : (
            <p className="px-4 py-6 text-center text-sm text-muted">{listingError ?? "Loading…"}</p>
          )}
        </aside>

        {/* Code */}
        <main className={`min-h-0 min-w-0 flex-1 flex-col lg:flex ${pane === "code" ? "flex" : "hidden"}`}>
          {path ? (
            <>
              <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-line px-3 py-2">
                {diff && (
                  <span className={`font-mono text-[11px] font-bold ${STATUS_LOOK[diff.status].className}`} title={STATUS_LOOK[diff.status].label}>
                    {STATUS_LOOK[diff.status].letter}
                  </span>
                )}
                <PathLabel path={path} className="min-w-0 flex-1 font-mono text-[13px]" />
                {diff && (
                  <span className="font-mono text-[11px] tabular-nums">
                    {diff.added > 0 && <span className="text-green">+{diff.added}</span>}
                    {diff.removed > 0 && <span className="ml-1 text-red">−{diff.removed}</span>}
                  </span>
                )}
                <div className="flex items-center gap-1">
                  {diff && diff.status !== "deleted" && (!image || (svg && !preview)) && (
                    <Toggle
                      value={mode}
                      options={[
                        ["diff", "Changes"],
                        ["file", "Whole file"],
                      ]}
                      onChange={setMode}
                    />
                  )}
                  {wide && showDiff && current?.kind === "text" && base?.kind === "text" && !(markdown && preview) && !(svg && preview) && (
                    <Toggle
                      value={layout}
                      options={[
                        ["unified", "Unified"],
                        ["split", "Split"],
                      ]}
                      onChange={setLayout}
                    />
                  )}
                  {(markdown || svg) && (
                    <Toggle
                      value={preview ? "preview" : "source"}
                      options={[
                        ["preview", "Preview"],
                        ["source", "Source"],
                      ]}
                      onChange={(v) => setPreview(v === "preview")}
                    />
                  )}
                </div>
                <div className="flex items-center gap-1">
                  {diff && (
                    <label
                      className={`flex cursor-pointer items-center rounded-lg pr-2.5 text-xs font-medium hover:bg-surface-2 ${reviewed(diff) ? "text-green" : "text-muted hover:text-text"}`}
                    >
                      <ReviewedBox
                        on={reviewed(diff)}
                        onChange={(on) => setReviewed([diff], on)}
                        label={reviewed(diff) ? "Reviewed: click to undo" : "Mark this file reviewed"}
                        className="hover:bg-transparent"
                      />
                      Reviewed
                    </label>
                  )}
                  {canComment && (
                    <HeaderButton
                      onClick={() => {
                        draftBody.current = "";
                        setComposer({ id: null, start: 0, end: 0, body: "", quote: "", file: path });
                      }}
                      title="A comment on the file as a whole"
                    >
                      <Icon d={ICONS.comment} className="size-3.5" /> File comment
                    </HeaderButton>
                  )}
                  {current?.kind === "text" &&
                    !(markdown && preview) &&
                    !(svg && preview) &&
                    (editing ? (
                      <>
                        <HeaderButton onClick={discard}>Discard</HeaderButton>
                        <HeaderButton primary onClick={() => save()} disabled={!editing.dirty}>
                          Save <kbd className="text-[10px] opacity-70">Ctrl S</kbd>
                        </HeaderButton>
                      </>
                    ) : (
                      <HeaderButton onClick={startEdit} title="Edit this file here">
                        <Icon d={ICONS.edit} className="size-3.5" /> Edit
                      </HeaderButton>
                    ))}
                  {changedPaths.length > 0 && (
                    <>
                      <HeaderButton onClick={() => step(-1)} title="Previous changed file  [">
                        <Icon d={ICONS.up} className="size-3.5" />
                      </HeaderButton>
                      <HeaderButton onClick={() => step(1)} title="Next changed file  ]">
                        <Icon d={ICONS.down} className="size-3.5" />
                      </HeaderButton>
                    </>
                  )}
                </div>
              </div>
              {conflict && (
                <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line bg-red/10 px-3 py-2 text-sm text-red">
                  <span className="flex-1">{conflict}. The agent may have edited it too.</span>
                  <HeaderButton onClick={discard}>Take theirs</HeaderButton>
                  <HeaderButton onClick={() => save(true)}>Overwrite with mine</HeaderButton>
                </div>
              )}
              {(fileNotes.length > 0 || fileComposer) && (
                <div className="shrink-0 space-y-2 border-b border-line px-3 py-2">
                  {fileNotes
                    .filter((c) => c.id !== fileComposer?.id)
                    .map((c) => (
                      <div key={c.id} className="flex items-start gap-2 rounded-lg border border-line border-l-[3px] border-l-amber bg-surface px-3 py-2 text-sm">
                        <span className="text-[11px] font-semibold text-muted">File</span>
                        <p className="flex-1 whitespace-pre-wrap">{c.body}</p>
                        <button onClick={() => handlers.editComment(c.id)} className="text-xs text-muted hover:text-text">
                          Edit
                        </button>
                        <button onClick={() => handlers.removeComment(c.id)} className="text-xs text-muted hover:text-red">
                          Delete
                        </button>
                      </div>
                    ))}
                  {fileComposer && (
                    <FileComposer
                      initial={fileComposer.body}
                      editing={Boolean(fileComposer.id)}
                      onDraft={(b) => (draftBody.current = b)}
                      onSubmit={submitComment}
                      onCancel={() => setComposer(null)}
                    />
                  )}
                </div>
              )}
              {wholeFileThreads.length > 0 && (
                <div className="max-h-[45%] shrink-0 space-y-2 overflow-y-auto border-b border-line px-3 py-2">
                  {wholeFileThreads.map((p) => (
                    <ThreadCard key={p.thread.id} placed={p} actions={threadActions} />
                  ))}
                </div>
              )}
              <div className="relative min-h-0 flex-1">
                {image && !(svg && !preview) ? (
                  <ImageView worktreeId={worktreeId} path={path} diff={diff} from={from} version={imageVersion} />
                ) : markdown && preview && shownText !== null && !editing ? (
                  <div className="h-full overflow-y-auto px-6 py-6">
                    <div className="md mx-auto max-w-3xl">
                      <Markdown remarkPlugins={[remarkGfm]}>{shownText}</Markdown>
                    </div>
                  </div>
                ) : deletedText !== null ? (
                  <div className="flex h-full flex-col">
                    <p className="shrink-0 bg-red/10 px-3 py-1.5 text-xs text-red">Deleted. This is how it read before.</p>
                    <div className="min-h-0 flex-1">
                      <CodeEditor
                        key={`${path}:deleted`}
                        path={path}
                        text={deletedText}
                        revision={0}
                        original={null}
                        editable={false}
                        commentable={false}
                        marks={[]}
                        composing={null}
                        jump={null}
                        handlers={handlers}
                      />
                    </div>
                  </div>
                ) : current?.kind === "binary" ? (
                  <Empty>This is a binary file ({(current.size / 1024).toFixed(0)} KB); it can't be shown here.</Empty>
                ) : current?.kind === "missing" ? (
                  <Empty>{path} isn't on disk.</Empty>
                ) : current?.kind === "error" ? (
                  <Empty error>{current.message}</Empty>
                ) : text !== null && (!showDiff || base) ? (
                  <CodeEditor
                    key={path}
                    path={path}
                    text={text}
                    revision={revision}
                    original={showDiff && base?.kind === "text" ? base.text : null}
                    split={split}
                    editable={Boolean(editing)}
                    commentable={canComment}
                    marks={marks}
                    threads={threadMarks}
                    composing={lineComposer}
                    jump={jump}
                    handlers={handlers}
                  />
                ) : (
                  <Empty>Loading…</Empty>
                )}
              </div>
              {showDiff && base?.kind === "missing" && <p className="shrink-0 border-t border-line px-3 py-1 text-xs text-muted">The earlier version couldn't be read.</p>}
            </>
          ) : (
            <Welcome
              count={review.comments.length}
              threads={openThreadCount}
              waiting={talk.threads.filter((t) => !t.resolved && waiting(t)).length}
              changed={changedPaths.length}
              onFirst={() => changedPaths[0] && open(changedPaths[0])}
              onThreads={() => {
                setRight("threads");
                setPane("threads");
              }}
            />
          )}
        </main>

        {/* Review and chat */}
        <aside
          className={`relative min-h-0 w-full flex-col border-line lg:flex lg:w-(--side-w) lg:shrink-0 lg:border-l ${pane === "review" || pane === "threads" || pane === "chat" ? "flex" : "hidden"}`}
          style={{ "--side-w": `${sideWidth}px` } as CSSProperties}
        >
          <ResizeHandle
            edge="left"
            label="Resize the review and chat panel"
            width={sideWidth}
            clamp={clampSide}
            initial={SIDE_W}
            onResize={setSideWidth}
            className="hidden lg:block"
          />
          <nav className="flex shrink-0 border-b border-line px-1">
            {(
              [
                ["review", `Review${review.comments.length ? ` ${review.comments.length}` : ""}`],
                ["threads", `Threads${openThreadCount ? ` ${openThreadCount}` : ""}`],
                ["chat", "Chat"],
              ] as const
            ).map(([v, label]) => (
              <button
                key={v}
                onClick={() => {
                  setRight(v);
                  setPane(v);
                }}
                className={`border-b-2 px-3 py-2 text-sm font-medium ${(wide ? right : pane) === v ? "border-accent text-text" : "border-transparent text-muted hover:text-text"}`}
              >
                {label}
              </button>
            ))}
            {target && (
              <span className="ml-auto self-center truncate pr-3 text-xs text-muted" title="The session your review goes to">
                {target.name}
              </span>
            )}
          </nav>
          {(wide ? right : pane) === "threads" ? (
            <ThreadsPanel
              placed={placedThreads}
              order={changedPaths}
              actions={threadActions}
              error={talk.error}
              onJump={jumpToThread}
              onClear={(resolvedOnly) => talk.clear(resolvedOnly).catch((e) => toast(e.message, true))}
            />
          ) : (wide ? right : pane) === "chat" ? (
            target ? (
              <ChatPane key={target.id} agent={target} />
            ) : (
              <Empty>No session in this worktree yet. Sending a review starts one.</Empty>
            )
          ) : (
            <ReviewPanel
              review={review}
              agents={agents}
              target={target}
              onTarget={chooseTarget}
              onSummary={(summary) => update((r) => ({ ...r, summary }))}
              onJump={jumpTo}
              onEdit={(c) => {
                jumpTo(c);
                handlers.editComment(c.id);
              }}
              onRemove={(c) => handlers.removeComment(c.id)}
              onSend={send}
              sending={sending}
              sendError={sendError}
              error={reviewError}
            />
          )}
        </aside>
      </div>

      {/* Phone: one pane at a time */}
      <nav className="flex shrink-0 border-t border-line lg:hidden">
        {(
          [
            ["files", "Files"],
            ["code", "Code"],
            ["review", `Review${review.comments.length ? ` (${review.comments.length})` : ""}`],
            ["threads", `Threads${openThreadCount ? ` (${openThreadCount})` : ""}`],
            ["chat", "Chat"],
          ] as const
        ).map(([v, label]) => (
          <button
            key={v}
            onClick={() => {
              setPane(v);
              if (v === "review" || v === "threads" || v === "chat") setRight(v);
            }}
            className={`flex-1 py-2.5 text-sm font-medium ${pane === v ? "text-accent" : "text-muted"}`}
          >
            {label}
          </button>
        ))}
      </nav>

      {quickOpen && listing && <QuickOpen files={listing.files} changed={changed} onOpen={(p) => open(p)} onClose={() => setQuickOpen(false)} />}

      <div className="pointer-events-none fixed bottom-16 left-1/2 z-50 flex -translate-x-1/2 flex-col items-center gap-2 lg:bottom-6">
        {toasts.map((t) => (
          <div key={t.id} className={`rounded-lg px-3.5 py-2 text-sm shadow-xl ${t.error ? "bg-red text-white" : "bg-surface-2 text-text"}`}>
            {t.text}
          </div>
        ))}
      </div>
    </div>
  );
}

function Toggle<T extends string>({ value, options, onChange }: { value: T; options: [T, string][]; onChange: (v: T) => void }) {
  return (
    <div className="flex rounded-lg bg-surface-2 p-0.5 text-xs">
      {options.map(([v, label]) => (
        <button
          key={v}
          onClick={() => onChange(v)}
          className={`rounded-md px-2.5 py-1 font-medium ${v === value ? "bg-surface text-text shadow-sm" : "text-muted hover:text-text"}`}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

function HeaderButton({
  children,
  onClick,
  title,
  primary,
  disabled,
}: {
  children: ReactNode;
  onClick: () => void;
  title?: string;
  primary?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      title={title}
      disabled={disabled}
      className={`flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium disabled:opacity-40 ${
        primary ? "bg-accent text-white hover:brightness-110" : "text-muted hover:bg-surface-2 hover:text-text"
      }`}
    >
      {children}
    </button>
  );
}

function Empty({ children, error }: { children: ReactNode; error?: boolean }) {
  return <div className={`grid h-full place-items-center px-6 text-center text-sm ${error ? "text-red" : "text-muted"}`}>{children}</div>;
}

function Welcome({
  count,
  threads,
  waiting,
  changed,
  onFirst,
  onThreads,
}: {
  count: number;
  threads: number;
  waiting: number;
  changed: number;
  onFirst: () => void;
  onThreads: () => void;
}) {
  return (
    <div className="grid h-full place-items-center px-6">
      <div className="max-w-md space-y-4 text-sm text-muted">
        <p className="text-base font-semibold text-text">Pick a file</p>
        <p>
          Choose one on the left, or press <kbd className="rounded bg-surface-2 px-1.5 text-xs">Ctrl P</kbd> to find any file by name.
          {changed > 0 && (
            <>
              {" "}
              <button onClick={onFirst} className="text-accent hover:underline">
                Start with the first change
              </button>
              , then step through them with <kbd className="rounded bg-surface-2 px-1.5 text-xs">]</kbd> and{" "}
              <kbd className="rounded bg-surface-2 px-1.5 text-xs">[</kbd>.
            </>
          )}
        </p>
        <ul className="list-disc space-y-1 pl-5">
          <li>Select code and press C, or click a line number, to comment on it.</li>
          <li>Comments collect in the review on the right; send them to the agent as one message. Or choose Ask the agent to talk it through in a thread.</li>
          <li>An agent reviewing a pull request files its findings as threads under the code. Reply under one to ask why or push back.</li>
          <li>Edit a file with the Edit button and save with Ctrl S.</li>
        </ul>
        {count > 0 && <p className="text-amber">You have {count} comment{count === 1 ? "" : "s"} drafted.</p>}
        {threads > 0 && (
          <p>
            <button onClick={onThreads} className="text-accent hover:underline">
              {threads} open thread{threads === 1 ? "" : "s"}
            </button>
            {waiting > 0 && `, ${waiting} awaiting the agent's answer`}.
          </p>
        )}
      </div>
    </div>
  );
}

/** A comment on a whole file. */
function FileComposer({
  initial,
  editing,
  onDraft,
  onSubmit,
  onCancel,
}: {
  initial: string;
  editing: boolean;
  onDraft: (body: string) => void;
  onSubmit: (body: string) => void;
  onCancel: () => void;
}) {
  const [body, setBody] = useState(initial);
  return (
    <div className="rounded-lg border border-line border-l-[3px] border-l-accent bg-surface p-2">
      <textarea
        autoFocus
        value={body}
        onChange={(e) => {
          setBody(e.target.value);
          onDraft(e.target.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            onSubmit(body);
          } else if (e.key === "Escape") {
            e.preventDefault();
            onCancel();
          }
        }}
        rows={2}
        placeholder="A comment on the whole file"
        className="w-full resize-none rounded-md border border-line bg-bg px-2.5 py-1.5 text-sm outline-none focus:border-accent"
      />
      <div className="mt-1.5 flex items-center justify-end gap-2 text-xs">
        <span className="flex-1 text-muted">Ctrl+Enter to add · Esc to cancel</span>
        <button onClick={onCancel} className="rounded-md px-2.5 py-1 text-muted hover:bg-surface-2">
          Cancel
        </button>
        <button onClick={() => onSubmit(body)} disabled={!body.trim()} className="rounded-md bg-accent px-2.5 py-1 font-medium text-white disabled:opacity-40">
          {editing ? "Update" : "Add comment"}
        </button>
      </div>
    </div>
  );
}

/** An image as it is, or before and after when it changed. */
function ImageView({
  worktreeId,
  path,
  diff,
  from,
  version,
}: {
  worktreeId: string;
  path: string;
  diff: Changes["files"][number] | undefined;
  from: string | undefined;
  version: number;
}) {
  const now = diff?.status === "deleted" ? null : `${fileUrl(worktreeId, path)}&v=${version}`;
  const before =
    diff && diff.status !== "added" && diff.status !== "untracked" && from ? fileUrl(worktreeId, diff.old_path ?? path, from) : null;
  const shots: [string, string][] = [];
  if (before) shots.push(["Before", before]);
  if (now) shots.push([before ? "After" : diff ? "New" : "", now]);
  return (
    <div className="flex h-full gap-4 overflow-auto p-4">
      {shots.map(([label, src]) => (
        <figure key={label} className="flex min-w-0 flex-1 flex-col gap-2">
          {label && <figcaption className="text-xs font-medium text-muted">{label}</figcaption>}
          <Picture src={src} />
        </figure>
      ))}
    </div>
  );
}

function Picture({ src }: { src: string }) {
  const [size, setSize] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  return (
    <div className="checker grid min-h-0 flex-1 place-items-center overflow-auto rounded-xl border border-line p-4">
      {broken ? (
        <p className="text-sm text-muted">Couldn't show this image.</p>
      ) : (
        <img
          src={src}
          alt=""
          onLoad={(e) => setSize(`${e.currentTarget.naturalWidth} × ${e.currentTarget.naturalHeight}`)}
          onError={() => setBroken(true)}
          className="max-h-full max-w-full object-contain [image-rendering:auto]"
        />
      )}
      {size && <span className="mt-2 text-[11px] text-muted">{size}</span>}
    </div>
  );
}

