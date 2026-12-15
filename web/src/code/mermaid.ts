import { useEffect, useState } from "react";

type Mermaid = typeof import("mermaid").default;

// Mermaid is big: it's only fetched once a diagram is shown.
let loading: Promise<Mermaid> | null = null;
const load = () => (loading ??= import("mermaid").then((m) => m.default));

let count = 0;

/** The app's colours, for Mermaid's base theme, which works them out from
 * hex. One it can't read is left to Mermaid: an empty one fails every render. */
function themeVariables() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  const vars: Record<string, string | boolean> = {
    darkMode: matchMedia("(prefers-color-scheme: dark)").matches,
    background: v("--surface"),
    primaryColor: v("--surface-2"),
    primaryTextColor: v("--text"),
    // Boxes that open code get the accent (see .mermaid .linked).
    primaryBorderColor: v("--muted"),
    secondaryColor: v("--bg"),
    tertiaryColor: v("--surface"),
    lineColor: v("--muted"),
    textColor: v("--text"),
    mainBkg: v("--surface-2"),
    nodeBorder: v("--muted"),
    clusterBkg: v("--bg"),
    clusterBorder: v("--line"),
    edgeLabelBackground: v("--surface"),
    actorBkg: v("--surface-2"),
    actorBorder: v("--muted"),
    actorTextColor: v("--text"),
    signalColor: v("--muted"),
    signalTextColor: v("--text"),
    noteBkgColor: v("--surface"),
    noteTextColor: v("--text"),
    noteBorderColor: v("--line"),
    fontFamily: 'ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, sans-serif',
    fontSize: "14px",
  };
  return Object.fromEntries(Object.entries(vars).filter(([, value]) => value !== ""));
}

/** Where a box in a diagram leads: a file in the worktree, at a line. */
export interface CodeLink {
  path: string;
  line?: number;
}

/** The `%% file <id> <path>[:<line>]` comments that link a diagram's boxes
 * to code, by box id. Only paths inside the worktree count. */
export function fileLinks(code: string): Map<string, CodeLink> {
  const links = new Map<string, CodeLink>();
  for (const m of code.matchAll(/^[ \t]*%%[ \t]*file[ \t]+(\S+)[ \t]+(.+?)[ \t]*$/gm)) {
    const at = /^(.*?):(\d+)$/.exec(m[2]);
    const link = at ? { path: at[1], line: Number(at[2]) } : { path: m[2] };
    if (isInside(link.path)) links.set(m[1], link);
  }
  return links;
}

/** A relative path that stays inside the worktree. */
export function isInside(path: string) {
  return path !== "" && !path.startsWith("/") && !/^[a-z][a-z0-9+.-]*:/i.test(path) && path.split("/").every((part) => part !== "..");
}

/** The diagram as drawn: a quoted participant alias loses its quotes (Mermaid
 * shows them), and `click` lines go, so a diagram never leads out of the app. */
export function tidyMermaid(code: string): string {
  return code
    .replace(/^(\s*(?:participant|actor)\s+\S+\s+as\s+)"([^"]*)"\s*$/gm, "$1$2")
    .replace(/^[ \t]*click[ \t].*$/gm, "");
}

/** A Mermaid diagram as SVG; throws Mermaid's parse error when it's invalid. */
export async function renderMermaid(code: string): Promise<string> {
  const mermaid = await load();
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: "strict",
    suppressErrorRendering: true,
    theme: "base",
    themeVariables: themeVariables(),
    flowchart: { htmlLabels: true, curve: "basis" },
  });
  const id = `mermaid-${++count}`;
  try {
    return (await mermaid.render(id, tidyMermaid(code))).svg;
  } finally {
    // A failed render can leave its scratch element behind.
    document.getElementById(id)?.remove();
    document.getElementById(`d${id}`)?.remove();
  }
}

/** The boxes of a drawn diagram, by the id its code gives them. Flowcharts,
 * class, state and ER diagrams name a box's group `<svg id>-<kind>-<id>-<n>`;
 * a sequence diagram's participants carry their id as `name`. */
function boxes(root: Element): Map<string, Element[]> {
  const found = new Map<string, Element[]>();
  const add = (id: string, el: Element) => found.set(id, [...(found.get(id) ?? []), el]);
  const svg = root.querySelector("svg");
  if (!svg) return found;
  const prefix = `${svg.id}-`;
  for (const el of svg.querySelectorAll("g[id]")) {
    if (!el.id.startsWith(prefix)) continue;
    const m = /^(?:flowchart|classId|state|entity)-(.+)-\d+$/.exec(el.id.slice(prefix.length));
    if (m) add(m[1], el);
  }
  for (const el of svg.querySelectorAll("rect.actor[name], g.actor-man[name]")) {
    const id = el.getAttribute("name")!;
    // A participant's box and its name share a group; a stick figure is one.
    add(id, el.tagName.toLowerCase() === "rect" && el.parentElement ? el.parentElement : el);
  }
  return found;
}

/** Makes the boxes that have a link open it. Returns how many it linked. */
export function linkBoxes(root: Element, links: Map<string, CodeLink>, open: (link: CodeLink) => void): number {
  let linked = 0;
  for (const [id, els] of boxes(root)) {
    const link = links.get(id);
    if (!link) continue;
    linked++;
    const where = link.line ? `${link.path}:${link.line}` : link.path;
    for (const el of els) {
      el.classList.add("linked");
      el.setAttribute("role", "link");
      el.setAttribute("tabindex", "0");
      el.setAttribute("aria-label", `Open ${where}`);
      const title = document.createElementNS("http://www.w3.org/2000/svg", "title");
      title.textContent = `Open ${where}`;
      el.prepend(title);
      const go = (e: Event) => {
        e.preventDefault();
        e.stopPropagation();
        open(link);
      };
      el.addEventListener("click", go);
      el.addEventListener("keydown", (e) => {
        const key = (e as KeyboardEvent).key;
        if (key === "Enter" || key === " ") go(e);
      });
    }
  }
  // Belt and braces: nothing else in a diagram navigates.
  for (const a of root.querySelectorAll("a")) a.addEventListener("click", (e) => e.preventDefault());
  return linked;
}

/** Whether the system is dark, kept up to date, to redraw diagrams in it. */
export function useDark() {
  const [dark, setDark] = useState(() => matchMedia("(prefers-color-scheme: dark)").matches);
  useEffect(() => {
    const query = matchMedia("(prefers-color-scheme: dark)");
    const change = () => setDark(query.matches);
    query.addEventListener("change", change);
    return () => query.removeEventListener("change", change);
  }, []);
  return dark;
}
