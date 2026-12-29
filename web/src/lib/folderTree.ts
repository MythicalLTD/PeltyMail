/** Folder hierarchy for the sidebar, shared by IMAP/JMAP (path + delimiter) and EWS (parent). */
export interface TreeFolder {
  path: string;
  name: string;
  delimiter: string | null;
  special: string | null;
  parent?: string | null;
}

export interface TreeRow<F extends TreeFolder> {
  folder: F;
  depth: number;
  hasChildren: boolean;
  expanded: boolean;
  /** Descendants hidden because this row is collapsed (to sum their unread counts). */
  hidden: F[];
}

/** The nearest listed ancestor of `f`, or null at the top. Special folders are always on
 *  top, so Gmail's "[Gmail]/Sent" is not shown under a hidden "[Gmail]" container. */
export function parentPath<F extends TreeFolder>(f: F, listed: Set<string>): string | null {
  if (f.special) return null;
  if (f.parent !== undefined && f.parent !== null) return listed.has(f.parent) && f.parent !== f.path ? f.parent : null;
  if (!f.delimiter) return null;
  let p = f.path;
  for (;;) {
    const i = p.lastIndexOf(f.delimiter);
    if (i <= 0) return null;
    p = p.slice(0, i);
    if (listed.has(p)) return p;
  }
}

/**
 * Depth-first rows: top-level folders keep the server's order (special folders first),
 * children are sorted by `label`. Descendants of collapsed folders are left out, except
 * on the way to `active`, so the open folder never disappears.
 */
export function folderTree<F extends TreeFolder>(
  folders: F[],
  collapsed: Set<string>,
  label: (f: F) => string = (f) => f.name,
  active?: string,
): TreeRow<F>[] {
  const listed = new Set(folders.map((f) => f.path));
  const children = new Map<string | null, F[]>();
  for (const f of folders) {
    const p = parentPath(f, listed);
    children.set(p, [...(children.get(p) ?? []), f]);
  }
  for (const [p, list] of children) if (p !== null) list.sort((a, b) => label(a).localeCompare(label(b)));

  const onActivePath = new Set<string>();
  const byPath = new Map(folders.map((f) => [f.path, f]));
  for (let p = active ? parentPath(byPath.get(active) ?? ({} as F), listed) : null, guard = 0; p && guard < 64; guard++) {
    onActivePath.add(p);
    p = parentPath(byPath.get(p)!, listed);
  }

  const rows: TreeRow<F>[] = [];
  const seen = new Set<string>();
  const subtree = (f: F): F[] =>
    (children.get(f.path) ?? []).flatMap((c) => {
      if (seen.has(c.path)) return [];
      seen.add(c.path);
      return [c, ...subtree(c)];
    });
  const walk = (parent: string | null, depth: number, list = children.get(parent) ?? []) => {
    for (const f of list) {
      if (seen.has(f.path)) continue; // guards against parent cycles from a confused server
      seen.add(f.path);
      const hasChildren = (children.get(f.path) ?? []).length > 0;
      const expanded = !collapsed.has(f.path) || onActivePath.has(f.path);
      const row: TreeRow<F> = { folder: f, depth, hasChildren, expanded, hidden: [] };
      rows.push(row);
      if (expanded) walk(f.path, depth + 1);
      else row.hidden = subtree(f);
    }
  };
  walk(null, 0);
  // Folders caught in a parent cycle are unreachable from the top; list them there rather
  // than letting mail disappear.
  for (const f of folders) if (!seen.has(f.path)) walk(null, 0, [f]);
  return rows;
}
