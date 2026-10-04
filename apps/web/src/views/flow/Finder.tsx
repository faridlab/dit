// Find a node by number, short ref or words, and take the view to it.

import { useMemo, useState } from "react";
import { Search, X } from "lucide-react";
import { cn } from "../../lib/cn";
import { searchNodes, semanticOf } from "../../lib/flowgraph";
import type { FlowNodeDto } from "../../lib/types";

export function Finder({
  nodes,
  onPick,
  onClose,
}: {
  nodes: readonly FlowNodeDto[];
  onPick: (id: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const hits = useMemo(() => searchNodes(nodes, query).slice(0, 8), [nodes, query]);
  const at = Math.min(cursor, Math.max(0, hits.length - 1));

  return (
    <div className="ffind">
      <div className="ffind-row">
        <Search className="i" aria-hidden />
        <input
          autoFocus
          className="ffind-input"
          placeholder="Find a node by title or #number…"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setCursor(0);
          }}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setCursor((c) => Math.min(hits.length - 1, c + 1));
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setCursor((c) => Math.max(0, c - 1));
            } else if (event.key === "Enter") {
              event.preventDefault();
              const hit = hits[at];
              if (hit !== undefined) onPick(hit.id);
            }
          }}
        />
        <button type="button" onClick={onClose} title="Close (Esc)">
          <X className="i" aria-hidden />
        </button>
      </div>
      {hits.length > 0 ? (
        <ul className="ffind-list">
          {hits.map((hit, i) => (
            <li key={hit.id}>
              <button
                type="button"
                className={cn("ffind-hit", i === at && "on")}
                onMouseEnter={() => setCursor(i)}
                onClick={() => onPick(hit.id)}
              >
                <i className={cn("nd", semanticOf(hit))} aria-hidden />
                <span className="t">{hit.title}</span>
                <span className="r">{hit.number !== null ? `#${hit.number}` : hit.short_ref}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : query.trim() !== "" ? (
        <p className="ffind-empty">Nothing on this board matches.</p>
      ) : null}
    </div>
  );
}
