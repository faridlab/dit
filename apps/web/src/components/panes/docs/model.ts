// The Docs explorer's tree, built in the browser from the flat page
// listing: folders, the flattened rows, and the folds and hand-made
// folders this browser remembers.

import type { DocEntryDto } from "../../../lib/types";
import { scopedKey } from "../../../lib/workspace";

export const DOC_ROOTS = ["docs", "notes", "epics", "changelogs"] as const;

export const FILE_DRAG_PREFIX = "file:";

export const DIR_DROP_PREFIX = "dir:";

export const EXPANDED_KEY = scopedKey("dit.docs.expanded");

export const FOLDERS_KEY = scopedKey("dit.docs.folders");

export const EMPTY_FOLDER_NOTE =
  "Git cannot hold an empty directory: the folder lives in this browser until a page is created inside it.";

export function nameOf(path: string): string {
  return path.split("/").pop() ?? path;
}

export function parentOf(path: string): string {
  return path.split("/").slice(0, -1).join("/");
}

/** The first heading a fresh page gets: its file name as a title. */
export function titleFor(path: string): string {
  const name = nameOf(path).replace(/\.md$/, "").replace(/[-_]+/g, " ");
  return name.charAt(0).toUpperCase() + name.slice(1);
}

export function loadStringSet(key: string, fallback: readonly string[]): Set<string> {
  try {
    const raw = window.localStorage.getItem(key);
    const parsed: unknown = raw === null ? null : JSON.parse(raw);
    if (Array.isArray(parsed) && parsed.every((v) => typeof v === "string")) {
      return new Set(parsed as string[]);
    }
  } catch {
    // Fall through to the default.
  }
  return new Set(fallback);
}

export function persistStringSet(key: string, value: ReadonlySet<string>) {
  try {
    window.localStorage.setItem(key, JSON.stringify([...value]));
  } catch {
    // A blocked or full localStorage only loses the remembered state.
  }
}

export interface TreeRow {
  depth: number;
  path: string;
  label: string;
  folder: boolean;
  root: boolean;
  /** A hand-made folder with no page under it yet — client-only. */
  empty: boolean;
}

/** Every folder that exists: the roots, each intermediate segment of a
 *  page's path, and the hand-made ones. */
export function allFolders(
  entries: DocEntryDto[],
  explicit: ReadonlySet<string>,
): Set<string> {
  const folders = new Set<string>(DOC_ROOTS);
  for (const entry of entries) {
    const parts = entry.path.split("/");
    for (let k = 1; k < parts.length; k++)
      folders.add(parts.slice(0, k).join("/"));
  }
  for (const folder of explicit) {
    if (!DOC_ROOTS.some((root) => folder.startsWith(`${root}/`))) continue;
    const parts = folder.split("/");
    for (let k = 1; k <= parts.length; k++)
      folders.add(parts.slice(0, k).join("/"));
  }
  return folders;
}

/** The visible rows, top to bottom: folders first at each level (sorted),
 *  then pages, descending only into folders that are not folded. */
export function flattenTree(
  entries: DocEntryDto[],
  folders: ReadonlySet<string>,
  expanded: ReadonlySet<string>,
): TreeRow[] {
  const rows: TreeRow[] = [];
  const directChild = (candidate: string, dir: string) =>
    candidate.startsWith(`${dir}/`) &&
    !candidate.slice(dir.length + 1).includes("/");
  const walk = (dir: string, depth: number) => {
    const subs = [...folders]
      .filter((folder) => directChild(folder, dir))
      .sort();
    const files = entries
      .filter((entry) => directChild(entry.path, dir))
      .sort((a, b) => a.path.localeCompare(b.path));
    for (const sub of subs) {
      rows.push({
        depth,
        path: sub,
        label: nameOf(sub),
        folder: true,
        root: false,
        empty: !entries.some((entry) => entry.path.startsWith(`${sub}/`)),
      });
      if (expanded.has(sub)) walk(sub, depth + 1);
    }
    for (const file of files) {
      rows.push({
        depth,
        path: file.path,
        label: nameOf(file.path),
        folder: false,
        root: false,
        empty: false,
      });
    }
  };
  for (const root of DOC_ROOTS) {
    rows.push({
      depth: 0,
      path: root,
      label: root,
      folder: true,
      root: true,
      empty: false,
    });
    if (expanded.has(root)) walk(root, 1);
  }
  return rows;
}
