// The properties block: one row per field, each change one PATCH — one
// commit — with the blame of who set it last.

import { type ReactNode, useState } from "react";
import { Calendar, ChevronDown, X } from "lucide-react";
import { toast } from "sonner";
import { cn } from "../../lib/cn";
import { dueInfo, relativeTime } from "../../lib/format";
import { usePatchIssue, useSchema, useCanWrite } from "../../lib/queries";
import type { FieldEventDto, FieldPatch, IssueDto, Priority, StatusDto } from "../../lib/types";
import { AssigneeCircles, Avatar, Chip, PriorityDot, StatusPill, TypeBadge } from "../badges";
import { MenuButton, type MenuItem } from "../chrome";
import {
  type PatchWithEpic,
  useIssuePool,
  useKnownLabels,
  useKnownPeople,
  useRefreshIssue,
} from "./hooks";

const PRIORITIES: Priority[] = ["p0", "p1", "p2", "p3", "p4"];

/** One `.k` / `.v` row. Editable rows open their menu on click, Enter or
 *  Space; the blame span inside opens its own menu without opening the row. */
function PropRow({
  label,
  field,
  items,
  align,
  blame,
  readOnly = false,
  why = "Derived from git — not editable",
  children,
}: {
  label: string;
  field: string;
  items?: MenuItem[];
  align?: "start" | "end";
  blame?: ReactNode;
  readOnly?: boolean;
  /** Why a read-only row cannot be changed, for its hover text. */
  why?: string;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  if (readOnly || !items) {
    return (
      <>
        <div className="k">{label}</div>
        <div className="v prop ro" data-f={field} title={why}>
          {children}
          <span className="blame" />
        </div>
      </>
    );
  }
  return (
    <>
      <div className="k">{label}</div>
      {/* `relative` keeps the popover in flow so Radix can measure it; the
          shared `.menu` recipe's position:fixed would measure as 0×0 and
          push end-aligned menus off screen. */}
      <MenuButton items={items} className="relative" open={open} onOpenChange={setOpen} align={align}>
        <div
          className="v prop edit cursor-pointer"
          data-f={field}
          role="button"
          tabIndex={0}
          title="Click to change · commits immediately"
          onKeyDown={(event) => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              setOpen(true);
            }
          }}
        >
          {children}
          {blame}
        </div>
      </MenuButton>
    </>
  );
}

/** "Who touched it last" for one field, from `field_events` — computed on
 *  read, never stored (invariant 5). Click for that field's whole history. */
function Blame({
  field,
  history,
  issue,
  onShowChanges,
}: {
  field: string;
  history: FieldEventDto[];
  issue: IssueDto;
  onShowChanges: (seq?: number) => void;
}) {
  const events = history.filter((event) => event.field === field);
  const last = events[events.length - 1];
  const text = last
    ? `${last.author}, ${relativeTime(last.ts)}`
    : `${issue.reporter ?? "unknown"}, ${relativeTime(issue.created)}`;
  const items: MenuItem[] = [
    { kind: "head", label: `${field} · history (${events.length})` },
    ...(events.length > 0
      ? [...events].reverse().map(
          (event): MenuItem => ({
            label: `${event.old_value ?? "∅"} → ${event.new_value ?? "∅"}`,
            meta: `${event.author} · ${relativeTime(event.ts)}`,
            run: () => onShowChanges(event.seq),
          }),
        )
      : [{ kind: "text" as const, node: "Unchanged since the issue was created." }]),
  ];
  return (
    <MenuButton items={items} className="relative" align="end">
      <span
        className="blame blm cursor-pointer"
        data-f={field}
        role="button"
        tabIndex={-1}
        title="Who touched it last — click for the field's history"
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => event.stopPropagation()}
      >
        {text}
      </span>
    </MenuButton>
  );
}

/** The workflow's small pill for menu rows: one letter in the category's
 *  color, so a long status list still scans. */
function MiniPill({ status }: { status: StatusDto }) {
  return (
    <span className={cn("pill", status.category)} style={{ height: 16, fontSize: 10.5 }}>
      {status.label[0]}
    </span>
  );
}

function isoInDays(days: number): string {
  return new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10);
}

/** Every frontmatter field as a `.props` grid. `compact` (the side panel)
 *  leaves out the read-only Reporter row. */
export function IssueProps({
  issue,
  history,
  compact,
  onShowChanges,
}: {
  issue: IssueDto;
  history: FieldEventDto[];
  compact: boolean;
  /** Switch the activity stream to Changes, optionally scrolling to a seq. */
  onShowChanges: (seq?: number) => void;
}) {
  const schema = useSchema();
  const patch = usePatchIssue(issue.id);
  const refresh = useRefreshIssue(issue);
  // A viewer on a team server (ADR 0037) sees every field, changes none.
  const canWrite = useCanWrite();
  const viewer = canWrite ? {} : { readOnly: true, why: "You can read this workspace but not change it" };
  const people = useKnownPeople();
  const labels = useKnownLabels();
  const pool = useIssuePool();

  const statuses = schema.data?.workflow.statuses ?? [];
  const status = statuses.find((each) => each.id === issue.status);
  const stories = pool.filter((each) => each.type === "story" && each.id !== issue.id);
  const epic = issue.epic ? pool.find((each) => each.id === issue.epic) : undefined;
  // A cleared field can come back as "" from a server that stores the
  // empty string; both mean "none" here.
  const priority = issue.priority || null;
  const due = dueInfo(issue.due || null, status?.category === "done");

  /** One field, one commit, one toast. */
  const commit = (field: string, set: PatchWithEpic, shown: string) => {
    patch.mutate(set as FieldPatch, {
      onSuccess: () => {
        refresh();
        toast(`Committed · ${field} → ${shown}`);
      },
    });
  };

  const blame = (field: string) => (
    <Blame field={field} history={history} issue={issue} onShowChanges={onShowChanges} />
  );

  const statusItems: MenuItem[] = [
    { kind: "head", label: "Status" },
    ...statuses.map(
      (each): MenuItem => ({
        label: each.label,
        icon: <MiniPill status={each} />,
        on: issue.status === each.id,
        run: () => {
          if (issue.status !== each.id) commit("status", { status: each.id }, each.label);
        },
      }),
    ),
  ];

  const priorityItems: MenuItem[] = [
    { kind: "head", label: "Priority" },
    ...[...PRIORITIES, null].map(
      (each): MenuItem => ({
        label: each
          ? `${each.toUpperCase()}${each === "p0" ? " · drop everything" : each === "p1" ? " · this week" : ""}`
          : "No priority",
        icon: <PriorityDot priority={each} />,
        on: priority === each,
        run: () => {
          if (priority === each) return;
          // Clearing sends the empty string — the server's "unset" spelling.
          // If it refuses, the toast says so; nothing is pretended.
          commit("priority", { priority: each ?? "" }, each ? each.toUpperCase() : "none");
        },
      }),
    ),
  ];

  const assigneeItems: MenuItem[] = [
    { kind: "head", label: "Assignees · click to toggle" },
    ...people.map(
      (alias): MenuItem => ({
        label: alias,
        check: issue.assignees.includes(alias),
        run: () => {
          const next = issue.assignees.includes(alias)
            ? issue.assignees.filter((each) => each !== alias)
            : [...issue.assignees, alias];
          commit("assignees", { assignees: next }, next.join(", ") || "none");
        },
      }),
    ),
    { kind: "sep" },
    {
      label: "Unassign everyone",
      icon: <X className="i" aria-hidden />,
      run: () => commit("assignees", { assignees: [] }, "none"),
    },
  ];

  const labelItems: MenuItem[] = [
    { kind: "head", label: "Labels" },
    {
      kind: "input",
      placeholder: "New label, e.g. area:web",
      button: "Add",
      run: (value) => {
        if (value && !issue.labels.includes(value)) {
          const next = [...issue.labels, value];
          commit("labels", { labels: next }, next.join(", "));
        }
      },
    },
    ...labels.map(
      (label): MenuItem => ({
        label,
        check: issue.labels.includes(label),
        run: () => {
          const next = issue.labels.includes(label)
            ? issue.labels.filter((each) => each !== label)
            : [...issue.labels, label];
          commit("labels", { labels: next }, next.join(", ") || "none");
        },
      }),
    ),
  ];

  const epicItems: MenuItem[] = [
    { kind: "head", label: "Epic" },
    {
      label: "None",
      on: !issue.epic,
      run: () => {
        if (issue.epic) commit("epic", { epic: "" }, "none");
      },
    },
    ...stories.map(
      (story): MenuItem => ({
        label: story.title,
        icon: <TypeBadge type="story" />,
        on: issue.epic === story.id,
        run: () => {
          if (issue.epic !== story.id) commit("epic", { epic: story.id }, story.title);
        },
      }),
    ),
  ];

  const estimateItems: MenuItem[] = [
    { kind: "head", label: "Estimate (points)" },
    {
      kind: "input",
      placeholder: "e.g. 3",
      type: "number",
      value: issue.estimate === null ? "" : String(issue.estimate),
      run: (value) => {
        if (value === "") return;
        const n = Number(value);
        if (Number.isFinite(n) && n !== issue.estimate) commit("estimate", { estimate: n }, `${n} pt`);
      },
    },
    ...[1, 2, 3, 5, 8].map(
      (n): MenuItem => ({
        label: `${n} pt`,
        on: issue.estimate === n,
        run: () => {
          if (issue.estimate !== n) commit("estimate", { estimate: n }, `${n} pt`);
        },
      }),
    ),
  ];

  const dueItems: MenuItem[] = [
    { kind: "head", label: "Due date" },
    {
      kind: "input",
      placeholder: "YYYY-MM-DD",
      type: "date",
      value: issue.due ?? "",
      run: (value) => {
        if ((value || null) !== (issue.due || null)) commit("due", { due: value }, value || "none");
      },
    },
    {
      label: "Tomorrow",
      icon: <Calendar className="i" aria-hidden />,
      run: () => commit("due", { due: isoInDays(1) }, isoInDays(1)),
    },
    {
      label: "In a week",
      icon: <Calendar className="i" aria-hidden />,
      run: () => commit("due", { due: isoInDays(7) }, isoInDays(7)),
    },
    {
      label: "Clear",
      icon: <X className="i" aria-hidden />,
      run: () => {
        if (issue.due) commit("due", { due: "" }, "none");
      },
    },
  ];

  return (
    <div className="props">
      <PropRow label="Status" field="status" {...viewer} items={statusItems} blame={blame("status")}>
        {status ? <StatusPill status={status} /> : <StatusPill label={issue.status} />}
        <ChevronDown className="i" aria-hidden />
      </PropRow>

      <PropRow label="Priority" field="priority" {...viewer} items={priorityItems} blame={blame("priority")}>
        <PriorityDot priority={priority} />
        <span>{priority ? priority.toUpperCase() : <span className="ph">No priority</span>}</span>
      </PropRow>

      <PropRow label="Assignees" field="assignees" {...viewer} items={assigneeItems} blame={blame("assignees")}>
        {issue.assignees.length > 0 ? (
          <>
            <AssigneeCircles assignees={issue.assignees} hollow={false} />
            <span>{issue.assignees.join(", ")}</span>
          </>
        ) : (
          <span className="ph">Unassigned</span>
        )}
      </PropRow>

      <PropRow label="Labels" field="labels" {...viewer} items={labelItems} blame={blame("labels")}>
        <span className="lbls">
          {issue.labels.map((label) => (
            <Chip key={label} label={label} />
          ))}
          <span
            className="chip"
            style={{ background: "transparent", border: "1px dashed var(--edge-2)", color: "var(--faint)" }}
          >
            +
          </span>
        </span>
      </PropRow>

      <PropRow label="Epic" field="epic" {...viewer} items={epicItems} blame={blame("epic")}>
        {issue.epic ? (
          <>
            <TypeBadge type="story" />
            <span>{epic?.title ?? issue.epic}</span>
          </>
        ) : (
          <span className="ph">None</span>
        )}
      </PropRow>

      <PropRow label="Estimate" field="estimate" {...viewer} items={estimateItems} blame={blame("estimate")}>
        {issue.estimate !== null ? (
          <span className="mono">{issue.estimate} pt</span>
        ) : (
          <span className="ph">—</span>
        )}
      </PropRow>

      <PropRow label="Due" field="due" {...viewer} items={dueItems} blame={blame("due")}>
        {due ? (
          <span className={cn("due", due.cls)} style={{ fontSize: 12.5 }}>
            {issue.due} · {due.text}
          </span>
        ) : (
          <span className="ph">No date</span>
        )}
      </PropRow>

      {compact ? null : (
        <PropRow label="Reporter" field="reporter" readOnly>
          {issue.reporter ? (
            <>
              <Avatar name={issue.reporter} />
              <span>{issue.reporter}</span>
            </>
          ) : (
            <span className="ph">—</span>
          )}{" "}
          <span className="ph" style={{ fontSize: 11 }}>
            · from the creating commit
          </span>
        </PropRow>
      )}
    </div>
  );
}
