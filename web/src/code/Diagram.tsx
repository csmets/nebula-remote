import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ago, api, apiPath, errorText, type Changes, type Diagram } from "../api";
import { useNow } from "../components/ui";
import type { OpenFile, Scope } from "../pages/Changes";
import { fileLinks, isInside, linkBoxes, renderMermaid, useDark, type CodeLink } from "./mermaid";
import { Icon, ICONS } from "./parts";

const POLL_MS = 2000;

// Whether a scope's diagram is unfolded, kept for the tab, so going to the
// code from a box and back finds it as it was.
const shownKey = (worktreeId: string, scope: Scope) => `nebula-diagram-shown:${worktreeId}:${scope}`;
function readShown(key: string) {
  try {
    return sessionStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}
function saveShown(key: string, on: boolean) {
  try {
    if (on) sessionStorage.setItem(key, "1");
    else sessionStorage.removeItem(key);
  } catch {
    // Only a convenience.
  }
}

/** Claude's explanation of a worktree's changes, with Mermaid diagrams:
 * drawn on the PC when asked for, and kept there for when you come back. */
export function DiagramCard({
  worktreeId,
  scope,
  base,
  changes,
  onOpenFile,
}: {
  worktreeId: string;
  scope: Scope;
  /** The branch the changes were measured against, when not nebula's own. */
  base: string | null;
  changes: Changes;
  /** Opens a file in the app's code view; without it, boxes don't link. */
  onOpenFile?: OpenFile;
}) {
  const [diagram, setDiagram] = useState<Diagram | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const key = shownKey(worktreeId, scope);
  const [shown, setShownState] = useState(() => readShown(key));
  const setShown = (on: boolean) => {
    setShownState(on);
    saveShown(key, on);
  };
  const running = diagram?.state === "running";
  const now = useNow(running ? 1000 : 30_000);
  const path = `${apiPath`/api/worktrees/${worktreeId}/diagram`}?scope=${scope}`;

  // What was drawn before, and while it's being drawn, how it's going.
  useEffect(() => {
    let current = true;
    setDiagram(null);
    setError(null);
    setShownState(readShown(key));
    const read = () =>
      api<Diagram | null>(path)
        .then((d) => current && setDiagram(d))
        .catch(() => {});
    read();
    return () => {
      current = false;
    };
  }, [path, key]);
  useEffect(() => {
    if (!running) return;
    let current = true;
    const timer = setInterval(() => {
      api<Diagram | null>(path)
        .then((d) => {
          if (!current || !d) return;
          setDiagram(d);
          // Drawn while you watched: show it.
          if (d.state === "done") {
            setShownState(true);
            saveShown(key, true);
          }
        })
        .catch(() => {});
    }, POLL_MS);
    return () => {
      current = false;
      clearInterval(timer);
    };
  }, [path, key, running]);

  const draw = async (redraw: boolean) => {
    setShown(true);
    setError(null);
    setAsking(true);
    const on = scope === "branch" && base ? `&base=${encodeURIComponent(base)}` : "";
    try {
      setDiagram(await api<Diagram>(`${path}${on}`, { body: { redraw } }));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setAsking(false);
    }
  };

  if (changes.files.length === 0) return null;
  const stale = Boolean(diagram && changes.fingerprint && diagram.fingerprint !== changes.fingerprint);
  const done = diagram?.state === "done";
  const elapsed = diagram ? Math.max(0, Math.round((now - diagram.started_at) / 1000)) : 0;

  return (
    <section className="overflow-hidden rounded-xl border border-line bg-surface">
      <div className="flex items-center gap-2 px-3 py-2.5">
        <DiagramIcon className="size-4 shrink-0 text-accent" />
        <button
          onClick={() => done && setShown(!shown)}
          disabled={!done}
          aria-expanded={done ? shown : undefined}
          className="flex min-w-0 flex-1 items-center gap-1.5 text-left text-sm font-medium"
        >
          How it works
          {done && <Icon d={ICONS.chevron} className={`size-3.5 shrink-0 text-muted transition-transform ${shown ? "rotate-90" : ""}`} />}
          {done && diagram.finished_at && <span className="truncate text-xs font-normal text-muted">drawn {ago(diagram.finished_at, now)}</span>}
        </button>
        {running ? (
          <span className="flex shrink-0 items-center gap-1.5 text-xs text-muted">
            <Icon d={ICONS.refresh} className="size-3.5 animate-spin" />
            Drawing… {clock(elapsed)}
          </span>
        ) : (
          <button
            onClick={() => draw(done && !stale)}
            disabled={asking}
            className="shrink-0 rounded-md px-2 py-1 text-xs font-medium text-accent hover:bg-surface-2 active:bg-surface-2 disabled:opacity-50"
          >
            {!diagram ? "Draw a diagram" : done && !stale ? "Redraw" : diagram.state === "failed" ? "Try again" : "Draw again"}
          </button>
        )}
      </div>

      {!diagram && !error && (
        <p className="border-t border-line px-3 py-2.5 text-xs text-muted">
          Claude reads these changes on your PC and draws how they work. It takes about a minute, and keeps going if you leave.
        </p>
      )}
      {running && (
        <p className="border-t border-line px-3 py-2.5 text-xs text-muted">
          Claude is reading the changes. You can leave: the diagram will be here when you come back.
        </p>
      )}
      {stale && !running && (
        <p className="border-t border-line bg-amber/10 px-3 py-2 text-xs text-amber">The changes have moved on since this was drawn.</p>
      )}
      {(error || diagram?.state === "failed") && (
        <p className="border-t border-line bg-red/10 px-3 py-2.5 text-xs break-words whitespace-pre-wrap text-red">{error ?? diagram?.error}</p>
      )}
      {done && shown && diagram.markdown && (
        <div className="border-t border-line px-3 py-3">
          <Explanation markdown={diagram.markdown} changed={changes.files.map((f) => f.path)} onOpenFile={onOpenFile} />
        </div>
      )}
    </section>
  );
}

function clock(s: number) {
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

type Part = { kind: "text"; text: string } | { kind: "mermaid"; code: string };

/** Markdown split at its ```mermaid blocks. `%% file` lines just after a
 * block, where Claude sometimes puts them, belong to it. */
export function splitMermaid(markdown: string): Part[] {
  const parts: Part[] = [];
  const fence = /^(`{3,}|~{3,})[ \t]*mermaid[ \t]*\n([\s\S]*?)\n\1[ \t]*$/gm;
  const trailing = /(?:[ \t]*\n)*((?:[ \t]*%%[ \t]*file[ \t][^\n]*(?:\n|$))+)/y;
  let at = 0;
  for (const m of markdown.matchAll(fence)) {
    if (m.index < at) continue;
    const before = markdown.slice(at, m.index);
    if (before.trim()) parts.push({ kind: "text", text: before });
    at = m.index + m[0].length;
    let code = m[2];
    trailing.lastIndex = at;
    const links = trailing.exec(markdown);
    if (links) {
      code += `\n${links[1].trimEnd()}`;
      at = trailing.lastIndex;
    }
    parts.push({ kind: "mermaid", code });
  }
  const rest = markdown.slice(at);
  if (rest.trim()) parts.push({ kind: "text", text: rest });
  return parts;
}

/** `path` or `path:line`, as a link to code when the path is one we know. */
function codeTarget(text: string, known: Set<string>): CodeLink | null {
  const m = /^(.+?)(?::(\d+))?$/.exec(text.trim());
  if (!m || !known.has(m[1])) return null;
  return { path: m[1], line: m[2] ? Number(m[2]) : undefined };
}

function CodeButton({ link, open, children }: { link: CodeLink; open: OpenFile; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={() => open(link.path, link.line)}
      title={`Open ${link.path}${link.line ? `:${link.line}` : ""}`}
      className="text-accent underline decoration-accent/40 underline-offset-2"
    >
      {children}
    </button>
  );
}

function Explanation({ markdown, changed, onOpenFile }: { markdown: string; changed: string[]; onOpenFile?: OpenFile }) {
  const parts = useMemo(() => splitMermaid(markdown), [markdown]);
  // Paths the text can link to: the changed files, and those the boxes link
  // to (checked on the PC).
  const known = useMemo(() => {
    const paths = new Set(changed);
    for (const p of parts) if (p.kind === "mermaid") for (const link of fileLinks(p.code).values()) paths.add(link.path);
    return paths;
  }, [parts, changed]);
  // Links in the text never leave the app: a file opens in the code view,
  // anything else is plain text.
  const components = useMemo(
    () => ({
      a: ({ href, children }: { href?: string; children?: ReactNode }) => {
        const link = href && isInside(href) ? codeTarget(href, known) : null;
        return link && onOpenFile ? <CodeButton link={link} open={onOpenFile}>{children}</CodeButton> : <span>{children}</span>;
      },
      code: ({ className, children }: { className?: string; children?: ReactNode }) => {
        const text = typeof children === "string" ? children : null;
        const link = !className && text && !text.includes("\n") ? codeTarget(text, known) : null;
        return link && onOpenFile ? (
          <CodeButton link={link} open={onOpenFile}>
            <code>{children}</code>
          </CodeButton>
        ) : (
          <code className={className}>{children}</code>
        );
      },
    }),
    [known, onOpenFile],
  );
  return (
    <div className="space-y-3">
      {parts.map((p, i) =>
        p.kind === "text" ? (
          <div key={i} className="md text-sm">
            <Markdown remarkPlugins={[remarkGfm]} components={components}>
              {p.text}
            </Markdown>
          </div>
        ) : (
          <MermaidBlock key={i} code={p.code} onOpenFile={onOpenFile} />
        ),
      )}
    </div>
  );
}

/** Makes the boxes of the diagram drawn in `ref` open their code, once per
 * drawing. Returns how many boxes link somewhere. */
function useLinkedBoxes(ref: React.RefObject<HTMLDivElement | null>, svg: string | null, links: Map<string, CodeLink>, open?: (link: CodeLink) => void) {
  const [linked, setLinked] = useState(0);
  const latest = useRef(open);
  latest.current = open;
  useEffect(() => {
    if (!svg || !ref.current || !latest.current) return setLinked(0);
    // The SVG is set anew whenever `svg` changes, so listeners never pile up.
    setLinked(linkBoxes(ref.current, links, (link) => latest.current?.(link)));
  }, [ref, svg, links]);
  return linked;
}

function MermaidBlock({ code, onOpenFile }: { code: string; onOpenFile?: OpenFile }) {
  const dark = useDark();
  const [svg, setSvg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [source, setSource] = useState(false);
  const [full, setFull] = useState(false);
  const links = useMemo(() => fileLinks(code), [code]);
  const ref = useRef<HTMLDivElement>(null);
  const open = onOpenFile && ((link: CodeLink) => onOpenFile(link.path, link.line));
  const linked = useLinkedBoxes(ref, svg, links, open);

  useEffect(() => {
    let current = true;
    renderMermaid(code)
      .then((s) => {
        if (!current) return;
        setSvg(s);
        setError(null);
      })
      .catch((e) => {
        if (!current) return;
        setSvg(null);
        setError(e instanceof Error ? e.message : String(e));
      });
    return () => {
      current = false;
    };
  }, [code, dark]);

  return (
    <div className="overflow-hidden rounded-lg border border-line bg-bg">
      {svg ? (
        <div
          ref={ref}
          role="button"
          tabIndex={0}
          onClick={() => setFull(true)}
          onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && setFull(true)}
          title="Open full screen"
          className="mermaid cursor-zoom-in p-2"
          dangerouslySetInnerHTML={{ __html: svg }}
        />
      ) : error ? (
        <p className="px-3 py-2.5 text-xs break-words whitespace-pre-wrap text-red">Couldn't draw this one: {error.split("\n")[0]}. Try Redraw.</p>
      ) : (
        <p className="px-3 py-6 text-center text-xs text-muted">Drawing…</p>
      )}
      <div className="flex items-center justify-end gap-1 border-t border-line px-1.5 py-1">
        {linked > 0 && <span className="mr-auto pl-1.5 text-[11px] text-muted">Tap a highlighted box to open its code</span>}
        <button onClick={() => setSource(!source)} className="rounded-md px-2 py-1 text-[11px] font-medium text-muted hover:bg-surface-2">
          {source || (error && !svg) ? "Hide source" : "Source"}
        </button>
        {svg && (
          <button onClick={() => setFull(true)} className="rounded-md px-2 py-1 text-[11px] font-medium text-accent hover:bg-surface-2">
            Full screen
          </button>
        )}
      </div>
      {(source || (error && !svg)) && (
        <pre className="max-h-72 overflow-auto border-t border-line px-3 py-2 font-mono text-[11px] leading-[1.5] whitespace-pre">{code}</pre>
      )}
      {full && svg && (
        <Viewer
          svg={svg}
          links={links}
          onOpen={
            open &&
            ((link) => {
              setFull(false);
              open(link);
            })
          }
          onClose={() => setFull(false)}
        />
      )}
    </div>
  );
}

const ZOOMS = [0.25, 0.33, 0.5, 0.67, 0.8, 1, 1.25, 1.5, 2, 3, 4];

/** A diagram over everything, to pan and zoom. */
function Viewer({
  svg,
  links,
  onOpen,
  onClose,
}: {
  svg: string;
  links: Map<string, CodeLink>;
  onOpen?: (link: CodeLink) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useLinkedBoxes(ref, svg, links, onOpen);
  const natural = useMemo(() => {
    const box = /viewBox="[-\d.]+[ ,]+[-\d.]+[ ,]+([\d.]+)/.exec(svg);
    return box ? Number(box[1]) : 800;
  }, [svg]);
  // Starts fitting the screen's width, never past life size.
  const fit = Math.min(1, (window.innerWidth - 32) / natural);
  const [zoom, setZoom] = useState(fit);

  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", key);
    const overflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    return () => {
      window.removeEventListener("keydown", key);
      document.body.style.overflow = overflow;
    };
  }, [onClose]);

  const step = (dir: 1 | -1) => {
    const next = dir > 0 ? ZOOMS.find((z) => z > zoom + 0.001) : [...ZOOMS].reverse().find((z) => z < zoom - 0.001);
    if (next) setZoom(next);
  };
  const tool = "grid size-9 place-items-center rounded-lg bg-surface-2 text-lg font-medium active:bg-line disabled:opacity-40";

  return createPortal(
    <div className="fixed inset-0 z-50 flex flex-col bg-bg" role="dialog" aria-label="Diagram">
      <div className="flex items-center gap-2 border-b border-line bg-surface px-3 py-2 pt-[max(0.5rem,env(safe-area-inset-top))]">
        <button onClick={() => step(-1)} disabled={zoom <= ZOOMS[0]} aria-label="Zoom out" className={tool}>
          −
        </button>
        <button onClick={() => setZoom(fit)} className="min-w-14 text-center text-xs text-muted tabular-nums" title="Fit to width">
          {Math.round(zoom * 100)}%
        </button>
        <button onClick={() => step(1)} disabled={zoom >= ZOOMS[ZOOMS.length - 1]} aria-label="Zoom in" className={tool}>
          +
        </button>
        <button onClick={onClose} className="ml-auto rounded-lg px-3 py-2 text-sm font-medium text-accent active:bg-surface-2">
          Close
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-auto p-4">
        <div ref={ref} className="mermaid mermaid-full mx-auto" style={{ width: natural * zoom }} dangerouslySetInnerHTML={{ __html: svg }} />
      </div>
    </div>,
    document.body,
  );
}

function DiagramIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <rect x="3" y="3" width="7" height="5" rx="1" />
      <rect x="14" y="16" width="7" height="5" rx="1" />
      <rect x="3" y="16" width="7" height="5" rx="1" />
      <path d="M6.5 8v8M10 18.5h4M6.5 12h11v4" />
    </svg>
  );
}
