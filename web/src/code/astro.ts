import { html } from "@codemirror/lang-html";
import { tsxLanguage, typescriptLanguage } from "@codemirror/lang-javascript";
import { defineLanguageFacet, Language, languageDataProp, LanguageSupport } from "@codemirror/language";
import { NodeSet, NodeType, parseMixed, Parser, Tree, type Input, type PartialParse, type TreeFragment } from "@lezer/common";
import { styleTags, tags as t } from "@lezer/highlight";

// An .astro file is a `---` fenced block of TypeScript, then an HTML
// template with `{expressions}` in its text and tags. The parser here
// only finds those parts; TypeScript parses the frontmatter, TSX each
// expression, and HTML the markup between the expressions, as if they
// weren't there, so an expression can't throw the markup off.

const ts = typescriptLanguage.parser;
const tsx = tsxLanguage.parser;

/** Astro's `<script>` tags are TypeScript unless given another type. */
const base = html({
  selfClosingTags: true,
  nestedLanguages: [{ tag: "script", attrs: (a) => !a.type || a.type === "module", parser: ts }],
});

const data = defineLanguageFacet({ commentTokens: { block: { open: "<!--", close: "-->" } } });

const nodes = new NodeSet(
  ["Document", "Frontmatter", "FrontmatterFence", "FrontmatterCode", "Template", "Markup", "Expression", "Is"].map((name, id) =>
    NodeType.define({ id, name, top: id === 0 }),
  ),
).extend(styleTags({ FrontmatterFence: t.processingInstruction, Is: t.definitionOperator }), languageDataProp.add({ Document: data }));
const [DOCUMENT, FRONTMATTER, FENCE, CODE, TEMPLATE, MARKUP, EXPRESSION, IS] = nodes.types;

interface Span {
  from: number;
  to: number;
}

/** Where the frontmatter's fences sit, if the file opens with one. */
function fences(text: string) {
  const open = /^(\s*)---[ \t]*(?:\r?\n|$)/.exec(text);
  if (!open) return null;
  const openFrom = open[1].length;
  const codeFrom = open[0].length;
  const close = /^---[ \t]*\r?$/m.exec(text.slice(codeFrom));
  const codeTo = close ? codeFrom + close.index : text.length;
  const end = close ? codeTo + close[0].length : text.length;
  return { openFrom, openTo: openFrom + 3, codeFrom, codeTo, end };
}

/** Just past the `}` that closes the `{` at `at`, skipping strings and
 * block comments; the end of `text` if it never closes. A quote with no
 * partner on its line is taken as an apostrophe in JSX text. */
function closeBrace(text: string, at: number) {
  let depth = 0;
  for (let i = at; i < text.length; i++) {
    const c = text[i];
    if (c === "{") depth++;
    else if (c === "}" && --depth === 0) return i + 1;
    else if (c === "/" && text[i + 1] === "*") {
      const end = text.indexOf("*/", i + 2);
      i = end < 0 ? text.length : end + 1;
    } else if (c === '"' || c === "'" || c === "`") {
      let j = i + 1;
      while (j < text.length && text[j] !== c && (c === "`" || text[j] !== "\n")) j += text[j] === "\\" ? 2 : 1;
      if (text[j] === c) i = j;
    }
  }
  return text.length;
}

const TAG = /<(\/?)([a-zA-Z][\w:.-]*)/y;

/** The `{expression}` spans of a template, braces included, each marked
 * when it's an attribute's value. Comments, quoted attribute values and
 * the bodies of <script> and <style> have none. */
function expressions(text: string) {
  const spans: (Span & { value: boolean })[] = [];
  const lower = text.toLowerCase();
  let inTag = false;
  let raw: string | null = null;
  for (let i = 0; i < text.length; ) {
    const c = text[i];
    if (c === "{") {
      const end = closeBrace(text, i);
      spans.push({ from: i, to: end, value: inTag && text[i - 1] === "=" });
      i = end;
    } else if (inTag && (c === '"' || c === "'")) {
      const end = text.indexOf(c, i + 1);
      i = end < 0 ? text.length : end + 1;
    } else if (inTag && c === ">") {
      inTag = false;
      i++;
      if (raw && text[i - 2] !== "/") {
        const close = lower.indexOf(`</${raw}`, i);
        i = close < 0 ? text.length : close;
      }
    } else if (!inTag && text.startsWith("<!--", i)) {
      const end = text.indexOf("-->", i + 4);
      i = end < 0 ? text.length : end + 3;
    } else if (!inTag && c === "<" && ((TAG.lastIndex = i), TAG.exec(text))) {
      const name = text.slice(i + 1, TAG.lastIndex).toLowerCase();
      raw = name === "script" || name === "style" ? name : null;
      inTag = true;
      i = TAG.lastIndex;
    } else {
      i++;
    }
  }
  return spans;
}

const leaf = (type: NodeType, length: number) => new Tree(type, [], [], length);

/** A node over `length` characters whose children sit at `spans`. */
function branch(type: NodeType, length: number, spans: (Span & { type: NodeType; tree?: Tree })[]) {
  const kept = spans.filter((s) => s.to > s.from);
  return new Tree(
    type,
    kept.map((s) => s.tree ?? leaf(s.type, s.to - s.from)),
    kept.map((s) => s.from),
    length,
  );
}

function template(text: string) {
  const children: (Span & { type: NodeType })[] = [];
  let pos = 0;
  for (const e of expressions(text)) {
    // HTML would take what follows a bare `=` as the value, so it
    // doesn't see the `=` either.
    const at = e.value ? e.from - 1 : e.from;
    children.push({ type: MARKUP, from: pos, to: at });
    if (e.value) children.push({ type: IS, from: at, to: e.from });
    children.push({ type: EXPRESSION, from: e.from, to: e.to });
    pos = e.to;
  }
  children.push({ type: MARKUP, from: pos, to: text.length });
  return branch(TEMPLATE, text.length, children);
}

/** Splits the whole file in one go, on every parse. */
class SplitParse implements PartialParse {
  parsedPos: number;
  stoppedAt: number | null = null;
  private input: Input;
  private to: number;
  constructor(input: Input, from: number, to: number) {
    this.input = input;
    this.parsedPos = from;
    this.to = to;
  }
  advance() {
    const text = this.input.read(this.parsedPos, this.to);
    const f = fences(text);
    const at = f ? f.end : 0;
    const parts = [{ type: TEMPLATE, from: at, to: text.length, tree: template(text.slice(at)) }];
    if (f) {
      const front = branch(FRONTMATTER, f.end, [
        { type: FENCE, from: f.openFrom, to: f.openTo },
        { type: CODE, from: f.codeFrom, to: f.codeTo },
        { type: FENCE, from: f.codeTo, to: f.end },
      ]);
      parts.unshift({ type: FRONTMATTER, from: 0, to: f.end, tree: front });
    }
    this.parsedPos = this.to;
    return branch(DOCUMENT, text.length, parts);
  }
  stopAt(pos: number) {
    this.stoppedAt = pos;
  }
}

const nest = parseMixed((node) => {
  if (node.type === CODE) return { parser: ts };
  if (node.type === EXPRESSION) return { parser: tsx };
  if (node.type === TEMPLATE) return { parser: base.language.parser, overlay: (n) => n.type === MARKUP };
  return null;
});

class AstroParser extends Parser {
  createParse(input: Input, fragments: readonly TreeFragment[], ranges: readonly Span[]) {
    return nest(new SplitParse(input, ranges[0].from, ranges[ranges.length - 1].to), input, fragments, ranges);
  }
}

export const astroLanguage = new Language(data, new AstroParser(), [], "astro");

export function astro() {
  return new LanguageSupport(astroLanguage, base.support);
}
