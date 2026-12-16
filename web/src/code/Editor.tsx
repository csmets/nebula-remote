import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, foldGutter, foldKeymap, HighlightStyle, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { goToNextChunk, goToPreviousChunk, MergeView, unifiedMergeView } from "@codemirror/merge";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Annotation, Compartment, EditorSelection, EditorState, StateEffect, StateField, type Extension, type Range, type Text } from "@codemirror/state";
import {
  Decoration,
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  showTooltip,
  WidgetType,
  type DecorationSet,
  type Tooltip,
} from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { useEffect, useRef, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { languageFor } from "./files";
import { lineDiff } from "./linediff";

/** A saved comment, shown under its lines. */
export interface Mark {
  id: string;
  start: number;
  end: number;
  body: string;
  outdated?: boolean;
}

/** A conversation with the agent, drawn under its lines. `key` changes
 * whenever what it shows does. */
export interface ThreadMark {
  id: string;
  start: number;
  end: number;
  key: string;
}

/** The comment being written (a new one, or `id` being edited). */
export interface Composing {
  id: string | null;
  start: number;
  end: number;
  body: string;
}

export interface EditorHandlers {
  /** Lines picked for a new comment, and their text. */
  startComment(start: number, end: number, quote: string): void;
  editComment(id: string): void;
  removeComment(id: string): void;
  draft(body: string): void;
  submit(body: string): void;
  /** Sends what's written to the agent at once, as a question in a thread
   * of its own. Undefined when there's no one to ask. */
  ask?(body: string): void;
  cancel(): void;
  /** A thread's card, drawn inside the code. */
  renderThread(id: string): ReactNode;
  /** An edit moved commented lines. */
  moved(marks: { id: string; start: number; end: number }[], composing: { start: number; end: number } | null): void;
  /** Typed into, while editing. */
  changed(text: string): void;
  save(): void;
}

// -- comments in the text --

const setMarks = StateEffect.define<{ marks: Mark[]; threads: ThreadMark[]; composing: Composing | null }>();
/** A change that came from disk, not from typing. */
const fromDisk = Annotation.define<boolean>();

interface Placed<T> {
  item: T;
  /** Starts of the first and last line, mapped through edits. */
  from: number;
  to: number;
}

interface MarksState {
  marks: Placed<Mark>[];
  threads: Placed<ThreadMark>[];
  composing: Placed<Composing> | null;
}

function lineStart(doc: Text, line: number) {
  return doc.line(Math.min(Math.max(1, line), doc.lines)).from;
}

function place<T extends { start: number; end: number }>(doc: Text, item: T): Placed<T> {
  return { item, from: lineStart(doc, item.start), to: lineStart(doc, item.end) };
}

const marksField = StateField.define<MarksState>({
  create: () => ({ marks: [], threads: [], composing: null }),
  update(value, tr) {
    for (const e of tr.effects) {
      if (e.is(setMarks)) {
        return {
          marks: e.value.marks.filter((m) => m.start > 0).map((m) => place(tr.state.doc, m)),
          threads: e.value.threads.filter((m) => m.start > 0).map((m) => place(tr.state.doc, m)),
          composing: e.value.composing ? place(tr.state.doc, e.value.composing) : null,
        };
      }
    }
    if (!tr.docChanged) return value;
    const map = <T,>(p: Placed<T>): Placed<T> => ({ ...p, from: tr.changes.mapPos(p.from, 1), to: tr.changes.mapPos(p.to, 1) });
    return { marks: value.marks.map(map), threads: value.threads.map(map), composing: value.composing && map(value.composing) };
  },
});

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Spaced by padding, not margins: the editor measures a widget's box,
 * and margins outside it would push the line numbers out of step. */
function wrap(box: HTMLElement) {
  const outer = el("div", "cm-review-wrap");
  outer.append(box);
  return outer;
}

function linesLabel(start: number, end: number) {
  return start === end ? `Line ${start}` : `Lines ${start}–${end}`;
}

class CommentWidget extends WidgetType {
  constructor(
    readonly mark: Mark,
    readonly start: number,
    readonly end: number,
    readonly h: { current: EditorHandlers },
  ) {
    super();
  }
  eq(o: CommentWidget) {
    return o.mark.id === this.mark.id && o.mark.body === this.mark.body && o.mark.outdated === this.mark.outdated && o.start === this.start && o.end === this.end;
  }
  toDOM() {
    const box = el("div", "cm-review");
    const head = el("div", "cm-review-head");
    head.append(el("span", "cm-review-where", linesLabel(this.start, this.end)));
    if (this.mark.outdated) head.append(el("span", "cm-review-outdated", "code changed"));
    head.append(el("span", "cm-review-gap"));
    const edit = el("button", "cm-review-btn", "Edit");
    edit.onclick = () => this.h.current.editComment(this.mark.id);
    const remove = el("button", "cm-review-btn", "Delete");
    remove.onclick = () => this.h.current.removeComment(this.mark.id);
    head.append(edit, remove);
    box.append(head, el("div", "cm-review-body", this.mark.body));
    return wrap(box);
  }
  ignoreEvent() {
    return true;
  }
}

/** A thread, drawn by React inside the code: its reply box keeps what's
 * typed while the thread's messages change around it. */
class ThreadWidget extends WidgetType {
  constructor(
    readonly mark: ThreadMark,
    readonly h: { current: EditorHandlers },
  ) {
    super();
  }
  eq(o: ThreadWidget) {
    return o.mark.id === this.mark.id && o.mark.key === this.mark.key;
  }
  toDOM(view: EditorView) {
    const outer = el("div", "cm-review-wrap");
    const host = el("div", "");
    outer.append(host);
    // Keys typed into the card are the card's, not the editor's.
    outer.addEventListener("keydown", (e) => e.stopPropagation());
    const root = createRoot(host);
    const resized = new ResizeObserver(() => view.requestMeasure());
    resized.observe(outer);
    roots.set(outer, { root, resized });
    root.render(this.h.current.renderThread(this.mark.id));
    return outer;
  }
  updateDOM(dom: HTMLElement) {
    const r = roots.get(dom);
    if (!r) return false;
    r.root.render(this.h.current.renderThread(this.mark.id));
    return true;
  }
  destroy(dom: HTMLElement) {
    const r = roots.get(dom);
    if (!r) return;
    roots.delete(dom);
    r.resized.disconnect();
    // Not while React may be rendering another root.
    setTimeout(() => r.root.unmount());
  }
  get estimatedHeight() {
    return 120;
  }
  ignoreEvent() {
    return true;
  }
}

const roots = new WeakMap<HTMLElement, { root: Root; resized: ResizeObserver }>();

class ComposerWidget extends WidgetType {
  constructor(
    readonly c: Composing,
    readonly start: number,
    readonly end: number,
    readonly h: { current: EditorHandlers },
  ) {
    super();
  }
  // The text lives in the textarea: typing never redraws it.
  eq(o: ComposerWidget) {
    return o.c.id === this.c.id && o.start === this.start && o.end === this.end;
  }
  toDOM() {
    const box = el("div", "cm-review cm-review-compose");
    const head = el("div", "cm-review-head");
    head.append(el("span", "cm-review-where", `${this.c.id ? "Edit comment on" : "Comment on"} ${linesLabel(this.start, this.end).toLowerCase()}`));
    const area = el("textarea", "cm-review-input");
    area.value = this.c.body;
    area.rows = 3;
    area.placeholder = "What should change here?";
    const fit = () => {
      area.style.height = "auto";
      area.style.height = `${Math.min(area.scrollHeight + 2, 320)}px`;
    };
    area.oninput = () => {
      this.h.current.draft(area.value);
      fit();
    };
    area.onkeydown = (e) => {
      e.stopPropagation();
      if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        if (area.value.trim()) this.h.current.submit(area.value);
      } else if (e.key === "Escape") {
        e.preventDefault();
        this.h.current.cancel();
      }
    };
    const actions = el("div", "cm-review-actions");
    actions.append(el("span", "cm-review-hint", "Ctrl+Enter to add · Esc to cancel"));
    const cancel = el("button", "cm-review-btn", "Cancel");
    cancel.onclick = () => this.h.current.cancel();
    const ok = el("button", "cm-review-btn cm-review-primary", this.c.id ? "Update" : "Add to review");
    ok.title = "Collect it in your review, to send to the agent with the rest";
    ok.onclick = () => area.value.trim() && this.h.current.submit(area.value);
    actions.append(cancel);
    if (!this.c.id && this.h.current.ask) {
      const ask = el("button", "cm-review-btn cm-review-ask", "Ask the agent");
      ask.title = "Send it now as a question, and talk it through in a thread here";
      ask.onclick = () => area.value.trim() && this.h.current.ask?.(area.value);
      actions.append(ask);
    }
    actions.append(ok);
    box.append(head, area, actions);
    const outer = wrap(box);
    requestAnimationFrame(() => {
      fit();
      area.focus({ preventScroll: true });
      area.setSelectionRange(area.value.length, area.value.length);
    });
    return outer;
  }
  ignoreEvent() {
    return true;
  }
}

const commentedLine = Decoration.line({ class: "cm-reviewed" });
const threadLine = Decoration.line({ class: "cm-threaded" });
const composingLine = Decoration.line({ class: "cm-reviewing" });

function commentDecorations(h: { current: EditorHandlers }) {
  return EditorView.decorations.compute([marksField], (state): DecorationSet => {
    const { marks, threads, composing } = state.field(marksField);
    const doc = state.doc;
    const out: Range<Decoration>[] = [];
    const lines = (from: number, to: number, deco: Decoration) => {
      for (let n = doc.lineAt(from).number, last = doc.lineAt(to).number; n <= last; n++) out.push(deco.range(doc.line(n).from));
    };
    for (const p of marks) {
      lines(p.from, p.to, commentedLine);
      const start = doc.lineAt(p.from).number;
      const end = doc.lineAt(p.to).number;
      out.push(Decoration.widget({ widget: new CommentWidget(p.item, start, end, h), block: true, side: 1 }).range(doc.lineAt(p.to).to));
    }
    for (const p of threads) {
      lines(p.from, p.to, threadLine);
      out.push(Decoration.widget({ widget: new ThreadWidget(p.item, h), block: true, side: 1 }).range(doc.lineAt(p.to).to));
    }
    if (composing) {
      lines(composing.from, composing.to, composingLine);
      const start = doc.lineAt(composing.from).number;
      const end = doc.lineAt(composing.to).number;
      out.push(Decoration.widget({ widget: new ComposerWidget(composing.item, start, end, h), block: true, side: 2 }).range(doc.lineAt(composing.to).to));
    }
    return Decoration.set(out, true);
  });
}

/** The lines a selection covers; one that ends at the start of a line
 * doesn't take that line. */
function selectedLines(state: EditorState) {
  const r = state.selection.main;
  const doc = state.doc;
  const start = doc.lineAt(r.from).number;
  const to = r.to > r.from && doc.lineAt(r.to).from === r.to ? r.to - 1 : r.to;
  const end = Math.max(start, doc.lineAt(to).number);
  return { start, end, quote: doc.sliceString(doc.line(start).from, doc.line(end).to) };
}

function startComment(view: EditorView, h: { current: EditorHandlers }) {
  const { start, end, quote } = selectedLines(view.state);
  // The lines stay marked while the comment is written; the selection
  // (and its Comment button) can go.
  view.dispatch({ selection: { anchor: view.state.selection.main.head } });
  h.current.startComment(start, end, quote);
  return true;
}

/** A "Comment" button by any selection. */
function selectionButton(h: { current: EditorHandlers }) {
  const tips = (state: EditorState): readonly Tooltip[] => {
    const r = state.selection.main;
    if (r.empty || state.field(marksField).composing) return [];
    return [
      {
        pos: r.head,
        above: r.head < r.anchor,
        strictSide: false,
        arrow: false,
        create(view) {
          const dom = el("button", "cm-review-start");
          dom.innerHTML =
            '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>';
          dom.append(" Comment", el("kbd", "", "C"));
          dom.onmousedown = (e) => {
            e.preventDefault();
            startComment(view, h);
          };
          return { dom };
        },
      },
    ];
  };
  return StateField.define<readonly Tooltip[]>({
    create: tips,
    update(value, tr) {
      if (!tr.docChanged && !tr.selection && !tr.effects.some((e) => e.is(setMarks))) return value;
      return tips(tr.state);
    },
    provide: (f) => showTooltip.computeN([f], (s) => s.field(f)),
  });
}

/** Clicking a line number selects the line; shift-click, down to it. */
const lineNumberSelect = lineNumbers({
  domEventHandlers: {
    mousedown(view, block, event) {
      const e = event as MouseEvent;
      if (e.button !== 0) return false;
      const doc = view.state.doc;
      const sel = view.state.selection.main;
      let anchor = block.from;
      let head = block.to;
      if (e.shiftKey) {
        const top = doc.lineAt(sel.from);
        const bottom = doc.lineAt(sel.to);
        anchor = Math.min(top.from, block.from);
        head = Math.max(bottom.to, block.to);
      }
      view.dispatch({ selection: { anchor, head } });
      view.focus();
      return true;
    },
  },
});

// -- looks --

const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.modifier, t.operatorKeyword, t.controlKeyword, t.definitionKeyword, t.moduleKeyword], color: "var(--hl-keyword)" },
  { tag: [t.string, t.special(t.string), t.character, t.docString], color: "var(--hl-string)" },
  { tag: [t.regexp, t.escape], color: "var(--hl-regexp)" },
  { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: "var(--hl-comment)", fontStyle: "italic" },
  { tag: [t.number, t.bool, t.null, t.atom, t.unit], color: "var(--hl-number)" },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.definition(t.function(t.variableName))], color: "var(--hl-function)" },
  { tag: [t.typeName, t.className, t.namespace, t.definition(t.typeName), t.standard(t.typeName)], color: "var(--hl-type)" },
  { tag: [t.propertyName, t.attributeName, t.labelName], color: "var(--hl-property)" },
  { tag: [t.tagName, t.angleBracket], color: "var(--hl-tag)" },
  { tag: [t.macroName, t.meta, t.annotation, t.processingInstruction], color: "var(--hl-meta)" },
  { tag: [t.self, t.special(t.variableName)], color: "var(--hl-keyword)" },
  { tag: t.heading, color: "var(--hl-function)", fontWeight: "600" },
  { tag: t.link, color: "var(--hl-string)", textDecoration: "underline" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strong, fontWeight: "600" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  { tag: t.invalid, color: "var(--red)" },
  { tag: [t.punctuation, t.separator, t.bracket, t.operator], color: "var(--hl-punct)" },
]);

const theme = EditorView.theme({
  "&": { height: "100%", fontSize: "13px", backgroundColor: "var(--bg)", color: "var(--text)" },
  ".cm-scroller": { fontFamily: 'ui-monospace, "JetBrains Mono", SFMono-Regular, Menlo, monospace', lineHeight: "1.6" },
  ".cm-content": { paddingBottom: "40vh" },
  ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--muted)", border: "none" },
  ".cm-lineNumbers .cm-gutterElement": { cursor: "pointer", padding: "0 8px 0 16px", minWidth: "44px", opacity: "0.75" },
  ".cm-lineNumbers .cm-gutterElement:hover": { opacity: "1", color: "var(--accent)" },
  ".cm-activeLineGutter": { backgroundColor: "transparent", color: "var(--text)" },
  ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--surface-2) 45%, transparent)" },
  "&.cm-focused": { outline: "none" },
  ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, .cm-content ::selection": {
    backgroundColor: "color-mix(in srgb, var(--accent) 28%, transparent) !important",
  },
  ".cm-cursor": { borderLeftColor: "var(--text)" },
  ".cm-selectionMatch": { backgroundColor: "color-mix(in srgb, var(--amber) 18%, transparent)" },
  ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--amber) 30%, transparent)", outline: "1px solid color-mix(in srgb, var(--amber) 60%, transparent)" },
  ".cm-searchMatch-selected": { backgroundColor: "color-mix(in srgb, var(--amber) 55%, transparent)" },
  ".cm-panels": { backgroundColor: "var(--surface)", color: "var(--text)" },
  ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--line)" },
  ".cm-panel input, .cm-panel button": { fontSize: "12px" },
  ".cm-tooltip": { border: "none", backgroundColor: "transparent" },
  ".cm-foldPlaceholder": { backgroundColor: "var(--surface-2)", border: "none", color: "var(--muted)", padding: "0 6px" },
  ".cm-collapsedLines": {
    backgroundColor: "var(--surface)",
    color: "var(--muted)",
    fontFamily: "ui-sans-serif, system-ui, sans-serif",
    fontSize: "12px",
    padding: "4px 16px",
    borderTop: "1px solid var(--line)",
    borderBottom: "1px solid var(--line)",
    background: "var(--surface)",
  },
  ".cm-collapsedLines:hover": { color: "var(--text)", backgroundColor: "var(--surface-2)" },
  ".cm-changedLine": { backgroundColor: "color-mix(in srgb, var(--green) 11%, transparent) !important" },
  ".cm-changedText": { background: "color-mix(in srgb, var(--green) 24%, transparent) !important" },
  ".cm-deletedChunk": { backgroundColor: "color-mix(in srgb, var(--red) 9%, transparent) !important", paddingLeft: "6px" },
  ".cm-deletedChunk .cm-deletedText, .cm-deletedChunk del": {
    background: "color-mix(in srgb, var(--red) 22%, transparent) !important",
    textDecoration: "none",
  },
  ".cm-changeGutter": { width: "3px", paddingLeft: "0" },
  ".cm-changedLineGutter": { backgroundColor: "var(--green)" },
  // Split: the old side, on the left, in red.
  "&.cm-merge-a .cm-changedLine": { backgroundColor: "color-mix(in srgb, var(--red) 9%, transparent) !important" },
  "&.cm-merge-a .cm-changedText": { background: "color-mix(in srgb, var(--red) 22%, transparent) !important" },
  "&.cm-merge-a .cm-changedLineGutter": { backgroundColor: "var(--red)" },
  ".cm-mergeSpacer": { backgroundColor: "color-mix(in srgb, var(--surface-2) 40%, transparent)" },
  ".cm-deletedLineGutter": { backgroundColor: "var(--red)" },
  ".cm-reviewed": { backgroundColor: "color-mix(in srgb, var(--amber) 9%, transparent)" },
  ".cm-reviewing": { backgroundColor: "color-mix(in srgb, var(--accent) 14%, transparent)" },
  ".cm-threaded": { backgroundColor: "color-mix(in srgb, var(--accent) 7%, transparent)" },
});

function isDark() {
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
}

const COLLAPSE = { margin: 4, minSize: 8 };

/** The diff against `original`, unchanged stretches folded away. */
function mergeView(original: string | null): Extension {
  if (original === null) return [];
  return unifiedMergeView({
    original,
    mergeControls: false,
    gutter: true,
    highlightChanges: true,
    syntaxHighlightDeletions: true,
    collapseUnchanged: COLLAPSE,
    diffConfig: { override: lineDiff },
  });
}

/** The old side of a split diff: read-only, no comments. */
function originalSide(dark: Compartment, language: Compartment): Extension {
  return [
    lineNumbers(),
    highlightSpecialChars(),
    foldGutter({ openText: "▾", closedText: "▸" }),
    drawSelection(),
    syntaxHighlighting(highlight),
    highlightSelectionMatches(),
    EditorView.lineWrapping,
    EditorState.readOnly.of(true),
    theme,
    dark.of(EditorView.darkTheme.of(isDark())),
    language.of([]),
  ];
}

// -- the component --

/** Where to scroll to: a line, flashed. `n` makes the same line again a new request. */
export interface Jump {
  line: number;
  n: number;
}

/** A CodeMirror view of one file: read-only unless `editable`, as a diff
 * against `original` when given (in one column, or side by side when
 * `split`), with review comments in line. Change `key` to open another
 * file. */
export function CodeEditor({
  path,
  text,
  revision,
  original,
  split = false,
  editable,
  commentable,
  marks,
  threads = [],
  composing,
  jump,
  handlers,
}: {
  path: string;
  /** What's on disk; a new value is merged in without losing the scroll. */
  text: string;
  /** Bumped to force `text` back in (a discarded edit). */
  revision: number;
  original: string | null;
  /** The diff side by side, old on the left, rather than in one column. */
  split?: boolean;
  editable: boolean;
  commentable: boolean;
  marks: Mark[];
  threads?: ThreadMark[];
  composing: Composing | null;
  jump: Jump | null;
  handlers: EditorHandlers;
}) {
  const host = useRef<HTMLDivElement>(null);
  /** The file's editor (the right side, when split). */
  const view = useRef<EditorView | null>(null);
  /** The old side, when split. */
  const side = useRef<EditorView | null>(null);
  const h = useRef(handlers);
  h.current = handlers;
  const parts = useRef({
    language: new Compartment(),
    merge: new Compartment(),
    readOnly: new Compartment(),
    dark: new Compartment(),
    comments: new Compartment(),
  });
  const sideBySide = split && original !== null;
  // What a rebuild starts from: the props as they are now.
  const latest = useRef({ text, original, editable, commentable, marks, threads, composing });
  latest.current = { text, original, editable, commentable, marks, threads, composing };
  /** The `original` the diff was last drawn against. */
  const drawnAgainst = useRef<string | null>(null);
  /** Carried from one layout to the next: what's typed, the selection,
   * and the line in view. */
  const carried = useRef<{ doc: string; selection: EditorSelection; line: number } | null>(null);

  // Built once per file (the parent keys on the path), and again when the
  // diff goes from one column to two or back.
  useEffect(() => {
    const p = parts.current;
    const now = latest.current;
    const carry = carried.current;
    carried.current = null;
    const commentExt = (on: boolean): Extension =>
      on
        ? [
            commentDecorations(h),
            selectionButton(h),
            keymap.of([{ key: "c", run: (v) => v.state.readOnly && !v.state.selection.main.empty && startComment(v, h) }]),
          ]
        : [];
    const extensions: Extension = [
      marksField,
      lineNumberSelect,
      highlightActiveLineGutter(),
      highlightSpecialChars(),
      history(),
      foldGutter({ openText: "▾", closedText: "▸" }),
      drawSelection(),
      indentOnInput(),
      syntaxHighlighting(highlight),
      bracketMatching(),
      highlightActiveLine(),
      highlightSelectionMatches(),
      search({ top: true }),
      keymap.of([
        { key: "Mod-s", preventDefault: true, run: () => (h.current.save(), true) },
        { key: "Alt-ArrowDown", run: goToNextChunk },
        { key: "Alt-ArrowUp", run: goToPreviousChunk },
        ...searchKeymap,
        ...foldKeymap,
        ...historyKeymap,
        ...defaultKeymap,
        indentWithTab,
      ]),
      theme,
      p.dark.of(EditorView.darkTheme.of(isDark())),
      p.readOnly.of(EditorState.readOnly.of(!now.editable)),
      p.language.of([]),
      p.merge.of(sideBySide ? [] : mergeView(now.original)),
      p.comments.of(commentExt(now.commentable)),
      // Two columns are too narrow to scroll sideways each on its own.
      sideBySide ? EditorView.lineWrapping : [],
      EditorView.updateListener.of((u) => {
        if (!u.docChanged || u.transactions.some((tr) => tr.annotation(fromDisk))) return;
        h.current.changed(u.state.doc.toString());
        const f = u.state.field(marksField);
        const lineOf = (pos: number) => u.state.doc.lineAt(pos).number;
        if (f.marks.length || f.composing) {
          h.current.moved(
            f.marks.map((m) => ({ id: m.item.id, start: lineOf(m.from), end: lineOf(m.to) })),
            f.composing && { start: lineOf(f.composing.from), end: lineOf(f.composing.to) },
          );
        }
      }),
    ];
    const doc = carry?.doc ?? now.text;
    const selection = carry?.selection;
    let v: EditorView;
    let merge: MergeView | null = null;
    if (sideBySide) {
      merge = new MergeView({
        a: { doc: now.original!, extensions: originalSide(p.dark, p.language) },
        b: { doc, selection, extensions },
        parent: host.current!,
        gutter: true,
        highlightChanges: true,
        collapseUnchanged: COLLAPSE,
        diffConfig: { override: lineDiff },
      });
      merge.dom.style.height = "100%";
      v = merge.b;
      side.current = merge.a;
    } else {
      v = new EditorView({ state: EditorState.create({ doc, selection, extensions }), parent: host.current! });
    }
    view.current = v;
    drawnAgainst.current = now.original;
    const views = merge ? [v, merge.a] : [v];
    v.dispatch({ effects: setMarks.of({ marks: now.marks, threads: now.threads, composing: now.composing }) });
    if (carry) {
      const at = v.state.doc.line(Math.min(carry.line, v.state.doc.lines)).from;
      // Once the two sides are lined up.
      requestAnimationFrame(() => view.current === v && v.dispatch({ effects: EditorView.scrollIntoView(at, { y: "center" }) }));
    }

    let cancelled = false;
    languageFor(path).then((lang) => {
      if (!cancelled && lang) for (const x of views) x.dispatch({ effects: p.language.reconfigure(lang) });
    });
    const media = window.matchMedia?.("(prefers-color-scheme: dark)");
    const onScheme = () => {
      for (const x of views) x.dispatch({ effects: p.dark.reconfigure(EditorView.darkTheme.of(isDark())) });
    };
    media?.addEventListener("change", onScheme);
    return () => {
      cancelled = true;
      media?.removeEventListener("change", onScheme);
      // The line in the middle of what's in view, to come back to.
      const scroller = merge ? merge.dom : v.scrollDOM;
      const box = scroller.getBoundingClientRect();
      const block = v.lineBlockAtHeight(box.top + box.height / 2 - v.documentTop);
      carried.current = { doc: v.state.doc.toString(), selection: v.state.selection, line: v.state.doc.lineAt(block.from).number };
      if (merge) merge.destroy();
      else v.destroy();
      view.current = null;
      side.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sideBySide]);

  // What's on disk changed: change only the part that differs, so the
  // scroll, the selection and the comments stay put.
  useEffect(() => {
    const v = view.current;
    if (!v) return;
    const old = v.state.doc.toString();
    if (old === text) return;
    let a = 0;
    const max = Math.min(old.length, text.length);
    while (a < max && old.charCodeAt(a) === text.charCodeAt(a)) a++;
    let b = 0;
    while (b < max - a && old.charCodeAt(old.length - 1 - b) === text.charCodeAt(text.length - 1 - b)) b++;
    v.dispatch({ changes: { from: a, to: old.length - b, insert: text.slice(a, text.length - b) }, annotations: fromDisk.of(true) });
  }, [text, revision]);

  useEffect(() => {
    const v = view.current;
    if (!v || original === drawnAgainst.current) return;
    drawnAgainst.current = original;
    const a = side.current;
    if (a) a.dispatch({ changes: { from: 0, to: a.state.doc.length, insert: original ?? "" } });
    else v.dispatch({ effects: parts.current.merge.reconfigure(mergeView(original)) });
  }, [original]);

  useEffect(() => {
    view.current?.dispatch({ effects: parts.current.readOnly.reconfigure(EditorState.readOnly.of(!editable)) });
  }, [editable]);

  useEffect(() => {
    view.current?.dispatch({ effects: setMarks.of({ marks, threads, composing }) });
  }, [marks, threads, composing]);

  useEffect(() => {
    const v = view.current;
    if (!v || !jump) return;
    const doc = v.state.doc;
    const line = doc.line(Math.min(Math.max(1, jump.line), doc.lines));
    v.dispatch({
      selection: { anchor: line.from },
      effects: EditorView.scrollIntoView(line.from, { y: "center" }),
    });
    v.focus();
  }, [jump]);

  return <div ref={host} className="h-full min-h-0" />;
}
