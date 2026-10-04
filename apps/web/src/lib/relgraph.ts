// The neighbourhood graph on an issue (ADR 0033): the issue in the middle,
// what is one hop away on a ring around it, two hops on a ring outside that.
// Pure geometry over the server's nodes and edges, so it is tested without a
// browser. The first ring is ordered by how each node relates to the centre
// — what it waits on, its epic, its links, its children, what waits on it —
// so the same kind of relation always sits in the same place; the second
// ring fans out beside the first-ring node that leads to it.

import type { IssueBriefDto, RelationEdgeDto, RelationKind } from "./types";

export type Point = { x: number; y: number };

export type RelLayout = {
  /** Where each node's centre sits, keyed by issue id. */
  at: Map<string, Point>;
  /** Hops from the centre: 0 for the centre itself. */
  ring: Map<string, number>;
  /** The box the nodes occupy, node size and padding included — the SVG's
   *  viewBox, so the picture is cropped to what is drawn. */
  x: number;
  y: number;
  width: number;
  height: number;
};

/** Ring spacing, wider than tall: nodes are wide boxes, so neighbours
 *  side by side need more room than neighbours above and below. */
export const RING_X = 175;
export const RING_Y = 90;
export const NODE_W = 128;
export const NODE_H = 36;
const PAD = 10;

/** The order of the first ring, read from the centre's side of each edge. */
const ORDER: Array<(edge: RelationEdgeDto, center: string) => boolean> = [
  (e, c) => e.from === c && e.kind === "blocked_by", // what the centre waits on
  (e, c) => e.from === c && e.kind === "fed_by", // what feeds the centre
  (e, c) => e.from === c && e.kind === "epic", // the centre's epic
  (e) => e.kind === "link", // links either way
  (e, c) => e.to === c && e.kind === "epic", // the centre's children
  (e, c) => e.to === c && e.kind === "fed_by", // what the centre feeds
  (e, c) => e.to === c && e.kind === "blocked_by", // what waits on the centre
];

function rank(id: string, center: string, edges: readonly RelationEdgeDto[]): number {
  const touching = edges.filter(
    (e) => (e.from === center && e.to === id) || (e.to === center && e.from === id),
  );
  for (let i = 0; i < ORDER.length; i++) {
    const test = ORDER[i];
    if (test && touching.some((e) => test(e, center))) return i;
  }
  return ORDER.length;
}

/** Hops from the centre over edges in either direction. */
export function hops(center: string, edges: readonly RelationEdgeDto[]): Map<string, number> {
  const out = new Map<string, number>([[center, 0]]);
  let frontier = [center];
  while (frontier.length > 0) {
    const next: string[] = [];
    for (const at of frontier) {
      for (const e of edges) {
        const other = e.from === at ? e.to : e.to === at ? e.from : null;
        if (other !== null && !out.has(other)) {
          out.set(other, (out.get(at) ?? 0) + 1);
          next.push(other);
        }
      }
    }
    frontier = next;
  }
  return out;
}

export function layoutNeighbourhood(
  center: string,
  nodes: readonly IssueBriefDto[],
  edges: readonly RelationEdgeDto[],
): RelLayout {
  const ring = hops(center, edges);
  for (const n of nodes) if (!ring.has(n.id)) ring.set(n.id, 1);
  const deepest = Math.max(0, ...ring.values());
  const at = new Map<string, Point>([[center, { x: 0, y: 0 }]]);
  const place = (id: string, angle: number, r: number) =>
    at.set(id, { x: r * RING_X * Math.cos(angle), y: r * RING_Y * Math.sin(angle) });

  // First ring: evenly spaced, starting from the left (what the centre waits
  // on reads first, like the flow diagram's left-to-right dependencies).
  const first = nodes
    .filter((n) => ring.get(n.id) === 1)
    .sort((a, b) => rank(a.id, center, edges) - rank(b.id, center, edges) || a.id.localeCompare(b.id));
  const sector = first.length > 0 ? (2 * Math.PI) / first.length : 2 * Math.PI;
  const angleOf = new Map<string, number>();
  first.forEach((n, i) => {
    const angle = Math.PI + i * sector;
    angleOf.set(n.id, angle);
    place(n.id, angle, 1);
  });

  // Outer rings: each node fans out inside the sector of the inner node it
  // was reached through.
  for (let r = 2; r <= deepest; r++) {
    const children = new Map<string, string[]>();
    for (const n of nodes) {
      if (ring.get(n.id) !== r) continue;
      const parent = edges
        .map((e) => (e.from === n.id ? e.to : e.to === n.id ? e.from : null))
        .find((p): p is string => p !== null && ring.get(p) === r - 1 && angleOf.has(p));
      const key = parent ?? center;
      children.set(key, [...(children.get(key) ?? []), n.id]);
    }
    for (const [parent, ids] of children) {
      const base = angleOf.get(parent) ?? 0;
      const width = sector * 0.8;
      ids.sort().forEach((id, i) => {
        const angle = ids.length === 1 ? base : base - width / 2 + (i * width) / (ids.length - 1);
        angleOf.set(id, angle);
        place(id, angle, r);
      });
    }
  }
  const xs = [...at.values()].map((p) => p.x);
  const ys = [...at.values()].map((p) => p.y);
  const x = Math.min(...xs) - NODE_W / 2 - PAD;
  const y = Math.min(...ys) - NODE_H / 2 - PAD;
  return {
    at,
    ring,
    x,
    y,
    width: Math.max(...xs) + NODE_W / 2 + PAD - x,
    height: Math.max(...ys) + NODE_H / 2 + PAD - y,
  };
}

/** Which way an arrow points: from the dependency to what depends on it,
 *  the way the flow diagram draws `blocked_by`; from child to epic; from the
 *  linking issue to the linked one. */
export function arrowEnds(edge: RelationEdgeDto): { tail: string; head: string } {
  return edge.kind === "blocked_by" || edge.kind === "fed_by"
    ? { tail: edge.to, head: edge.from }
    : { tail: edge.from, head: edge.to };
}

export const KIND_LABEL: Record<RelationKind, string> = {
  blocked_by: "blocks",
  fed_by: "feeds",
  epic: "in epic",
  link: "links to",
};

/** The bend of an edge: `null` for a straight line through the centre's own
 *  edges, otherwise the control point of a curve bowed away from the centre,
 *  so an edge between two neighbours never runs behind the centre's box. */
export function bendOf(
  tail: Point,
  head: Point,
  touchesCenter: boolean,
  center: Point,
): Point | null {
  if (touchesCenter) return null;
  const mid = { x: (tail.x + head.x) / 2, y: (tail.y + head.y) / 2 };
  let dx = mid.x - center.x;
  let dy = mid.y - center.y;
  let len = Math.hypot(dx, dy);
  if (len < 1) {
    // The two ends sit on opposite sides of the centre: bow upwards.
    dx = -(head.y - tail.y);
    dy = head.x - tail.x;
    len = Math.hypot(dx, dy) || 1;
    if (dy > 0) {
      dx = -dx;
      dy = -dy;
    }
  }
  const lift = Math.max(RING_Y, Math.hypot(head.x - tail.x, head.y - tail.y) / 3);
  return { x: mid.x + (dx / len) * lift, y: mid.y + (dy / len) * lift };
}

