// The activity stream: comments threaded with field changes, filtered,
// and the composer that adds to it.

import { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";
import { MessageSquare, Reply, X } from "lucide-react";
import { toast } from "sonner";
import { mergeActivity } from "../../lib/activity";
import { cn } from "../../lib/cn";
import { fullTimestamp, relativeTime, resolveIdValue } from "../../lib/format";
import { useAddComment, useComments, useSchema, useCanWrite } from "../../lib/queries";
import type { FieldEventDto, IssueDto, Priority, StatusDto } from "../../lib/types";
import { Markdown } from "../Markdown";
import { Avatar, PriorityDot, StatusPill } from "../badges";
import { Btn, SectionHeading, Sp } from "../chrome";
import { useIssuePool, useRefreshIssue } from "./hooks";

// The comment box is the same editor as the description (a lazy chunk), so
// a comment can hold lines, lists, to-dos and code without knowing markdown.
const RichEditor = lazy(() => import("../../editor/RichEditor"));

/** Fields the server writes on every commit; showing them as "changes" would
 *  drown the ones a person made. */
const NOISE_FIELDS = new Set(["updated", "number", "created"]);

function isNoise(event: FieldEventDto): boolean {
  if (NOISE_FIELDS.has(event.field)) return true;
  return event.field === "reporter" && event.old_value === null;
}

export type ActivityFilter = "all" | "comments" | "changes";

const FILTERS: Array<{ value: ActivityFilter; label: string }> = [
  { value: "all", label: "All" },
  { value: "comments", label: "Comments" },
  { value: "changes", label: "Changes" },
];

/** A field value in the stream: status as its pill, priority as dot + P1,
 *  nothing as a quiet dash, everything else mono. */
function ChangeValue({
  field,
  value,
  statuses,
  titleOf,
}: {
  field: string;
  value: string | null;
  statuses: StatusDto[];
  /** Resolves an issue id to its title, for `epic` and `blocked_by`. */
  titleOf?: (id: string) => string | undefined;
}) {
  if (value === null || value.length === 0 || value === "—" || value === "null") {
    return <span style={{ color: "var(--faint)" }}>—</span>;
  }
  if (field === "status") {
    const status = statuses.find((each) => each.id === value);
    return status ? <StatusPill status={status} /> : <StatusPill label={value} />;
  }
  if (field === "priority" && /^p\d$/.test(value)) {
    return (
      <>
        <PriorityDot priority={value as Priority} /> {value.toUpperCase()}
      </>
    );
  }
  return <span className="mono">{titleOf ? resolveIdValue(field, value, titleOf) : value}</span>;
}

/** Comments and field changes as one stream — what happened to this issue,
 *  newest first, down to the line that says it was created. Both come out of
 *  git; neither is stored as an activity log (invariant 5). The segment is owned by the surface so the
 *  blame menus and the page's History rail can switch it. */
export function IssueActivity({
  issue,
  history,
  filter,
  onFilterChange,
  highlight,
}: {
  issue: IssueDto;
  history: FieldEventDto[];
  filter: ActivityFilter;
  onFilterChange: (filter: ActivityFilter) => void;
  /** Scroll the change with this seq into view and flash it. The nonce
   *  makes clicking the same row twice work twice. */
  highlight: { seq: number; nonce: number } | null;
}) {
  const comments = useComments(issue.id);
  const add = useAddComment(issue.id);
  // A viewer on a team server (ADR 0037) reads the thread; no composer, no reply.
  const canWrite = useCanWrite();
  const refresh = useRefreshIssue(issue);
  const schema = useSchema();
  const statuses = schema.data?.workflow.statuses ?? [];
  // An `epic` change records an issue id; the pool turns it into the title.
  const pool = useIssuePool();
  const titleOf = (id: string) => pool.find((candidate) => candidate.id === id)?.title;
  const [draft, setDraft] = useState("");
  const listRef = useRef<HTMLDivElement>(null);

  const entries = useMemo(() => mergeActivity(history, comments.data ?? []), [history, comments.data]);

  // Who wrote each comment, for the "replied to AUTHOR" line a thread shows.
  const authorOf = useMemo(() => {
    const byId = new Map<string, string>();
    for (const comment of comments.data ?? []) byId.set(comment.id, comment.author);
    return (id: string): string | null => byId.get(id) ?? null;
  }, [comments.data]);
  // Which comment the composer is answering, if any.
  const [replyingTo, setReplyingTo] = useState<{ id: string; author: string } | null>(null);

  type Shown =
    | {
        kind: "cm";
        id: string;
        author: string;
        ts: string;
        html: string;
        replyTo: string | null;
      }
    | { kind: "chg"; seq: number; author: string; ts: string; event: FieldEventDto };
  // Newest first: the panel is opened to see what just happened, so the
  // stream runs backwards from now down to the issue's creation, which is
  // the last line. The merge itself is untouched — this walks it in reverse
  // rather than re-sorting, so field events keep their `seq` order
  // (invariant 9). Within one commit the events stay as given: they happened
  // in one act and share one timestamp, so reversing them says nothing true.
  const shown: Shown[] = [];
  for (let i = entries.length - 1; i >= 0; i -= 1) {
    const entry = entries[i];
    if (entry === undefined) continue;
    if (entry.kind === "comment") {
      if (filter !== "changes") {
        shown.push({
          kind: "cm",
          id: entry.id,
          author: entry.author,
          ts: entry.ts,
          html: entry.bodyHtml,
          replyTo: entry.replyTo,
        });
      }
      continue;
    }
    // The birth of the issue is the last line of the stream, not a burst
    // of "changed" rows.
    if (entry.creation || filter === "comments") continue;
    for (const event of entry.events) {
      if (isNoise(event)) continue;
      shown.push({ kind: "chg", seq: event.seq, author: entry.author, ts: event.ts, event });
    }
  }

  useEffect(() => {
    if (!highlight || !listRef.current) return;
    const target = listRef.current.querySelector<HTMLElement>(`[data-seq="${highlight.seq}"]`);
    if (!target) return;
    target.scrollIntoView({ behavior: "smooth", block: "center" });
    target.animate([{ background: "var(--active)" }, { background: "transparent" }], { duration: 1200 });
  }, [highlight]);

  // A comment is a discrete message in git history, so the composer sends
  // when the writer says so — the button or ⌘↵ — never on a typing pause.
  // A reply rides `reply_to` (§4.4) and lands in the same thread.
  // Serializes what the comment editor shows right now; the Comment button
  // must not send a draft that is missing the last few keystrokes.
  const flushDraft = useRef<(() => Promise<string | null>) | null>(null);
  const sendLatest = () => {
    void (async () => {
      const latest = (await flushDraft.current?.()) ?? null;
      send(latest ?? undefined);
    })();
  };

  const send = (markdown?: string) => {
    const body = (markdown ?? draft).trim();
    if (body.length === 0) {
      toast("Write something first");
      return;
    }
    if (add.isPending) return;
    add.mutate(
      { body, replyTo: replyingTo?.id ?? null },
      {
        onSuccess: () => {
          setDraft("");
          setReplyingTo(null);
          refresh();
          toast(replyingTo ? "Reply committed" : "Comment committed");
        },
      },
    );
  };

  return (
    <div>
      <div className="act-h">
        <SectionHeading>Activity</SectionHeading>
        <div className="seg" role="group" aria-label="Filter activity">
          {FILTERS.map((option) => (
            <button
              key={option.value}
              type="button"
              className={cn("actf", filter === option.value && "on")}
              aria-pressed={filter === option.value}
              onClick={() => onFilterChange(option.value)}
            >
              {option.label}
            </button>
          ))}
        </div>
      </div>
      <div className="tl" ref={listRef}>
        {shown.map((entry) =>
          entry.kind === "cm" ? (
            <div className={cn("ev", entry.replyTo && "reply")} key={entry.id}>
              <Avatar name={entry.author} />
              <div>
                <div className="who">
                  <b>{entry.author}</b>{" "}
                  {entry.replyTo ? (
                    <>
                      replied to <b>{authorOf(entry.replyTo) ?? "a comment"}</b>
                    </>
                  ) : (
                    "commented"
                  )}
                  <span className="ts" title={fullTimestamp(entry.ts)}>
                    {relativeTime(entry.ts)}
                  </span>
                </div>
                <div className="cm">
                  <Markdown html={entry.html} className="md" baseDir={`${issue.dir}/comments`} />
                </div>
                {canWrite ? <button
                  type="button"
                  className="replyBtn"
                  onClick={() =>
                    setReplyingTo({ id: entry.id, author: entry.author })
                  }
                  title="Answer in this thread"
                >
                  <Reply className="i" aria-hidden /> Reply
                </button> : null}
              </div>
            </div>
          ) : (
            <div className="ev sys" key={`chg-${entry.seq}`} data-seq={entry.seq}>
              <span className="dotc">
                <i />
              </span>
              <div>
                <div className="who">
                  <b>{entry.author}</b> changed {entry.event.field}
                  <span className="ts" title={`${fullTimestamp(entry.ts)}\ncommit ${entry.event.commit_sha}`}>
                    {relativeTime(entry.ts)}
                  </span>
                </div>
                <div className="chg">
                  <ChangeValue field={entry.event.field} value={entry.event.old_value} statuses={statuses} titleOf={titleOf} />
                  <span className="arr">→</span>
                  <ChangeValue field={entry.event.field} value={entry.event.new_value} statuses={statuses} titleOf={titleOf} />
                </div>
              </div>
            </div>
          ),
        )}
        {/* The oldest line there can be, so it closes a newest-first stream. */}
        <div className="ev sys">
          <span className="dotc">
            <i />
          </span>
          <div>
            <div className="who">
              <b>{issue.reporter ?? history[0]?.author ?? "unknown"}</b> created this issue
              <span className="ts" title={fullTimestamp(issue.created)}>
                {relativeTime(issue.created)}
              </span>
            </div>
          </div>
        </div>
        {shown.length === 0 && !comments.isPending ? <p className="empty">Nothing here yet.</p> : null}
        {comments.isError ? (
          <p className="empty" style={{ color: "var(--crit)" }}>
            Could not load comments: {comments.error instanceof Error ? comments.error.message : String(comments.error)}
          </p>
        ) : null}
      </div>
      {canWrite ? <div className="composer">
        <MessageSquare className="i" aria-hidden />
        <Suspense fallback={<div className="cmIn cmWait">Loading editor…</div>}>
          <RichEditor
            compact
            value={draft}
            onChange={setDraft}
            onSave={(markdown) => send(markdown)}
            placeholder={
              replyingTo
                ? `Reply to ${replyingTo.author}… type '/' for lists, to-dos, code`
                : "Write a comment… type '/' for lists, to-dos, code"
            }
            flushRef={flushDraft}
            attach={{ target: { comment: issue.short_ref }, baseDir: `${issue.dir}/comments` }}
            className="cmIn"
          />
        </Suspense>
        <div className="bar2">
          {replyingTo ? (
            <span className="chip ctx" style={{ alignItems: "center", display: "inline-flex", gap: 6 }}>
              replying to {replyingTo.author}
              <button
                type="button"
                onClick={() => setReplyingTo(null)}
                title="Write a top-level comment instead"
                style={{ border: 0, background: "transparent", cursor: "pointer", padding: 0, color: "inherit" }}
              >
                <X className="i" aria-hidden />
              </button>
            </span>
          ) : (
            <span style={{ fontSize: 11, color: "var(--faint)" }}>
              Comments are discrete messages in git history — sent when you say so.
            </span>
          )}
          <Sp />
          <Btn primary className="cmSend" onClick={sendLatest} disabled={add.isPending}>
            {replyingTo ? "Reply" : "Comment"}
            <kbd>⌘↵</kbd>
          </Btn>
        </div>
      </div> : null}
    </div>
  );
}
