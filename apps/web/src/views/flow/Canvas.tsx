// The canvas: a fixed window the diagram is panned and zoomed inside, with
// the finder, the story bar, the guide and the minimap laid over it.

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  Crosshair,
  HelpCircle,
  Maximize2,
  Minimize2,
  Minus,
  Plus,
  Search,
  Waypoints,
} from "lucide-react";
import { cn } from "../../lib/cn";
import { METRICS as M, detailAt, paintKeyOf, paintSlot } from "../../lib/flowgraph";
import { useViewOptions } from "../../lib/viewopts";
import { Finder } from "./Finder";
import { Guide } from "./Guide";
import { Minimap } from "./Minimap";
import { Story } from "./Story";
import { Edge, Ground, MARKERS, Node } from "./diagram";
import { useFlowModel } from "./model";

const MIN_SCALE = 0.25;

const MAX_SCALE = 2.4;

export interface View {
  s: number;
  x: number;
  y: number;
}

export function Canvas({
  model,
  onOpen,
}: {
  model: ReturnType<typeof useFlowModel>;
  onOpen: (id: string) => void;
}) {
  const { data, layout } = model;
  const { flow: opts, selectFlowNode, clearFlowLens } = useViewOptions();
  const host = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [view, setView] = useState<View>({ s: 1, x: 0, y: 0 });
  const [finding, setFinding] = useState(false);
  const [guiding, setGuiding] = useState(false);
  const [present, setPresent] = useState(false);
  // Intent trace: a one-hop preview under the pointer, before anyone commits
  // to a durable selection. It only speaks when nothing else is being read.
  const [hover, setHover] = useState<string | null>(null);
  const detail = detailAt(view.s);

  useLayoutEffect(() => {
    const element = host.current;
    if (element === null) return;
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setSize({ w: entry.contentRect.width, h: entry.contentRect.height });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const fitView = useCallback((): View => {
    if (layout === null || size.w === 0) return { s: 1, x: 0, y: 0 };
    // Never blow a small diagram up past life size: three nodes should not
    // fill a 27-inch screen just because they can.
    const s = Math.max(MIN_SCALE, Math.min(1, (size.w - 24) / layout.width, (size.h - 24) / layout.height));
    return { s, x: (size.w - layout.width * s) / 2, y: (size.h - layout.height * s) / 2 };
  }, [layout, size]);

  // Fit whenever the diagram or the viewport changes shape. The board's own
  // dimensions are the dependency, not its identity: a live refresh that
  // changes nothing about the layout must not throw the reader's view away.
  const shape = layout === null ? "" : `${layout.width}x${layout.height}`;
  useEffect(() => {
    if (shape === "" || size.w === 0) return;
    setView(fitView());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shape, size.w, size.h]);

  const centerOn = useCallback(
    (id: string) => {
      const at = layout?.node.get(id);
      if (at === undefined || size.w === 0) return;
      setView((v) => ({
        ...v,
        x: size.w / 2 - (at.x + M.nodeW / 2) * v.s,
        y: size.h / 2 - (at.y + M.nodeH / 2) * v.s,
      }));
    },
    [layout, size],
  );

  // Presentation stage: the whole app goes fullscreen and every piece of
  // chrome steps aside, so the diagram is the only thing on the screen.
  const togglePresent = useCallback(() => {
    const root = document.documentElement;
    if (!document.fullscreenElement) {
      void root.requestFullscreen?.().catch(() => undefined);
    } else {
      void document.exitFullscreen?.().catch(() => undefined);
    }
  }, []);
  useEffect(() => {
    // Leaving fullscreen with the browser's own Escape must put the chrome
    // back, so the flag follows the browser rather than leading it.
    const sync = () => {
      const on = Boolean(document.fullscreenElement);
      setPresent(on);
      document.documentElement.toggleAttribute("data-present", on);
    };
    document.addEventListener("fullscreenchange", sync);
    return () => {
      document.removeEventListener("fullscreenchange", sync);
      document.documentElement.removeAttribute("data-present");
    };
  }, []);

  // A selection made anywhere that asked to be centered — the finder, the
  // sidebar, the critical-path stepper — brings the node into view.
  useEffect(() => {
    if (opts.center > 0 && opts.selected !== null) centerOn(opts.selected);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [opts.center]);

  const zoomBy = useCallback(
    (factor: number, at?: { x: number; y: number }) => {
      setView((v) => {
        const s = Math.max(MIN_SCALE, Math.min(MAX_SCALE, v.s * factor));
        const anchor = at ?? { x: size.w / 2, y: size.h / 2 };
        // Keep whatever sits under the anchor exactly where it is.
        return {
          s,
          x: anchor.x - ((anchor.x - v.x) * s) / v.s,
          y: anchor.y - ((anchor.y - v.y) * s) / v.s,
        };
      });
    },
    [size],
  );

  // Wheel has to be a non-passive listener or the page scrolls with it.
  useEffect(() => {
    const element = host.current;
    if (element === null) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      if (event.ctrlKey || event.metaKey) {
        const box = element.getBoundingClientRect();
        zoomBy(Math.exp(-event.deltaY / 240), {
          x: event.clientX - box.left,
          y: event.clientY - box.top,
        });
      } else {
        setView((v) => ({ ...v, x: v.x - event.deltaX, y: v.y - event.deltaY }));
      }
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [zoomBy]);

  // Drag anywhere that is not a node pans the diagram.
  const drag = useRef<{ id: number; x: number; y: number } | null>(null);
  const onPointerDown = (event: React.PointerEvent) => {
    if ((event.target as Element).closest(".fnode") !== null) return;
    drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY };
    (event.currentTarget as Element).setPointerCapture(event.pointerId);
  };
  const onPointerMove = (event: React.PointerEvent) => {
    const at = drag.current;
    if (at === null || at.id !== event.pointerId) return;
    const dx = event.clientX - at.x;
    const dy = event.clientY - at.y;
    drag.current = { ...at, x: event.clientX, y: event.clientY };
    setView((v) => ({ ...v, x: v.x + dx, y: v.y + dy }));
  };
  const endDrag = (event: React.PointerEvent) => {
    if (drag.current?.id === event.pointerId) drag.current = null;
  };

  // Keys that belong to the diagram. The shell owns `/`, `c` and J/K; these
  // are the ones it leaves free.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      const typing =
        target !== null &&
        (target.isContentEditable ||
          ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
      if (event.key === "Escape") {
        // Unwind in the order things were opened, innermost first, so one
        // Escape never throws away more than the reader expects.
        if (finding) {
          event.preventDefault();
          setFinding(false);
        } else if (guiding) {
          event.preventDefault();
          setGuiding(false);
        } else if (!typing && (opts.selected !== null || opts.from !== null || opts.isolate.size > 0)) {
          event.preventDefault();
          clearFlowLens();
        }
        return;
      }
      if (typing) return;
      // Two shifted keys, handled before the plain-key guard: `?` is the
      // guide, `F` is the presentation stage. `f` stays find, because that
      // is the reflex, so the stage takes its shifted twin.
      if (event.key === "?") {
        event.preventDefault();
        setGuiding((open) => !open);
        return;
      }
      if (event.key === "F") {
        event.preventDefault();
        togglePresent();
        return;
      }
      if (event.shiftKey) return;
      if (event.key === "f") {
        event.preventDefault();
        setFinding(true);
      } else if (event.key === "0") {
        event.preventDefault();
        setView(fitView());
      } else if (event.key === "=" || event.key === "+") {
        event.preventDefault();
        zoomBy(1.2);
      } else if (event.key === "-") {
        event.preventDefault();
        zoomBy(1 / 1.2);
      } else if (event.key === "[") {
        event.preventDefault();
        model.stepPath(-1);
      } else if (event.key === "]") {
        event.preventDefault();
        model.stepPath(1);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    finding,
    guiding,
    fitView,
    zoomBy,
    model,
    opts.selected,
    opts.from,
    opts.isolate.size,
    clearFlowLens,
    togglePresent,
  ]);

  if (data === null || layout === null) return null;

  // The hover preview only speaks when the reader has not asked for
  // something louder; a lens or a probe already has the floor.
  const previewing =
    hover !== null && model.lit === null && model.graph !== null ? hover : null;
  const preview =
    previewing === null || model.graph === null
      ? null
      : new Set([
          previewing,
          ...(model.graph.in.get(previewing) ?? []),
          ...(model.graph.out.get(previewing) ?? []),
        ]);

  return (
    <div className={cn("fcanvas", present && "presenting")} ref={host}>
      <svg
        className="fsurface"
        width={size.w || 1}
        height={size.h || 1}
        role="img"
        aria-label={`Flow diagram: ${data.name ?? "all flows"}`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
      >
        <defs>
          <pattern id="wf-dots" width="24" height="24" patternUnits="userSpaceOnUse">
            <circle cx="1" cy="1" r="1" className="wf-c-dot" />
          </pattern>
          {(Object.keys(MARKERS) as Array<keyof typeof MARKERS>).map((k) => (
            <marker
              key={k}
              id={`wf-arrow-${k}`}
              markerWidth="10"
              markerHeight="7"
              refX="9"
              refY="3.5"
              orient="auto"
            >
              <polygon points="0 0, 10 3.5, 0 7" className={MARKERS[k]} />
            </marker>
          ))}
        </defs>
        <g transform={`translate(${view.x},${view.y}) scale(${view.s})`}>
          <Ground board={data} layout={layout} />
          {data.edges.map((e) => (
            <Edge
              key={`${e.from}>${e.to}`}
              e={e}
              layout={layout}
              main={model.mainEdges.has(`${e.from}>${e.to}`)}
              lit={
                model.litEdges !== null
                  ? model.litEdges.has(`${e.from}>${e.to}`)
                  : preview === null || (preview.has(e.from) && preview.has(e.to))
              }
            />
          ))}
          {data.nodes.map((n) => (
            <Node
              key={n.id}
              n={n}
              layout={layout}
              lit={model.lit !== null ? model.lit.has(n.id) : preview === null || preview.has(n.id)}
              role={
                n.id === opts.selected
                  ? "selected"
                  : n.id === opts.from || n.id === opts.to
                    ? "probe"
                    : model.upstream.has(n.id)
                      ? "upstream"
                      : model.downstream.has(n.id)
                        ? "downstream"
                        : null
              }
              paint={opts.paint}
              slot={paintSlot(model.legend, paintKeyOf(n, opts.paint))}
              detail={detail}
              onSelect={() => selectFlowNode(n.id === opts.selected ? null : n.id)}
              onOpen={() => onOpen(n.short_ref)}
              onHover={setHover}
            />
          ))}
        </g>
      </svg>

      {finding ? (
        <Finder
          nodes={data.nodes}
          onClose={() => setFinding(false)}
          onPick={(id) => {
            selectFlowNode(id, { center: true });
            setFinding(false);
          }}
        />
      ) : null}

      {guiding ? <Guide onClose={() => setGuiding(false)} board={data} /> : null}

      <Story model={model} />

      <Minimap
        data={data}
        layout={layout}
        view={view}
        size={size}
        lit={model.lit}
        paint={opts.paint}
        legend={model.legend}
        onGo={centerOn}
      />

      <div className="fnav" role="group" aria-label="Diagram view">
        <button type="button" onClick={() => setFinding(true)} title="Find a node (f)">
          <Search className="i" aria-hidden />
        </button>
        <button
          type="button"
          onClick={() => setGuiding((open) => !open)}
          title="What this screen can do (?)"
          aria-pressed={guiding}
        >
          <HelpCircle className="i" aria-hidden />
        </button>
        <button
          type="button"
          onClick={togglePresent}
          title={present ? "Leave the presentation stage (F)" : "Presentation stage (F)"}
          aria-pressed={present}
        >
          {present ? <Minimize2 className="i" aria-hidden /> : <Maximize2 className="i" aria-hidden />}
        </button>
        <button type="button" onClick={() => setView(fitView())} title="Fit the whole diagram (0)">
          <Crosshair className="i" aria-hidden />
        </button>
        {model.selected !== null ? (
          <button
            type="button"
            onClick={() => centerOn(model.selected!.id)}
            title="Center the selection"
          >
            <Waypoints className="i" aria-hidden />
          </button>
        ) : null}
        <button type="button" onClick={() => zoomBy(1 / 1.2)} title="Zoom out (-)">
          <Minus className="i" aria-hidden />
        </button>
        <span className="fpct">{Math.round(view.s * 100)}%</span>
        <button type="button" onClick={() => zoomBy(1.2)} title="Zoom in (+)">
          <Plus className="i" aria-hidden />
        </button>
      </div>
    </div>
  );
}
