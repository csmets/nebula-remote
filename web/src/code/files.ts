import { LanguageDescription, type LanguageSupport } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { api, apiPath, ApiError, errorText } from "../api";

/** A file as read for the code view. */
export type Loaded =
  | { kind: "text"; text: string; etag: string }
  | { kind: "binary"; etag: string; size: number }
  | { kind: "missing" }
  | { kind: "error"; message: string };

export interface Listing {
  files: string[];
  truncated: boolean;
}

export function fileUrl(worktreeId: string, path: string, rev?: string | null) {
  const q = new URLSearchParams({ path });
  if (rev) q.set("rev", rev);
  return `${apiPath`/api/worktrees/${worktreeId}/file`}?${q}`;
}

/** A file on disk, or at commit `rev`. Given the `etag` already held,
 * resolves to null when it hasn't changed. */
export async function loadFile(worktreeId: string, path: string, rev?: string | null, etag?: string): Promise<Loaded | null> {
  let res: Response;
  try {
    res = await fetch(fileUrl(worktreeId, path, rev), {
      cache: "no-store",
      credentials: "same-origin",
      headers: etag ? { "If-None-Match": `"${etag}"` } : undefined,
    });
  } catch (e) {
    return { kind: "error", message: errorText(e) };
  }
  if (res.status === 304) return null;
  if (res.status === 404) return { kind: "missing" };
  if (!res.ok) return { kind: "error", message: (await res.text()) || res.statusText };
  const tag = (res.headers.get("etag") ?? "").replace(/^W\//, "").replaceAll('"', "");
  const bytes = new Uint8Array(await res.arrayBuffer());
  if (looksBinary(bytes)) return { kind: "binary", etag: tag, size: bytes.length };
  return { kind: "text", text: new TextDecoder().decode(bytes), etag: tag };
}

/** As git decides: a NUL byte early on. */
function looksBinary(bytes: Uint8Array) {
  const n = Math.min(bytes.length, 8000);
  for (let i = 0; i < n; i++) if (bytes[i] === 0) return true;
  return false;
}

/** Writes an edit back, if the file still holds `etag`. Returns the new tag. */
export async function saveFile(worktreeId: string, path: string, text: string, etag: string): Promise<string> {
  const res = await fetch(fileUrl(worktreeId, path), {
    method: "PUT",
    credentials: "same-origin",
    headers: { "If-Match": `"${etag}"`, "content-type": "text/plain; charset=utf-8" },
    body: text,
  });
  if (!res.ok) throw new ApiError(res.status, (await res.text()) || res.statusText);
  return ((await res.json()) as { etag: string }).etag;
}

export const listFiles = (worktreeId: string) => api<Listing>(apiPath`/api/worktrees/${worktreeId}/files`);

/** Opens the worktree — or a file in it, at a line — in the editor on the PC. */
export async function openInEditor(worktreeId: string, path?: string, line?: number) {
  await api(apiPath`/api/worktrees/${worktreeId}/open`, { body: { path: path ?? null, line: line ?? null } });
}

const IMAGE = new Set(["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico", "svg"]);

export function extOf(path: string) {
  const name = baseName(path);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export const isImage = (path: string) => IMAGE.has(extOf(path));
export const isMarkdown = (path: string) => ["md", "markdown", "mdx"].includes(extOf(path));

export function baseName(path: string) {
  return path.slice(path.lastIndexOf("/") + 1);
}

export function dirName(path: string) {
  const slash = path.lastIndexOf("/");
  return slash < 0 ? "" : path.slice(0, slash);
}

/** CodeMirror's own list, plus the languages it lacks. */
const known = [
  ...languages,
  LanguageDescription.of({ name: "Astro", extensions: ["astro"], load: () => import("./astro").then((m) => m.astro()) }),
];

/** The syntax for a file, loaded on demand. */
export async function languageFor(path: string): Promise<LanguageSupport | null> {
  const found = LanguageDescription.matchFilename(known, baseName(path));
  try {
    return found ? await found.load() : null;
  } catch {
    return null;
  }
}

/** A loose match of `query`'s letters, in order, in `path`; higher is
 * better, null is no match. Runs of letters, word starts and the file's
 * own name count for more. */
export function fuzzyScore(query: string, path: string): number | null {
  const q = query.toLowerCase().replace(/\s+/g, "");
  if (!q) return 0;
  const s = path.toLowerCase();
  const base = s.lastIndexOf("/") + 1;
  let score = 0;
  let from = 0;
  let prev = -2;
  for (const ch of q) {
    const i = s.indexOf(ch, from);
    if (i < 0) return null;
    score += 1;
    if (i === prev + 1) score += 4;
    if (i >= base) score += 2;
    if (i === 0 || "/._- ".includes(s[i - 1])) score += 3;
    prev = i;
    from = i + 1;
  }
  const name = s.slice(base);
  if (name.startsWith(q)) score += 30;
  else if (name.includes(q)) score += 20;
  return score - s.length * 0.02;
}

export function rankFiles(query: string, files: string[], limit: number, boost?: (path: string) => number) {
  const out: { path: string; score: number }[] = [];
  for (const path of files) {
    const score = fuzzyScore(query, path);
    if (score !== null) out.push({ path, score: score + (boost?.(path) ?? 0) });
  }
  out.sort((a, b) => b.score - a.score || a.path.localeCompare(b.path));
  return out.slice(0, limit).map((r) => r.path);
}
