// The diagram guide: what this screen can do, in one place.

import { X } from "lucide-react";
import type { FlowBoardDto } from "../../lib/types";

const GUIDE: Array<[string, string, string]> = [
  ["f", "Find a node", "by title or #number, then jump to it"],
  ["click", "Trace a node", "lights everything it waits on and everything waiting on it"],
  ["From / To", "Trace a route", "pick two nodes in the sidebar to see the chain between them"],
  ["[ ]", "Walk the critical path", "step through what decides when this flow lands"],
  ["legend", "Isolate a colour", "click a swatch to dim everything else"],
  ["0 − +", "Move the view", "fit, zoom, or drag anywhere to pan"],
  ["F", "Presentation stage", "fullscreen, chrome hidden"],
  ["Esc", "Step back out", "closes the innermost thing first"],
];

/** What this screen can do, in one place — archify's diagram guide. Facts
 *  about the board on screen, not a manual. */
export function Guide({ board, onClose }: { board: FlowBoardDto; onClose: () => void }) {
  const hops = Math.max(0, board.main_path.length - 1);
  return (
    <div className="fguide" role="dialog" aria-modal="false" aria-label="What this screen can do">
      <div className="fguide-head">
        <span className="eyebrow">Reading this diagram</span>
        <button type="button" onClick={onClose} title="Close (Esc or ?)">
          <X className="i" aria-hidden />
        </button>
      </div>
      <p className="fguide-facts mono">
        {board.nodes.length} nodes · {board.edges.length} arrows · {board.stages} stages ·{" "}
        {hops}-hop critical path
      </p>
      <ul className="fguide-list">
        {GUIDE.map(([key, title, detail]) => (
          <li key={title}>
            <kbd>{key}</kbd>
            <span className="t">
              <strong>{title}</strong>
              {detail}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
