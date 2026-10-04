// The Flow screen's model: the board, its layout and the reading the
// canvas and the sidebar's Flow section both draw from.

import { useCallback, useMemo } from "react";
import {
  buildGraph,
  chainEdges,
  layoutBoard,
  paintKeyOf,
  paintLegend,
  reach,
  routeBetween,
  storyChapters,
} from "../../lib/flowgraph";
import { useFlowBoard, useFlows } from "../../lib/queries";
import { useViewOptions } from "../../lib/viewopts";

/** Everything both the canvas and the sidebar's Flow section read. The board
 *  is fetched once and shared by react-query; every set below it is derived
 *  from `nodes` + `edges` and nothing is stored. */
export function useFlowModel() {
  const { flow: opts, selectFlowNode } = useViewOptions();
  const flows = useFlows();
  const board = useFlowBoard(opts.flow);
  const data = board.data ?? null;

  const graph = useMemo(() => (data ? buildGraph(data) : null), [data]);
  const layout = useMemo(() => (data ? layoutBoard(data) : null), [data]);

  // The legend for whichever dimension the colours currently mean.
  const legend = useMemo(
    () => (data ? paintLegend(data.nodes, opts.paint) : []),
    [data, opts.paint],
  );

  // The guided reading, derived: the fence's phases when there is one, the
  // critical path when there is not. Nobody authors a chapter list.
  const chapters = useMemo(() => (data ? storyChapters(data) : []), [data]);
  const chapter =
    opts.chapter === null ? null : (chapters[opts.chapter] ?? null);

  const mainPath = data?.main_path ?? [];
  const mainEdges = useMemo(() => chainEdges(mainPath), [mainPath]);

  const selected = opts.selected !== null ? (graph?.node.get(opts.selected) ?? null) : null;
  const upstream = useMemo(
    () => (graph && selected ? reach(graph, selected.id, "up") : new Set<string>()),
    [graph, selected],
  );
  const downstream = useMemo(
    () => (graph && selected ? reach(graph, selected.id, "down") : new Set<string>()),
    [graph, selected],
  );

  // The route probe: two picks, the chain of dependencies that joins them.
  const route = useMemo(() => {
    if (!graph || opts.from === null || opts.to === null) return null;
    return routeBetween(graph, opts.from, opts.to);
  }, [graph, opts.from, opts.to]);
  const routeEdges = useMemo(() => chainEdges(route ?? []), [route]);

  // What draws lit. Null means "everything" — the diagram at rest. The
  // probe wins over the lens, and the lens over the legend, because that is
  // the order the reader asked for them.
  const lit = useMemo<ReadonlySet<string> | null>(() => {
    if (route !== null) return new Set(route);
    if (selected !== null) return new Set([selected.id, ...upstream, ...downstream]);
    if (chapter !== null) return new Set(chapter.focus);
    if (opts.isolate.size > 0 && data !== null) {
      return new Set(
        data.nodes.filter((n) => opts.isolate.has(paintKeyOf(n, opts.paint))).map((n) => n.id),
      );
    }
    return null;
  }, [route, selected, chapter, upstream, downstream, opts.isolate, opts.paint, data]);

  const litEdges = useMemo<ReadonlySet<string> | null>(() => {
    if (route !== null) return routeEdges;
    if (lit === null || data === null) return null;
    return new Set(
      data.edges.filter((e) => lit.has(e.from) && lit.has(e.to)).map((e) => `${e.from}>${e.to}`),
    );
  }, [route, routeEdges, lit, data]);

  // Stepping the critical path: where the selection sits on it, if at all.
  const pathIndex = selected === null ? -1 : mainPath.indexOf(selected.id);
  const stepPath = useCallback(
    (delta: -1 | 1) => {
      if (mainPath.length === 0) return;
      const next = pathIndex === -1 ? (delta === 1 ? 0 : mainPath.length - 1) : pathIndex + delta;
      const id = mainPath[Math.max(0, Math.min(mainPath.length - 1, next))];
      if (id !== undefined) selectFlowNode(id, { center: true });
    },
    [mainPath, pathIndex, selectFlowNode],
  );

  return {
    flows,
    board,
    data,
    graph,
    layout,
    legend,
    chapters,
    chapter,
    mainPath,
    mainEdges,
    selected,
    upstream,
    downstream,
    route,
    lit,
    litEdges,
    pathIndex,
    stepPath,
  };
}
