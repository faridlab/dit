// The legend, which is a filter and a lens at once.

import { Palette } from "lucide-react";
import { cn } from "../../lib/cn";
import { FLOW_PAINTS, type FlowPaint, useViewOptions } from "../../lib/viewopts";

const STATE_LABELS: Record<string, string> = {
  ready: "ready",
  doing: "in flight",
  blocked: "blocked",
  done: "done",
};

const PAINT_LABELS: Record<FlowPaint, string> = {
  state: "state",
  lane: "lane",
  type: "type",
  priority: "priority",
};

/** The legend is a filter and a lens at once, the way archify's is: it says
 *  what the colours currently mean, lets that be changed, and clicking a
 *  swatch isolates it. Every dimension it offers is already in the data. */
export function FlowLegend({ legend }: { legend: Array<{ key: string; count: number }> }) {
  const { flow: opts, toggleFlowIsolate, setFlowPaint } = useViewOptions();
  return (
    <footer className="wfoot">
      <span className="legend">
        <span className="lens" role="group" aria-label="Colour by">
          <Palette className="i" aria-hidden />
          {FLOW_PAINTS.map((paint) => (
            <button
              key={paint}
              type="button"
              className={cn("lensb", opts.paint === paint && "on")}
              aria-pressed={opts.paint === paint}
              onClick={() => setFlowPaint(paint)}
              title={`Colour the nodes by ${PAINT_LABELS[paint]}`}
            >
              {PAINT_LABELS[paint]}
            </button>
          ))}
        </span>
        {legend.map((row, i) => (
          <button
            key={row.key}
            type="button"
            className={cn("ndb", opts.isolate.has(row.key) && "on")}
            aria-pressed={opts.isolate.has(row.key)}
            onClick={() => toggleFlowIsolate(row.key)}
            title={`Show only ${row.key}`}
          >
            <i
              className={cn("nd", opts.paint === "state" ? row.key : `p${i % 8}`)}
              aria-hidden
            />
            {opts.paint === "state" ? (STATE_LABELS[row.key] ?? row.key) : row.key}
            <span className="ct">{row.count}</span>
          </button>
        ))}
        · arrows
        <i className="sw" /> in flight
        <i className="sw dashed" /> through the gate
        <i className="sw broken" /> cancelled/gone
        <i className="sw emph" /> critical path
        · <span className="mono">?</span> for everything this screen can do
      </span>
    </footer>
  );
}
