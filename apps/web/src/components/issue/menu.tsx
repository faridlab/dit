// The "…" menu: copy a reference, duplicate, delete — and the star.

import { Check, Copy, Hash, Link2, Maximize2, PanelRight, Star, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { useCreateIssue, useDeleteIssue, usePatchIssue, useSchema, useCanWrite } from "../../lib/queries";
import { type PeekHost, type Route, navigate, routeToHash, withPeek } from "../../lib/router";
import { isStarred, toggleStar } from "../../lib/starred";
import type { IssueDto } from "../../lib/types";
import type { MenuItem } from "../chrome";
import { useRefreshIssue } from "./hooks";

/** Copy to the clipboard and say so. When the clipboard is unavailable (an
 *  insecure origin, a denied permission) the text itself goes in the toast so
 *  it can still be picked up by hand. */
export async function copyText(text: string, label: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    toast(`${label} — ${text}`);
  } catch {
    toast(`${label}: ${text}`);
  }
}

/** Star or unstar, with the design's wording: a star is a private bookmark
 *  in this browser, never a file and never a commit. */
export function starWithToast(shortRef: string): void {
  const starred = toggleStar(shortRef);
  toast(starred ? "Starred (kept in this browser, never in git)" : "Unstarred");
}

/** The items behind the "…" button, shared by the panel and the page. */
export function useMoreMenu({
  issue,
  inPeek,
  route,
  from,
  onToggleSurface,
  onDeleted,
}: {
  issue: IssueDto;
  inPeek: boolean;
  /** The route the surface sits on — what "Copy link" points at. */
  route: Route;
  /** For the page: the list it came from, where a deletion returns to. */
  from: PeekHost;
  /** "Open as page" in the panel, "Show as panel" on the page. */
  onToggleSurface: () => void;
  onDeleted: () => void;
}): MenuItem[] {
  const schema = useSchema();
  const patch = usePatchIssue(issue.id);
  const create = useCreateIssue();
  const remove = useDeleteIssue();
  const refresh = useRefreshIssue(issue);
  const canWrite = useCanWrite();
  const starred = isStarred(issue.short_ref);
  const statuses = schema.data?.workflow.statuses ?? [];
  const doneStatus = statuses.find((each) => each.category === "done");
  const todoStatus = statuses.find((each) => each.category === "todo");
  const isDone = statuses.find((each) => each.id === issue.status)?.category === "done";
  const link = `${window.location.origin}${window.location.pathname}${routeToHash(withPeek(route, issue.short_ref))}`;
  const handle = issue.number !== null ? `#${issue.number}` : issue.short_ref;

  const items: MenuItem[] = [
    {
      label: "Copy short ref",
      icon: <Copy className="i" aria-hidden />,
      meta: issue.short_ref,
      run: () => void copyText(issue.short_ref, "Short ref copied"),
    },
    { label: "Copy link", icon: <Link2 className="i" aria-hidden />, run: () => void copyText(link, "Link copied") },
    {
      label: "Copy as markdown link",
      icon: <Hash className="i" aria-hidden />,
      run: () => void copyText(`[[${issue.short_ref}]] ${issue.title}`, "Wiki-link copied"),
    },
    { kind: "sep" },
    {
      label: inPeek ? "Open as page" : "Show as panel",
      icon: inPeek ? <Maximize2 className="i" aria-hidden /> : <PanelRight className="i" aria-hidden />,
      kbd: inPeek ? "⌘↵" : undefined,
      run: onToggleSurface,
    },
    {
      label: starred ? "Unstar" : "Star",
      icon: <Star className="i" aria-hidden />,
      run: () => starWithToast(issue.short_ref),
    },
    { kind: "sep" },
  ];

  // A viewer on a team server (ADR 0037) gets the reading half of the menu.
  if (!canWrite) {
    items.pop();
    return items;
  }
  items.splice(items.length - 1, 0, {
      label: "Duplicate",
      icon: <Copy className="i" aria-hidden />,
      disabled: create.isPending,
      run: () => {
        const first = statuses[0];
        create.mutate(
          {
            title: `${issue.title} (copy)`,
            type: issue.type,
            ...(issue.priority ? { priority: issue.priority } : {}),
            ...(first ? { status: first.id } : {}),
            assignees: [...issue.assignees],
            labels: [...issue.labels],
            ...(issue.estimate !== null ? { estimate: issue.estimate } : {}),
            body: issue.body,
          },
          {
            onSuccess: (created) => {
              toast(`Created ${created.number !== null ? `#${created.number}` : created.short_ref}`);
              if (inPeek) navigate(withPeek(route, created.short_ref));
              else navigate({ name: "issue", id: created.short_ref, from });
            },
          },
        );
      },
    });

  if (isDone ? todoStatus : doneStatus) {
    const target = isDone ? todoStatus : doneStatus;
    if (target) {
      items.push({
        label: isDone ? "Reopen" : "Mark done",
        icon: <Check className="i" aria-hidden />,
        run: () =>
          patch.mutate(
            { status: target.id },
            {
              onSuccess: () => {
                refresh();
                toast(`Committed · status → ${target.label}`);
              },
            },
          ),
      });
    }
  }

  items.push({
    label: "Delete issue…",
    icon: <Trash2 className="i" aria-hidden />,
    danger: true,
    confirm: "Click again to confirm delete",
    disabled: remove.isPending,
    run: () =>
      remove.mutate(issue.id, {
        onSuccess: () => {
          toast(`Deleted ${handle} · committed (git keeps the history)`);
          onDeleted();
        },
      }),
  });

  return items;
}
