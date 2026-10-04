// What the canvas draws: the ground (lane bands, stage rails), the edges
// with their markers, the nodes and their semantic sigils.

import { cn } from "../../lib/cn";
import {
  type Detail,
  type FlowLayout,
  METRICS as M,
  type Semantic,
  columnLabel,
  edgePath,
  groupFrames,
  semanticOf,
  wrapLabel,
} from "../../lib/flowgraph";
import type { FlowBoardDto, FlowEdgeDto, FlowNodeDto } from "../../lib/types";
import type { FlowPaint } from "../../lib/viewopts";

const TITLE_CHARS = 25;

const TITLE_LINES = 2;

/** The dotted ground, the lane bands and the stage rails — everything the
 *  nodes sit on. Stage rails run the full height so a column reads as one
 *  thing across every lane, which the per-lane chips never did. */
export function Ground({ board, layout }: { board: FlowBoardDto; layout: FlowLayout }) {
  const stages = board.stages;
  const frames = groupFrames(board, layout);
  return (
    <>
      <rect
        x={-M.padX}
        y={-M.padY}
        width={layout.width + M.padX * 2}
        height={layout.height + M.padY * 2}
        fill="url(#wf-dots)"
      />
      {Array.from({ length: stages }, (_, s) => {
        const x = layout.stageX(s);
        return (
          <g key={s}>
            <rect
              x={x - 12}
              y={M.stageHead - 10}
              width={M.nodeW + 24}
              height={layout.height - M.stageHead + 4}
              rx={12}
              className={cn("wf-c-rail", s % 2 === 1 && "alt")}
            />
            <line x1={x} y1={M.stageHead - 16} x2={x + M.nodeW} y2={M.stageHead - 16} className="wf-a-default" strokeWidth="1.1" />
            <rect
              x={x + M.nodeW / 2 - captionWidth(columnLabel(board, s)) / 2}
              y={M.stageHead - 24}
              width={captionWidth(columnLabel(board, s))}
              height={16}
              rx={4}
              className="wf-c-mask"
            />
            <text
              x={x + M.nodeW / 2}
              y={M.stageHead - 13}
              className="wf-t-muted"
              fontSize="9"
              fontWeight="600"
              textAnchor="middle"
              fontFamily="var(--mono)"
            >
              {columnLabel(board, s)}
            </text>
          </g>
        );
      })}
      {/* group frames sit above the lane band and below the nodes */}
      {frames.map((frame) => (
        <g key={frame.id}>
          <rect
            x={frame.x}
            y={frame.y}
            width={frame.w}
            height={frame.h}
            rx={8}
            className="wf-c-group"
          />
          <rect
            x={frame.x + 8}
            y={frame.y - 7}
            width={captionWidth(frame.label)}
            height={14}
            rx={3}
            className="wf-c-mask"
          />
          <text
            x={frame.x + 14}
            y={frame.y + 3}
            className="wf-t-dim"
            fontSize="9"
            fontWeight="600"
            fontFamily="var(--mono)"
          >
            {frame.label}
          </text>
        </g>
      ))}
      {layout.lanes.map((lane, i) => (
        <g key={lane.key}>
          <rect
            x={-M.padX / 2}
            y={lane.top}
            width={layout.width + M.padX}
            height={lane.height}
            rx={10}
            className="wf-c-lane"
          />
          <rect x={M.padX - 6} y={lane.top + 6} width={laneChipWidth(lane.label)} height={16} rx={4} className="wf-c-mask" />
          <text
            x={M.padX}
            y={lane.top + 18}
            className="wf-t-dim"
            fontSize="11"
            fontWeight="600"
            fontFamily="var(--mono)"
          >
            {String(i + 1).padStart(2, "0")} / {lane.label}
          </text>
        </g>
      ))}
    </>
  );
}

function laneChipWidth(label: string): number {
  return 12 + (label.length + 5) * 6.6;
}

/** Mono glyphs are a fixed width, so a caption chip can be sized from the
 *  character count rather than measured. */
function captionWidth(label: string): number {
  return Math.max(36, label.length * 5.6 + 14);
}

export const MARKERS = {
  default: "wf-m-default",
  emph: "wf-m-emph",
  dashed: "wf-m-dashed",
  broken: "wf-m-broken",
  feed: "wf-m-feed",
} as const;

export function Edge({
  e,
  layout,
  main,
  lit,
}: {
  e: FlowEdgeDto;
  layout: FlowLayout;
  main: boolean;
  lit: boolean;
}) {
  const a = layout.node.get(e.from);
  const b = layout.node.get(e.to);
  if (a === undefined || b === undefined) return null;
  // Variant grammar: the critical path is emphasized; satisfied mutes to a
  // dashed neutral; broken is dashed rose; anything else is the default.
  // A non-gating arrow must never be mistaken for a dependency, so it takes
  // its own muted, dotted line and is never emphasised as critical path.
  const [cls, marker] = !e.gating
    ? ["wf-a-feed", "feed"]
    : main
      ? ["wf-a-emph", "emph"]
      : e.disposition === "broken"
        ? ["wf-a-broken", "broken"]
        : e.disposition === "satisfied"
          ? ["wf-a-dashed", "dashed"]
          : ["wf-a-default", "default"];
  const d = edgePath(a, b, layout.port.get(`${e.from}>${e.to}`));
  // A caption sits at the midpoint of the connector's span, over its own
  // mask so the line does not read through the words.
  const mid = { x: (a.x + M.nodeW + b.x) / 2, y: (a.y + b.y + M.nodeH) / 2 };
  return (
    <g className={cn("fedge", !lit && "dim")}>
      <path
        d={d}
        className={cn(cls, e.backward && "backward")}
        strokeWidth={e.gating && main ? 1.8 : 1.4}
        markerEnd={`url(#wf-arrow-${marker})`}
      />
      {!e.gating ? (
        <title>
          {`${e.label ?? "feeds"} — this arrow carries a result, it does not gate: readiness, stages and the critical path ignore it`}
        </title>
      ) : null}
      {e.backward ? (
        <title>
          {`this blocker sits in a later phase than the issue it blocks — the dependency and the authored order disagree`}
        </title>
      ) : null}
      {e.label !== null && e.label !== "" ? (
        <g>
          <rect
            x={mid.x - captionWidth(e.label) / 2}
            y={mid.y - 8}
            width={captionWidth(e.label)}
            height={15}
            rx={3}
            className="wf-c-mask"
          />
          <text
            x={mid.x}
            y={mid.y + 3}
            className="wf-t-muted"
            fontSize="9"
            textAnchor="middle"
            fontFamily="var(--mono)"
          >
            {e.label}
          </text>
        </g>
      ) : null}
    </g>
  );
}

export function Node({
  n,
  layout,
  lit,
  role,
  paint,
  slot,
  detail,
  onSelect,
  onOpen,
  onHover,
}: {
  n: FlowNodeDto;
  layout: FlowLayout;
  lit: boolean;
  role: "selected" | "probe" | "upstream" | "downstream" | null;
  paint: FlowPaint;
  slot: number;
  detail: Detail;
  onSelect: () => void;
  onOpen: () => void;
  onHover: (id: string | null) => void;
}) {
  const pos = layout.node.get(n.id);
  if (pos === undefined) return null;
  const sem = semanticOf(n);
  const handle = n.number !== null ? `#${n.number}` : n.short_ref;
  // Zoomed out, a wrapped two-line title is a grey smear; one line reads.
  const title = wrapLabel(n.title, TITLE_CHARS, detail === "map" ? 1 : TITLE_LINES);
  const titleY = (i: number) =>
    detail === "map" ? M.nodeH / 2 + 4 : title.length === 1 ? 34 : 28 + i * 14;
  const claim = n.claim ? `@${n.claim.claimed_by}${n.claim.stale ? " · stale" : ""}` : n.status_label;
  const held = n.outside_blockers.filter((b) => !b.satisfied).length;
  // Two phase labels is what a merge of two branches produces. The node
  // still draws once, in the earliest — and says that it is in two minds.
  const split = n.phases.length > 1 ? ` · in ${n.phases.length} phases` : "";
  const sub = `${handle} · ${claim}${held > 0 ? ` · held by ${held} outside` : ""}${split}`;
  return (
    <g
      transform={`translate(${pos.x},${pos.y})`}
      className={cn("fnode", !lit && "dim", role !== null && role, n.phases.length > 1 && "split")}
      onClick={onSelect}
      onDoubleClick={onOpen}
      onPointerEnter={() => onHover(n.id)}
      onPointerLeave={() => onHover(null)}
      role="button"
      tabIndex={0}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          onOpen();
        } else if (event.key === " ") {
          event.preventDefault();
          onSelect();
        }
      }}
      aria-label={`${handle} ${n.title}`}
    >
      <title>{`${handle} · ${n.title} · ${n.status_label}${n.claim ? ` · claim ${n.claim.claimed_by}` : ""}\nclick to trace · double-click or Enter to open`}</title>
      {/* the mask first: opaque, so edges underneath are hidden */}
      <rect width={M.nodeW} height={M.nodeH} rx={M.radius} className="wf-c-mask" />
      <rect
        width={M.nodeW}
        height={M.nodeH}
        rx={M.radius}
        // State keeps its designed colours; every other dimension paints
        // from the categorical palette, and the sigil still carries state
        // so nothing is lost by switching lens.
        className={cn("wf-node-frame", paint === "state" ? `wf-c-${sem}` : `wf-p-${slot}`)}
        strokeWidth="1.5"
      />
      <Sigil sem={sem} x={9} y={9} />
      {n.commits > 0 && detail !== "map" ? (
        <text
          x={9}
          y={M.nodeH - 9}
          className="wf-t-dim"
          fontSize="8"
          fontWeight="600"
          fontFamily="var(--mono)"
        >
          {n.commits === 1 ? "1 commit" : `${n.commits} commits`}
        </text>
      ) : null}
      {n.priority !== null && detail === "full" ? (
        <text x={M.nodeW - 9} y={17} className="wf-t-dim" fontSize="8.5" textAnchor="end" fontFamily="var(--mono)">
          {n.priority}
        </text>
      ) : null}
      {title.map((line, i) => (
        <text
          key={i}
          x={M.nodeW / 2}
          y={titleY(i)}
          className="wf-t-primary"
          fontSize="11.5"
          fontWeight="600"
          textAnchor="middle"
          fontFamily="var(--mono)"
        >
          {line}
        </text>
      ))}
      {detail !== "map" ? (
        <text
          x={M.nodeW / 2}
          y={M.nodeH - 13}
          className={cn(sem === "done" ? "wf-t-dim" : "wf-t-muted")}
          fontSize="9"
          textAnchor="middle"
          fontFamily="var(--mono)"
        >
          {sub}
        </text>
      ) : null}
    </g>
  );
}

/** The per-semantic mini glyph, archify's semantic sigils in miniature:
 *  ready = a check-forward tick, doing = two moving bars, blocked = an
 *  octagon stop hint, done = a settled square. */
function Sigil({ sem, x, y }: { sem: Semantic; x: number; y: number }) {
  const stroke = `var(--wf-${sem}-stroke)`;
  return (
    <g transform={`translate(${x},${y})`} stroke={stroke} fill="none" strokeWidth="1.4" aria-hidden>
      {sem === "ready" && <path d="M1 4 L3.4 6.4 L7.5 1.6" />}
      {sem === "doing" && (
        <>
          <path d="M1.2 1.2 V6.8" />
          <path d="M4.2 1.2 V6.8" />
          <path d="M7.2 1.2 V6.8" />
        </>
      )}
      {sem === "blocked" && (
        <>
          <path d="M2.4 0.8 H5.6 L7.2 2.4 V5.6 L5.6 7.2 H2.4 L0.8 5.6 V2.4 Z" />
          <path d="M2.6 2.6 L5.4 5.4 M5.4 2.6 L2.6 5.4" />
        </>
      )}
      {sem === "done" && <rect x="1.2" y="1.2" width="5.6" height="5.6" rx="1" />}
    </g>
  );
}
