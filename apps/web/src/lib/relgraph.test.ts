import { describe, expect, it } from "vitest";
import { arrowEnds, bendOf, hops, layoutNeighbourhood, NODE_W, RING_X, RING_Y } from "./relgraph";
import type { IssueBriefDto, RelationEdgeDto } from "./types";

const node = (id: string): IssueBriefDto => ({
  id,
  short_ref: id,
  number: null,
  title: id,
  status: "todo",
  finished: false,
  gone: false,
});
const edge = (from: string, to: string, kind: RelationEdgeDto["kind"]): RelationEdgeDto => ({ from, to, kind });
const dist = (a: { x: number; y: number }, b: { x: number; y: number }) => Math.hypot(a.x - b.x, a.y - b.y);
/** How many rings out a point sits, on the layout's elliptical rings. */
const ringOf = (p: { x: number; y: number }) => Math.hypot(p.x / RING_X, p.y / RING_Y);

describe("the neighbourhood layout", () => {
  const edges = [
    edge("C", "B", "blocked_by"), // the centre waits on B
    edge("W", "C", "blocked_by"), // W waits on the centre
    edge("B", "F", "blocked_by"), // B waits on F, two hops out
  ];
  const nodes = ["C", "B", "W", "F"].map(node);

  it("counts hops in either direction", () => {
    expect(Object.fromEntries(hops("C", edges))).toEqual({ C: 0, B: 1, W: 1, F: 2 });
  });

  it("puts the centre in the middle and each ring at its distance", () => {
    const { at } = layoutNeighbourhood("C", nodes, edges);
    expect(at.get("C")).toEqual({ x: 0, y: 0 });
    expect(ringOf(at.get("B")!)).toBeCloseTo(1);
    expect(ringOf(at.get("W")!)).toBeCloseTo(1);
    expect(ringOf(at.get("F")!)).toBeCloseTo(2);
  });

  it("keeps side-by-side neighbours from overlapping, and crops to what is drawn", () => {
    const layout = layoutNeighbourhood("C", nodes, edges);
    expect(Math.abs(layout.at.get("B")!.x - layout.at.get("C")!.x)).toBeGreaterThan(NODE_W);
    for (const p of layout.at.values()) {
      expect(p.x).toBeGreaterThan(layout.x);
      expect(p.x).toBeLessThan(layout.x + layout.width);
      expect(p.y).toBeGreaterThan(layout.y);
      expect(p.y).toBeLessThan(layout.y + layout.height);
    }
  });

  it("reads what the centre waits on first, on the left", () => {
    const { at } = layoutNeighbourhood("C", nodes, edges);
    expect(at.get("B")!.x).toBeLessThan(0);
    expect(at.get("W")!.x).toBeGreaterThan(0);
  });

  it("fans a second hop out beside the node that leads to it", () => {
    const { at } = layoutNeighbourhood("C", nodes, edges);
    expect(dist(at.get("F")!, at.get("B")!)).toBeLessThan(dist(at.get("F")!, at.get("W")!));
  });

  it("places every node, even one no edge reaches", () => {
    const { at } = layoutNeighbourhood("C", [...nodes, node("Lone")], edges);
    expect(at.has("Lone")).toBe(true);
  });
});

describe("arrows", () => {
  it("point from a dependency to what depends on it, and from a linker to what it links", () => {
    expect(arrowEnds(edge("C", "B", "blocked_by"))).toEqual({ tail: "B", head: "C" });
    expect(arrowEnds(edge("C", "E", "epic"))).toEqual({ tail: "C", head: "E" });
    expect(arrowEnds(edge("L", "C", "link"))).toEqual({ tail: "L", head: "C" });
  });
});

describe("edges between neighbours", () => {
  const center = { x: 0, y: 0 };
  it("stay straight when they touch the centre", () => {
    expect(bendOf({ x: -175, y: 0 }, center, true, center)).toBeNull();
  });

  it("bow away from the centre instead of running behind it", () => {
    const bend = bendOf({ x: -175, y: 0 }, { x: 175, y: 0 }, false, center)!;
    expect(Math.abs(bend.y)).toBeGreaterThanOrEqual(RING_Y);
    const outward = bendOf({ x: 100, y: 90 }, { x: 175, y: 0 }, false, center)!;
    expect(Math.hypot(outward.x, outward.y)).toBeGreaterThan(Math.hypot(137.5, 45));
  });
});

