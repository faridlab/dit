// The title and the always-on description editor.

import { toast } from "sonner";
import { cn } from "../../lib/cn";
import { relativeTime } from "../../lib/format";
import { usePatchIssue, useCanWrite } from "../../lib/queries";
import type { IssueDto } from "../../lib/types";
import { BodyEditor } from "../BodyEditor";
import { Markdown } from "../Markdown";
import { HeadingNote, SectionHeading, Sp } from "../chrome";
import { useRefreshIssue } from "./hooks";

/** The title, edited in place like the design's contenteditable heading:
 *  Enter commits, Escape abandons, blur commits when something changed. An
 *  empty title is refused — it is how the issue is read everywhere else. */
export function IssueTitle({ issue, as, className }: { issue: IssueDto; as: "h1" | "h2"; className?: string }) {
  const patch = usePatchIssue(issue.id);
  const refresh = useRefreshIssue(issue);
  // A viewer on a team server (ADR 0037) reads the title; it is not a field.
  const canWrite = useCanWrite();
  const Tag = as;
  const commit = (element: HTMLElement) => {
    const title = element.textContent?.trim() ?? "";
    if (title.length > 0 && title !== issue.title) {
      patch.mutate(
        { title },
        {
          onSuccess: () => {
            refresh();
            toast(`Committed · title → ${title}`);
          },
        },
      );
    } else {
      element.textContent = issue.title;
    }
  };
  return (
    <Tag
      // Remount when the server's title changes so a live refresh never
      // overwrites what someone is typing unless the title itself moved.
      key={issue.title}
      className={cn("ttl issue-title", className)}
      contentEditable={canWrite}
      suppressContentEditableWarning
      spellCheck={false}
      title={canWrite ? "Edit the title — Enter commits" : undefined}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          event.currentTarget.blur();
        }
        // The panel's Escape closes it; inside the title it should only
        // abandon the edit.
        if (event.key === "Escape") {
          event.stopPropagation();
          event.currentTarget.textContent = issue.title;
          event.currentTarget.blur();
        }
      }}
      onBlur={(event) => commit(event.currentTarget)}
    >
      {issue.title}
    </Tag>
  );
}

/** The description is the editor: always on, one commit per typing pause.
 *  The heading says where the bytes stand — saved when the buffer matches
 *  the repo, "editing" while it does not. */
export function DescriptionSection({ issue }: { issue: IssueDto }) {
  const refresh = useRefreshIssue(issue);
  const canWrite = useCanWrite();
  // A viewer reads the description as the server rendered it — no editor.
  if (!canWrite) {
    return (
      <div className="desc">
        <SectionHeading className="mb-2">Description</SectionHeading>
        <Markdown html={issue.body_html} className="md" baseDir={issue.dir} />
      </div>
    );
  }
  return (
    <div className="group/desc">
      <BodyEditor
        key={issue.id}
        issueId={issue.id}
        body={issue.body}
        attach={{ target: { issue: issue.short_ref }, baseDir: issue.dir }}
        onSaved={refresh}
        className="desc"
        editorClassName="md min-h-6 [&_.dit-rich]:px-0 [&_.dit-rich]:text-[13.5px] [&_.dit-rich]:leading-[1.6]"
        header={({ dirty, saving, mode, setMode }) => (
          <SectionHeading className="mb-2">
            Description
            <Sp />
            {/* Source mode is the escape hatch for bytes the rich editor
                cannot own; it stays out of the way until the section is
                hovered or focused. */}
            <span
              className="seg opacity-0 transition-opacity group-hover/desc:opacity-100 group-focus-within/desc:opacity-100"
              style={{ marginLeft: 0 }}
              role="group"
              aria-label="Editor mode"
            >
              <button type="button" className={cn(mode === "rich" && "on")} onClick={() => setMode("rich")}>
                Rich
              </button>
              <button type="button" className={cn(mode === "source" && "on")} onClick={() => setMode("source")}>
                Source
              </button>
            </span>
            <HeadingNote>
              {saving
                ? "committing…"
                : dirty
                  ? "editing · commits after a pause"
                  : `saved · ${relativeTime(issue.updated)}`}
            </HeadingNote>
          </SectionHeading>
        )}
      />
    </div>
  );
}
