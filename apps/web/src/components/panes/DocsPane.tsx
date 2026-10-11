// The Docs sidebar section: a VS Code-style file explorer over the doc roots
// (ADR 0010). The tree is built client-side from the flat page listing —
// folders exist because pages live under them, plus hand-made folders
// (git has no empty directories, so those live in this browser until a
// page moves in). Clicking a folder selects it and folds it: the new-page
// and new-folder buttons in the heading target the selection. Every other
// action lives in the right-click menu — rename in place, move to another
// folder, delete with a second confirming click — and dragging a page onto
// a folder moves it through one commit.
//
// The markup follows the approved workbench design: a PaneSection heading
// with three small buttons, then `.sb-body.tree` of `.row` buttons indented
// through the `--d` custom property, and a hint paragraph at the bottom.

import { useEffect, useMemo, useState } from "react";
import { DndContext, type DragEndEvent, PointerSensor, useSensor, useSensors } from "@dnd-kit/core";
import {
  ChevronsUpDown,
  Copy,
  FilePlus2,
  FileText,
  Folder,
  Pencil,
  Plus,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { useCanWrite, useDeleteDoc, useDocs, useMoveDoc, usePutDoc } from "../../lib/queries";
import { pathSegment } from "../../lib/slug";
import { DocTemplateDialog } from "../DocTemplateDialog";
import { PaneSection } from "../PaneSection";
import { MenuButton, type MenuItem } from "../chrome";
import { ErrorBox, Loading } from "../states";
import {
  DIR_DROP_PREFIX,
  DOC_ROOTS,
  EMPTY_FOLDER_NOTE,
  EXPANDED_KEY,
  FILE_DRAG_PREFIX,
  FOLDERS_KEY,
  type TreeRow,
  allFolders,
  flattenTree,
  loadStringSet,
  nameOf,
  parentOf,
  persistStringSet,
  titleFor,
} from "./docs/model";
import { FileRow, FolderRow, RenameRow, RowMenus, copyText } from "./docs/rows";

export function DocsPane({
  p,
  onSelect,
  onOpen,
  onMoved,
  onDeleted,
  isDirty,
}: {
  p: string | null;
  /** Single click — the view opens this as a preview tab. */
  onSelect: (path: string) => void;
  /** Double click — the view pins this as a permanent tab. */
  onOpen: (path: string) => void;
  /** A drag/rename landed: the view retargets the page's tab and draft. */
  onMoved: (from: string, to: string) => void;
  /** A page was deleted here: the view closes its tab and picks a
   *  neighbor. */
  onDeleted: (path: string) => void;
  /** Marks pages whose open buffer is ahead of what was committed. */
  isDirty: (path: string) => boolean;
}) {
  const docs = useDocs();
  const put = usePutDoc();
  const move = useMoveDoc();
  const remove = useDeleteDoc();
  // A viewer on a team server (ADR 0037) browses and reads; nothing here
  // makes, moves, renames or deletes a page for them.
  const canWrite = useCanWrite();

  const [expanded, setExpanded] = useState<Set<string>>(() =>
    loadStringSet(EXPANDED_KEY, DOC_ROOTS),
  );
  const [explicitFolders, setExplicitFolders] = useState<Set<string>>(() =>
    loadStringSet(FOLDERS_KEY, []),
  );
  // The folder the heading buttons file into. Clicking a folder selects it;
  // clicking a page clears the selection, and "docs" is the fallback.
  const [selectedDir, setSelectedDir] = useState<string | null>("docs");
  /** The "New page from a template" dialog (ADR 0031). */
  const [templateOpen, setTemplateOpen] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [followUp, setFollowUp] = useState<{
    path: string;
    items: MenuItem[];
  } | null>(null);

  useEffect(() => persistStringSet(EXPANDED_KEY, expanded), [expanded]);
  useEffect(
    () => persistStringSet(FOLDERS_KEY, explicitFolders),
    [explicitFolders],
  );

  // Four pixels of movement before a drag starts, so plain clicks still
  // open the page — same threshold the board uses.
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
  );

  const entries = docs.data ?? [];
  const folders = useMemo(
    () => allFolders(entries, explicitFolders),
    [entries, explicitFolders],
  );
  const rows = useMemo(
    () => flattenTree(entries, folders, expanded),
    [entries, folders, expanded],
  );
  // A folder can vanish while selected (its last page moved away, or it
  // was deleted); the buttons always need a real target.
  const targetDir =
    selectedDir !== null && folders.has(selectedDir) ? selectedDir : "docs";
  const anyFolded = [...folders].some((folder) => !expanded.has(folder));

  const selectFolder = (path: string) => {
    setSelectedDir(path);
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const reveal = (path: string) =>
    setExpanded((prev) => (prev.has(path) ? prev : new Set(prev).add(path)));

  // One button, both directions: anything folded opens the whole tree;
  // otherwise every folder folds, roots included, leaving one row per root.
  const toggleFoldAll = () => {
    setExpanded(anyFolded ? new Set(folders) : new Set());
  };

  const createDoc = (dir: string, name: string) => {
    const base = pathSegment(name) || "untitled";
    let path = `${dir}/${base}.md`;
    let k = 2;
    while (entries.some((entry) => entry.path === path))
      path = `${dir}/${base}-${k++}.md`;
    put.mutate(
      { path, body: `# ${titleFor(path)}\n\n` },
      {
        onSuccess: (saved) => {
          toast(`Created ${saved.path} · committed`);
          reveal(dir);
          onSelect(saved.path);
        },
      },
    );
  };

  const createFolder = (dir: string, name: string) => {
    const slug = pathSegment(name);
    if (slug.length === 0) return;
    const path = `${dir}/${slug}`;
    if (folders.has(path)) {
      toast(`A folder named ${slug} already exists there`);
      return;
    }
    // A hand-made folder exists only here until a page lives under it —
    // git has no empty directories to commit.
    setExplicitFolders((prev) => new Set(prev).add(path));
    setSelectedDir(path);
    reveal(dir);
    reveal(path);
    toast(`Folder ${path} (client-only until it has a page)`);
  };

  const deleteEmptyFolder = (path: string) => {
    // Hand-made subfolders go with their parent; nothing under it is a page.
    setExplicitFolders(
      (prev) =>
        new Set(
          [...prev].filter(
            (folder) => folder !== path && !folder.startsWith(`${path}/`),
          ),
        ),
    );
    // Filing into a folder that no longer exists would silently pick the
    // wrong parent — climb to the closest surviving ancestor.
    if (
      selectedDir !== null &&
      (selectedDir === path || selectedDir.startsWith(`${path}/`))
    ) {
      setSelectedDir(parentOf(path) || "docs");
    }
  };

  const moveDoc = (from: string, to: string) => {
    if (from === to) return;
    if (entries.some((entry) => entry.path === to)) {
      toast("A page with that name already exists (409 Conflict)");
      return;
    }
    move.mutate(
      { from, to },
      {
        onSuccess: () => {
          toast(`Moved · git records R100 ${nameOf(from)} → ${nameOf(to)}`);
          onMoved(from, to);
        },
      },
    );
  };

  const renamePage = (from: string, name: string) => {
    const slug = pathSegment(name);
    if (slug.length === 0) return;
    moveDoc(from, `${parentOf(from)}/${slug}.md`);
  };

  // Renaming a folder is a move of every page under it — one commit each,
  // the only shape the write path has. Hand-made folders just change name.
  const renameFolder = async (from: string, name: string) => {
    const slug = pathSegment(name);
    if (slug.length === 0) return;
    const to = `${parentOf(from)}/${slug}`;
    if (to === from) return;
    if (folders.has(to)) {
      toast(`A folder named ${slug} already exists there`);
      return;
    }
    const pages = entries.filter((entry) => entry.path.startsWith(`${from}/`));
    for (const page of pages) {
      const target = `${to}${page.path.slice(from.length)}`;
      try {
        await move.mutateAsync({ from: page.path, to: target });
        onMoved(page.path, target);
      } catch {
        // The hook already surfaced the server's message; stop so the
        // folder is not left half-moved without anyone noticing.
        return;
      }
    }
    setExplicitFolders((prev) => {
      const next = new Set(
        [...prev].filter(
          (folder) => folder !== from && !folder.startsWith(`${from}/`),
        ),
      );
      next.add(to);
      return next;
    });
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.delete(from)) next.add(to);
      return next;
    });
    if (selectedDir === from) setSelectedDir(to);
    toast(
      pages.length > 0
        ? `Moved ${pages.length} page${pages.length === 1 ? "" : "s"} to ${to}/`
        : `Folder renamed to ${to}`,
    );
  };

  const deletePage = (path: string) => {
    remove.mutate(path, {
      onSuccess: () => {
        toast(`Deleted ${path} · committed`);
        onDeleted(path);
      },
    });
  };

  const onDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over) return;
    const from = String(active.id);
    const dir = String(over.id);
    if (!from.startsWith(FILE_DRAG_PREFIX) || !dir.startsWith(DIR_DROP_PREFIX))
      return;
    const path = from.slice(FILE_DRAG_PREFIX.length);
    const targetDir = dir.slice(DIR_DROP_PREFIX.length);
    moveDoc(path, `${targetDir}/${nameOf(path)}`);
  };

  // -- menus ------------------------------------------------------------------

  const newPageItems = (dir: string): MenuItem[] => [
    { kind: "head", label: `New page in ${dir}/` },
    {
      kind: "input",
      placeholder: "page-name",
      button: "Create",
      run: (value) => createDoc(dir, value),
    },
    { kind: "sep" },
    {
      label: "From a template…",
      icon: <FilePlus2 className="i" aria-hidden />,
      meta: "PRD, FSD, flow…",
      run: () => setTemplateOpen(true),
    },
  ];

  /** A page made from a template lands in its stage folder: unfold the way
   *  to it and open it. */
  const openMade = (path: string) => {
    toast(`Created ${path} · committed`);
    const parts = parentOf(path).split("/");
    setExpanded((prev) => {
      const next = new Set(prev);
      parts.forEach((_, i) => next.add(parts.slice(0, i + 1).join("/")));
      return next;
    });
    onOpen(path);
  };

  const newFolderItems = (dir: string): MenuItem[] => [
    { kind: "head", label: `New folder in ${dir}/` },
    { kind: "text", node: EMPTY_FOLDER_NOTE },
    {
      kind: "input",
      placeholder: "folder-name",
      button: "Create",
      run: (value) => createFolder(dir, value),
    },
  ];

  const moveToItems = (path: string): MenuItem[] => [
    { kind: "head", label: "Move to folder" },
    ...[...folders].sort().map((folder) => ({
      label: `${folder}/`,
      icon: <Folder className="i" aria-hidden />,
      disabled: folder === parentOf(path),
      run: () => moveDoc(path, `${folder}/${nameOf(path)}`),
    })),
  ];

  const deletePageItem = (path: string): MenuItem => ({
    label: "Delete page…",
    icon: <Trash2 className="i" aria-hidden />,
    danger: true,
    confirm: "Click again to confirm",
    run: () => deletePage(path),
  });

  const rowItems = (row: TreeRow): MenuItem[] => {
    const items: MenuItem[] = [{ kind: "head", label: row.path }];
    if (!canWrite) {
      if (!row.folder) {
        items.push({
          label: "Open in a pinned tab",
          icon: <FileText className="i" aria-hidden />,
          run: () => onOpen(row.path),
        });
      }
      items.push({
        label: "Copy path",
        icon: <Copy className="i" aria-hidden />,
        run: () => void copyText(row.path, "Path copied"),
      });
      return items;
    }
    if (row.folder) {
      items.push(
        {
          label: "New page here",
          icon: <Plus className="i" aria-hidden />,
          run: () =>
            setFollowUp({ path: row.path, items: newPageItems(row.path) }),
        },
        {
          label: "New folder here",
          icon: <Folder className="i" aria-hidden />,
          run: () =>
            setFollowUp({ path: row.path, items: newFolderItems(row.path) }),
        },
      );
    } else {
      items.push({
        label: "Open in a pinned tab",
        icon: <FileText className="i" aria-hidden />,
        run: () => onOpen(row.path),
      });
    }
    items.push({
      label: "Copy path",
      icon: <Copy className="i" aria-hidden />,
      run: () => void copyText(row.path, "Path copied"),
    });
    // The four roots are fixtures of the schema, not names anyone chose.
    if (!row.root) {
      items.push({
        label: "Rename",
        icon: <Pencil className="i" aria-hidden />,
        kbd: "F2",
        run: () => setRenaming(row.path),
      });
    }
    if (row.folder) {
      if (row.empty && !row.root) {
        items.push(
          { kind: "sep" },
          {
            label: "Delete empty folder",
            icon: <Trash2 className="i" aria-hidden />,
            danger: true,
            run: () => deleteEmptyFolder(row.path),
          },
        );
      }
    } else {
      items.push(
        {
          label: "Move to…",
          icon: <Folder className="i" aria-hidden />,
          run: () =>
            setFollowUp({ path: row.path, items: moveToItems(row.path) }),
        },
        { kind: "sep" },
        deletePageItem(row.path),
      );
    }
    return items;
  };

  const renderRow = (row: TreeRow) => {
    if (renaming === row.path) {
      return (
        <RenameRow
          key={`rename:${row.path}`}
          row={row}
          onCancel={() => setRenaming(null)}
          onCommit={(value) => {
            setRenaming(null);
            if (row.folder) void renameFolder(row.path, value);
            else renamePage(row.path, value);
          }}
        />
      );
    }
    return (
      <RowMenus
        key={row.path}
        items={rowItems(row)}
        followUp={followUp?.path === row.path ? followUp.items : null}
        onFollowUpClose={() => setFollowUp(null)}
      >
        {row.folder ? (
          <FolderRow
            row={row}
            expanded={expanded.has(row.path)}
            selected={selectedDir === row.path}
            onFold={selectFolder}
            onRename={canWrite ? setRenaming : () => undefined}
            onDelete={canWrite ? deleteEmptyFolder : () => undefined}
          />
        ) : (
          <FileRow
            row={row}
            active={row.path === p}
            dirty={isDirty(row.path)}
            onActivate={(path) => {
              setSelectedDir(null);
              onSelect(path);
            }}
            onOpen={onOpen}
            fixed={!canWrite}
            onRename={canWrite ? setRenaming : () => undefined}
            // The Delete key asks the same way the menu does: a second click.
            onDelete={(path) => {
              if (!canWrite) return;
              setFollowUp({
                path,
                items: [{ kind: "head", label: path }, deletePageItem(path)],
              });
            }}
          />
        )}
      </RowMenus>
    );
  };

  return (
    <PaneSection
      id="docs.pages"
      title="Pages"
      fill
      actions={
        <>
        {canWrite ? (
          <>
            <MenuButton items={newPageItems(targetDir)} align="end">
              <button type="button" title={`New page in ${targetDir}/`}>
                <Plus className="i" aria-hidden />
              </button>
            </MenuButton>
            <MenuButton items={newFolderItems(targetDir)} align="end">
              <button type="button" title={`New folder in ${targetDir}/`}>
                <Folder className="i" aria-hidden />
              </button>
            </MenuButton>
          </>
        ) : null}
        <button
          type="button"
          title={anyFolded ? "Expand all" : "Collapse all"}
          onClick={toggleFoldAll}
        >
          <ChevronsUpDown className="i" aria-hidden />
        </button>
        </>
      }
    >

      <DocTemplateDialog open={templateOpen} onOpenChange={setTemplateOpen} onMade={openMade} />
      <div
        className="sb-body tree"
        onDoubleClick={(event) => {
          // Blank space — not a row — starts a page in the selected folder,
          // the way an empty explorer offers itself.
          if (event.target instanceof Element && event.target.closest(".row"))
            return;
          if (!canWrite) return;
          createDoc(targetDir, "untitled");
        }}
      >
        {docs.isPending ? (
          <Loading label="Loading pages…" className="p-2" />
        ) : docs.isError ? (
          <ErrorBox
            error={docs.error}
            onRetry={() => void docs.refetch()}
            title="Could not list pages"
          />
        ) : (
          <DndContext sensors={sensors} onDragEnd={onDragEnd}>
            {rows.map(renderRow)}
          </DndContext>
        )}
        <p
          className="empty"
          style={{
            padding: "12px 10px 0",
            fontSize: 11.5,
            color: "var(--faint)",
          }}
        >
          Right-click a row for rename, delete, new page. Click a folder to
          select it and fold it. Double-click blank space for a new page.
        </p>
      </div>
    </PaneSection>
  );
}
