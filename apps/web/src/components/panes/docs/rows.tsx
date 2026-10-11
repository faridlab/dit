// The Docs explorer's rows: a folder, a page, renaming in place, and the
// right-click and "…" menus.

import {
  type ButtonHTMLAttributes,
  type CSSProperties,
  type ReactNode,
  type Ref,
  type RefCallback,
  useState,
} from "react";
import { useDraggable, useDroppable } from "@dnd-kit/core";
import { ChevronDown, ChevronRight, FileText, Folder } from "lucide-react";
import { toast } from "sonner";
import { cn } from "../../../lib/cn";
import { ContextMenuFor, MenuButton, type MenuItem } from "../../chrome";
import { DIR_DROP_PREFIX, FILE_DRAG_PREFIX, type TreeRow } from "./model";

export async function copyText(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast(label);
  } catch {
    // Clipboard access needs a secure context; the toast still shows the
    // value so it can be copied by hand.
    toast(`${label}: ${text}`);
  }
}

function depthStyle(depth: number): CSSProperties {
  return { "--d": depth } as CSSProperties;
}

/** The rows are wrapped by Radix `asChild` triggers (context menu, follow-up
 *  menu), which clone their ref and handlers onto the child. A row therefore
 *  forwards everything it does not use to its `<button>`, and merges the
 *  trigger's ref with dnd-kit's. */
type RowButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  ref?: Ref<HTMLButtonElement>;
};

function mergeRefs<T>(...refs: Array<Ref<T> | undefined>): RefCallback<T> {
  return (node) => {
    for (const ref of refs) {
      if (typeof ref === "function") ref(node);
      else if (ref) ref.current = node;
    }
  };
}

/** An inline text entry that commits on Enter, cancels on Escape or blur —
 *  the one interaction every rename row shares. */
export function RenameRow({
  row,
  onCommit,
  onCancel,
}: {
  row: TreeRow;
  onCommit: (value: string) => void;
  onCancel: () => void;
}) {
  const [value, setValue] = useState(
    row.folder ? row.label : row.label.replace(/\.md$/, ""),
  );
  return (
    <div className="row" style={depthStyle(row.depth)}>
      {row.folder ? (
        <Folder className="i" aria-hidden />
      ) : (
        <FileText className="i" aria-hidden />
      )}
      <input
        autoFocus
        value={value}
        placeholder={row.folder ? "folder-name" : "page-name"}
        aria-label={`Rename ${row.path}`}
        onChange={(event) => setValue(event.target.value)}
        onFocus={(event) => event.target.select()}
        onBlur={() => onCancel()}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            onCommit(value);
          } else if (event.key === "Escape") {
            event.preventDefault();
            onCancel();
          }
        }}
      />
    </div>
  );
}

/** A second menu opened from a context-menu item ("New page here", "Move
 *  to…") anchors to the row it came from. A row has either its context
 *  menu or its follow-up menu attached — both wrap the same element. */
export function RowMenus({
  items,
  followUp,
  onFollowUpClose,
  children,
}: {
  items: MenuItem[];
  followUp: MenuItem[] | null;
  onFollowUpClose: () => void;
  children: ReactNode;
}) {
  if (followUp !== null) {
    return (
      <MenuButton
        items={followUp}
        open
        onOpenChange={(open) => {
          if (!open) onFollowUpClose();
        }}
      >
        {children}
      </MenuButton>
    );
  }
  return <ContextMenuFor items={items}>{children}</ContextMenuFor>;
}

export function FolderRow({
  row,
  expanded,
  selected,
  onFold,
  onRename,
  onDelete,
  ref,
  className,
  onClick,
  onKeyDown,
  ...rest
}: {
  row: TreeRow;
  expanded: boolean;
  selected: boolean;
  /** Click: select the folder as the filing target and fold/unfold it. */
  onFold: (path: string) => void;
  onRename: (path: string) => void;
  onDelete: (path: string) => void;
} & RowButtonProps) {
  const { setNodeRef, isOver } = useDroppable({
    id: `${DIR_DROP_PREFIX}${row.path}`,
  });
  return (
    <button
      type="button"
      {...rest}
      ref={mergeRefs(setNodeRef, ref)}
      className={cn("row fold", (selected || isOver) && "selfold", className)}
      style={depthStyle(row.depth)}
      title={row.path}
      onClick={(event) => {
        onClick?.(event);
        onFold(row.path);
      }}
      onKeyDown={(event) => {
        onKeyDown?.(event);
        if (event.key === "F2" && !row.root) {
          event.preventDefault();
          onRename(row.path);
        } else if (event.key === "Delete" && row.empty) {
          event.preventDefault();
          onDelete(row.path);
        }
      }}
    >
      {expanded ? (
        <ChevronDown className="i" aria-hidden />
      ) : (
        <ChevronRight className="i" aria-hidden />
      )}
      <Folder className="i" aria-hidden />
      <span className="lbl">{row.label}</span>
      {row.empty && !row.root ? (
        <span className="cnt" title="client-only until a page lives here">
          empty
        </span>
      ) : null}
    </button>
  );
}

export function FileRow({
  row,
  active,
  dirty,
  onActivate,
  onOpen,
  onRename,
  onDelete,
  ref,
  className,
  onClick,
  onPointerDown,
  onKeyDown,
  fixed = false,
  ...rest
}: {
  row: TreeRow;
  active: boolean;
  /** The open tab's buffer differs from the saved body — the same dot the
   *  tab shows, visible from the tree before you switch. */
  dirty: boolean;
  onActivate: (path: string) => void;
  onOpen: (path: string) => void;
  onRename: (path: string) => void;
  onDelete: (path: string) => void;
  /** A page that cannot be moved by dragging — a team server's viewer's. */
  fixed?: boolean;
} & RowButtonProps) {
  const { attributes, listeners, setNodeRef, isDragging } = useDraggable({
    id: `${FILE_DRAG_PREFIX}${row.path}`,
    disabled: fixed,
  });
  return (
    <button
      type="button"
      {...rest}
      {...attributes}
      ref={mergeRefs(setNodeRef, ref)}
      onPointerDown={(event) => {
        onPointerDown?.(event);
        listeners?.onPointerDown?.(event);
      }}
      className={cn(
        "row file",
        active && "on",
        isDragging && "opacity-30",
        className,
      )}
      style={depthStyle(row.depth)}
      title={row.path}
      onClick={(event) => {
        onClick?.(event);
        onActivate(row.path);
      }}
      onDoubleClick={() => onOpen(row.path)}
      onKeyDown={(event) => {
        onKeyDown?.(event);
        if (event.key === "F2") {
          event.preventDefault();
          onRename(row.path);
        } else if (event.key === "Delete") {
          event.preventDefault();
          onDelete(row.path);
        }
      }}
    >
      <FileText className="i" aria-hidden />
      <span className="lbl">{row.label}</span>
      {dirty ? (
        <span
          className="dot"
          title="buffer ahead of the committed body — autosaves after a pause"
        />
      ) : null}
    </button>
  );
}
