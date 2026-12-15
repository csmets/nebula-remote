/** Changed files as folders, to fold away the parts already read. */
export interface Folder<T> {
  /** As shown: a folder that only holds one folder takes it in, so
   * `web/src/code` is one row, not three. */
  name: string;
  /** The full path; the root's is empty. */
  path: string;
  folders: Folder<T>[];
  files: T[];
}

export function folderTree<T extends { path: string }>(items: T[]): Folder<T> {
  const root: Folder<T> = { name: "", path: "", folders: [], files: [] };
  const byPath = new Map<string, Folder<T>>([["", root]]);
  for (const item of items) {
    const parts = item.path.split("/");
    let folder = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const path = parts.slice(0, i + 1).join("/");
      let next = byPath.get(path);
      if (!next) {
        next = { name: parts[i], path, folders: [], files: [] };
        byPath.set(path, next);
        folder.folders.push(next);
      }
      folder = next;
    }
    folder.files.push(item);
  }
  return tidy(root);
}

function tidy<T extends { path: string }>(folder: Folder<T>): Folder<T> {
  let folders = folder.folders.map(tidy);
  // Run a lone folder into its one child, but never into the root.
  folders = folders.map((f) =>
    f.files.length === 0 && f.folders.length === 1 ? { ...f.folders[0], name: `${f.name}/${f.folders[0].name}` } : f,
  );
  folders.sort((a, b) => a.name.localeCompare(b.name));
  const files = [...folder.files].sort((a, b) => a.path.localeCompare(b.path));
  return { ...folder, folders, files };
}

/** Every file in the folder, in the order the tree shows them. */
export function filesIn<T>(folder: Folder<T>): T[] {
  return [...folder.folders.flatMap(filesIn), ...folder.files];
}

/** Every folder's path, outermost first. */
export function foldersIn<T>(folder: Folder<T>): string[] {
  return folder.folders.flatMap((f) => [f.path, ...foldersIn(f)]);
}
