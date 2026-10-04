// The minimap, drawn only when the viewport cannot hold the whole board.

import { cn } from "../../lib/cn";
import {
  type FlowLayout,
  METRICS as M,
  paintKeyOf,
  paintSlot,
  semanticOf,
} from "../../lib/flowgraph";
import type { FlowBoardDto } from "../../lib/types";
import type { FlowPaint } from "../../lib/viewopts";
import type { View } from "./Canvas";

export function Minimap({
  data,
  layout,
  view,
  size,
  lit,
  paint,
  legend,
  onGo,
}: {
  data: FlowBoardDto;
  layout: FlowLayout;
  view: View;
  size: { w: number; h: number };
  lit: ReadonlySet<string> | null;
  paint: FlowPaint;
  legend: Array<{ key: string; count: number }>;
  onGo: (id: string) => void;
}) {
  const box = { w: 172, h: 108 };
  const scale = Math.min(box.w / layout.width, box.h / layout.height);
  const w = layout.width * scale;
  const h = layout.height * scale;
  // Where the viewport currently sits over the diagram, in map units.
  const port = {
    x: (-view.x / view.s) * scale,
    y: (-view.y / view.s) * scale,
    w: (size.w / view.s) * scale,
    h: (size.h / view.s) * scale,
  };
  // A map that shows the whole diagram at once is not telling the reader
  // anything they cannot already see.
  if (port.w >= w && port.h >= h) return null;

  const jump = (event: React.MouseEvent<SVGSVGElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const x = (event.clientX - rect.left) / scale;
    const y = (event.clientY - rect.top) / scale;
    // Jump to whichever node the click lands nearest.
    let best: { id: string; d: number } | null = null;
    for (const n of data.nodes) {
      const at = layout.node.get(n.id);
      if (at === undefined) continue;
      const dx = at.x + M.nodeW / 2 - x;
      const dy = at.y + M.nodeH / 2 - y;
      const d = dx * dx + dy * dy;
      if (best === null || d < best.d) best = { id: n.id, d };
    }
    if (best !== null) onGo(best.id);
  };

  return (
    <div className="fmap" aria-hidden>
      <svg width={w} height={h} onClick={jump}>
        {data.nodes.map((n) => {
          const at = layout.node.get(n.id);
          if (at === undefined) return null;
          return (
            <rect
              key={n.id}
              x={at.x * scale}
              y={at.y * scale}
              width={Math.max(2, M.nodeW * scale)}
              height={Math.max(2, M.nodeH * scale)}
              rx={1}
              className={cn(
                paint === "state"
                  ? `wf-c-${semanticOf(n)}`
                  : `wf-p-${paintSlot(legend, paintKeyOf(n, paint))}`,
                lit !== null && !lit.has(n.id) && "dim",
              )}
            />
          );
        })}
        <rect
          x={port.x}
          y={port.y}
          width={Math.min(w, port.w)}
          height={Math.min(h, port.h)}
          className="fmap-port"
        />
      </svg>
    </div>
  );
}
