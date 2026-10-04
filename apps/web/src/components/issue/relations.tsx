// An issue's relations (ADR 0033): what it waits on and what waits on it,
// its epic and children, what it feeds, and where it is linked — as rows in
// the property recipe, and as a small graph of the issue and its neighbours.
// Everything is derived on the server from frontmatter and indexed links.

import { useState, type ReactNode } from "react";
import { useIssueRelated } from "../../lib/queries";
import { navigate, useRoute, withPeek, type PeekHost } from "../../lib/router";
import { arrowEnds, bendOf, KIND_LABEL, layoutNeighbourhood, NODE_H, NODE_W } from "../../lib/relgraph";
import type { IssueBriefDto, IssueDto, IssueRelatedDto, LinkInDto, LinkOutDto } from "../../lib/types";
import { cn } from "../../lib/cn";
import { HeadingNote, SectionHeading, Sp } from "../chrome";

const TITLE_CHARS = 18;

export function IssueRelationsSection({
  issue,
  inPeek,
  from,
}: {
  issue: IssueDto;
  inPeek: boolean;
  /** On the page: the list it came from, kept when moving to a neighbour. */
  from?: PeekHost;
}) {
  const [depth, setDepth] = useState(1);
  const related = useIssueRelated(issue.short_ref, depth);
  const route = useRoute();
  const openIssue = (shortRef: string) =>
    inPeek ? navigate(withPeek(route, shortRef)) : navigate({ name: "issue", id: shortRef, from });
  const openPage = (path: string) => navigate({ name: "docs", p: path });

  const data = related.data;
  const rows = data ? relationRows(data, openIssue, openPage) : [];
  const hasGraph = (data?.nodes.length ?? 0) > 1;

  return (
    <section className="rel" aria-label="Relations">
      <SectionHeading className="mb-1.5">
        Relations
        <Sp />
        {hasGraph || depth > 1 ? (
          <span className="rel-depth" role="group" aria-label="How far out the graph reaches">
            {[1, 2].map((d) => (
              <button
                key={d}
                type="button"
                className={cn(d === depth && "on")}
                aria-pressed={d === depth}
                onClick={() => setDepth(d)}
              >
                {d} hop{d === 1 ? "" : "s"}
              </button>
            ))}
          </span>
        ) : (
          <HeadingNote>blocked_by · fed_by · epic · [[links]]</HeadingNote>
        )}
      </SectionHeading>
      {related.isError ? <p className="empty">Could not load the relations.</p> : null}
      {data && rows.length === 0 ? (
        <p className="empty">
          No relations yet. Set <span className="mono">blocked_by</span>, or link it from a page or a
          comment with <span className="mono">[[{issue.short_ref}]]</span>.
        </p>
      ) : null}
      {rows.length > 0 ? <div className="props rel-rows">{rows}</div> : null}
      {data && hasGraph ? <RelationGraph data={data} onOpen={openIssue} /> : null}
    </section>
  );
}

/** One row per related issue, page or link, in a fixed order of kinds. */
function relationRows(
  data: IssueRelatedDto,
  openIssue: (shortRef: string) => void,
  openPage: (path: string) => void,
): ReactNode[] {
  const r = data.relations;
  const out: ReactNode[] = [];
  const issues = (label: string, list: IssueBriefDto[]) => {
    for (const b of list) {
      out.push(<Row key={`${label}-${b.id}`} label={label} brief={b} onOpen={openIssue} />);
    }
  };
  if (r.epic) issues("epic", [r.epic]);
  issues("child", r.children);
  issues("blocked by", r.blocked_by);
  issues("blocks", r.blocks);
  issues("fed by", r.fed_by);
  issues("feeds", r.feeds);
  r.links_out.forEach((l: LinkOutDto, i) => {
    if (l.issue) out.push(<Row key={`out-${i}`} label="links to" brief={l.issue} onOpen={openIssue} />);
    else if (l.page) out.push(<PageRow key={`out-${i}`} label="links to" path={l.page} onOpen={openPage} />);
  });
  r.links_in.forEach((l: LinkInDto, i) => {
    if (l.page) out.push(<PageRow key={`in-${i}`} label="linked from" path={l.page} onOpen={openPage} />);
    else if (l.issue)
      out.push(
        <Row
          key={`in-${i}`}
          label="linked from"
          brief={l.issue}
          note={l.from === "comment" ? "a comment" : undefined}
          onOpen={openIssue}
        />,
      );
  });
  return out;
}

function Row({
  label,
  brief,
  note,
  onOpen,
}: {
  label: string;
  brief: IssueBriefDto;
  note?: string;
  onOpen: (shortRef: string) => void;
}) {
  const handle = brief.number !== null ? `#${brief.number}` : brief.short_ref;
  return (
    <>
      <span className="k">{label}</span>
      {brief.gone ? (
        <span className="v ro rel-gone" title="Named by a relation, but no such issue is indexed">
          <span className="handle">{brief.short_ref}</span> gone
        </span>
      ) : (
        <button
          type="button"
          className={cn("v rel-v", brief.finished && "rel-finished")}
          title={`${handle} ${brief.title} — ${brief.status}`}
          onClick={() => onOpen(brief.short_ref)}
        >
          <span className="handle">{handle}</span>
          <span className="rel-t">{brief.title}</span>
          {note ? <span className="rel-note">{note}</span> : null}
        </button>
      )}
    </>
  );
}

function PageRow({ label, path, onOpen }: { label: string; path: string; onOpen: (path: string) => void }) {
  return (
    <>
      <span className="k">{label}</span>
      <button type="button" className="v rel-v" title={`Open ${path}`} onClick={() => onOpen(path)}>
        <span className="rel-t mono">{path}</span>
      </button>
    </>
  );
}

/** The issue in the middle and its neighbours around it; a click opens one. */
function RelationGraph({ data, onOpen }: { data: IssueRelatedDto; onOpen: (shortRef: string) => void }) {
  const layout = layoutNeighbourhood(data.center, data.nodes, data.edges);
  const center = layout.at.get(data.center) ?? { x: 0, y: 0 };
  const lines = data.edges.flatMap((e) => {
    const { tail, head } = arrowEnds(e);
    const a = layout.at.get(tail);
    const b = layout.at.get(head);
    if (!a || !b) return [];
    return [{ e, a, b, bend: bendOf(a, b, tail === data.center || head === data.center, center) }];
  });
  // A bowed edge can rise past the nodes; the picture must hold its apex.
  const box = { x0: layout.x, y0: layout.y, x1: layout.x + layout.width, y1: layout.y + layout.height };
  for (const { a, b, bend } of lines) {
    if (!bend) continue;
    const apex = { x: (a.x + 2 * bend.x + b.x) / 4, y: (a.y + 2 * bend.y + b.y) / 4 };
    box.x0 = Math.min(box.x0, apex.x - 12);
    box.y0 = Math.min(box.y0, apex.y - 12);
    box.x1 = Math.max(box.x1, apex.x + 12);
    box.y1 = Math.max(box.y1, apex.y + 12);
  }
  return (
    <figure className="rel-graph">
      <svg
        viewBox={`${box.x0} ${box.y0} ${box.x1 - box.x0} ${box.y1 - box.y0}`}
        width={box.x1 - box.x0}
        role="img"
        aria-label={`${data.nodes.length} issues and ${data.edges.length} relations around this one`}
      >
        <defs>
          <marker id="rel-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
            <path d="M0 0 L10 5 L0 10 z" className="rel-arrowhead" />
          </marker>
        </defs>
        {lines.map(({ e, a, b, bend }, i) => {
          const [x1, y1] = edgePoint(a, bend ?? b);
          const [x2, y2] = edgePoint(b, bend ?? a);
          const d = bend ? `M${x1} ${y1} Q${bend.x} ${bend.y} ${x2} ${y2}` : `M${x1} ${y1} L${x2} ${y2}`;
          return (
            <path key={i} d={d} className={cn("rel-e", e.kind)} markerEnd="url(#rel-arrow)">
              <title>{KIND_LABEL[e.kind]}</title>
            </path>
          );
        })}
        {data.nodes.map((n) => {
          const p = layout.at.get(n.id);
          if (!p) return null;
          const handle = n.number !== null ? `#${n.number}` : n.short_ref;
          const title = n.title.length > TITLE_CHARS ? `${n.title.slice(0, TITLE_CHARS - 1)}…` : n.title;
          return (
            <g
              key={n.id}
              className={cn(
                "rel-n",
                n.id === data.center && "rel-center",
                n.finished && "rel-finished",
                n.gone && "rel-gone",
              )}
              transform={`translate(${p.x - NODE_W / 2} ${p.y - NODE_H / 2})`}
              role="button"
              tabIndex={0}
              aria-label={`${handle} ${n.title}`}
              onClick={() => onOpen(n.short_ref)}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  onOpen(n.short_ref);
                }
              }}
            >
              <title>{`${handle} ${n.title} — ${n.status || "gone"}`}</title>
              <rect width={NODE_W} height={NODE_H} rx={6} />
              <text x={8} y={14} className="rel-nh">
                {handle}
              </text>
              <text x={8} y={28} className="rel-nt">
                {title}
              </text>
            </g>
          );
        })}
      </svg>
      {data.truncated ? <figcaption>Capped — fewer hops show the rest.</figcaption> : null}
    </figure>
  );
}

/** Where a line between two node centres leaves the first node's box. */
function edgePoint(from: { x: number; y: number }, to: { x: number; y: number }): [number, number] {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  if (dx === 0 && dy === 0) return [from.x, from.y];
  const sx = Math.abs(dx) > 0 ? NODE_W / 2 / Math.abs(dx) : Infinity;
  const sy = Math.abs(dy) > 0 ? NODE_H / 2 / Math.abs(dy) : Infinity;
  const s = Math.min(sx, sy);
  return [from.x + dx * s, from.y + dy * s];
}
