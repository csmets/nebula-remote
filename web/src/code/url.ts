/** A link into the code view (kept apart from it, so linking doesn't load
 * the editor). */
export function codeUrl(worktreeId: string, opts: { file?: string; line?: number; agent?: string } = {}) {
  const q = new URLSearchParams();
  if (opts.file) q.set("file", opts.file);
  if (opts.line) q.set("line", String(opts.line));
  if (opts.agent) q.set("agent", opts.agent);
  const s = q.toString();
  return `/code/${worktreeId}${s ? `?${s}` : ""}`;
}
