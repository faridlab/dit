// The Flow screen (ADR 0019): an orchestration rendered as a diagram —
// issues as nodes on a computed stage grid, `blocked_by` as orthogonal
// edges, lanes as horizontal bands, the critical path emphasized.
//
// The visual language is archify's, ported from its generated artifacts
// (github.com/tt-a1i/archify), not re-imagined: dotted ground grid, dashed
// lane bands labelled "01 / Name" top-left, stage rails running the whole
// height under mask-chip captions, nodes as an opaque mask rect under a
// semantic fill/stroke pair (ready=green, in-flight=cyan, blocked=rose,
// done=slate) with a status sigil, wrapped label and sublabel, and
// orthogonal edges with per-variant arrowheads (default, emphasis for the
// critical path, dashed for satisfied, rose-dashed for broken).
//
// What archify's artifacts do beyond drawing is the point of this screen,
// and it is ported too: the diagram is a thing you read, not a picture. It
// pans and zooms and fits, it has a minimap, `f` finds a node by name or
// number, selecting a node lights its whole dependency reach and dims the
// rest, two picks trace the route between them, and the legend isolates a
// colour. The selection itself lives in the view options, so the sidebar's
// Flow section is looking at the same thing the canvas is.
//
// Everything on screen is derived server-side and never written back; the
// screen is read-only, live on any process's write.

import { useEffect, useMemo, useRef } from "react";
import { AlertTriangle, Waypoints } from "lucide-react";
import { ErrorBox, Loading } from "../components/states";
import { cn } from "../lib/cn";
import { useRegisterPeekList } from "../lib/peeklist";
import { replaceRoute, useRoute } from "../lib/router";
import type { FlowShapeProblemDto } from "../lib/types";
import { ALL_FLOWS, FLOW_PAINTS, useViewOptions } from "../lib/viewopts";
import { Canvas } from "./flow/Canvas";
import { FlowLegend } from "./flow/Legend";
import { useFlowModel } from "./flow/model";

export function FlowView({ onOpen }: { onOpen: (id: string) => void }) {
  const model = useFlowModel();
  const { flow: opts, setFlow, applyFlowReading } = useViewOptions();
  const { flows, board, data } = model;
  useFlowUrl(opts, applyFlowReading);

  // J/K behind an open panel walks what is pickable here: the ready nodes,
  // in the order the diagram draws them.
  useRegisterPeekList(
    useMemo(
      () =>
        (data?.nodes ?? [])
          .filter((n) => n.readiness === "ready")
          .map((n) => n.short_ref),
      [data],
    ),
  );

  if (flows.isPending || (board.isPending && flows.data)) {
    return <Loading label="Loading flow…" className="flex-1" />;
  }
  if (flows.isError) {
    return (
      <ErrorBox
        error={flows.error}
        title="Could not load the flows"
        onRetry={() => void flows.refetch()}
      />
    );
  }
  if ((flows.data ?? []).length === 0) {
    return (
      <div className="wflow">
        <div className="ftitle">
          <Waypoints className="i" aria-hidden />
          Flows
        </div>
        <p className="empty" style={{ padding: "18px 4px" }}>
          No flows yet. An orchestration exists the moment an issue joins it:
          <br />
          <span className="mono">dit issue set '#12' flows=launch</span>
          <br />
          One issue may join several flows at once; dependencies
          (<span className="mono">blocked_by</span>) become the arrows.
        </p>
      </div>
    );
  }
  if (board.isError) {
    return (
      <ErrorBox
        error={board.error}
        title="Could not load the flow diagram"
        onRetry={() => void board.refetch()}
      />
    );
  }

  const hops = Math.max(0, model.mainPath.length - 1);
  const ready = (data?.nodes ?? []).filter((n) => n.readiness === "ready").length;

  return (
    <div className="wflow">
      <div className="fhead">
        <div className="ftitle">
          <Waypoints className="i" aria-hidden />
          {data?.name ?? "all flows"}
          <span className="sub">
            {data
              ? `${data.nodes.length} nodes · ${data.stages} stages · ${hops}-hop critical path · ${ready} ready`
              : ""}
          </span>
        </div>
        <div className="seg" role="group" aria-label="Flow">
          {flows.data?.map((f) => (
            <button
              key={f.name}
              type="button"
              className={cn("actf", opts.flow === f.name && "on")}
              aria-pressed={opts.flow === f.name}
              onClick={() => setFlow(f.name)}
              title={`Show the ${f.name} flow`}
            >
              {f.name}
              <span className="cnt">{f.issues}</span>
            </button>
          ))}
          <button
            type="button"
            className={cn("actf", opts.flow === ALL_FLOWS && "on")}
            aria-pressed={opts.flow === ALL_FLOWS}
            onClick={() => setFlow(ALL_FLOWS)}
            title="Every flow's members together"
          >
            all
          </button>
        </div>
      </div>
      {data?.shape_problem ? <ShapeProblem problem={data.shape_problem} /> : null}
      {data ? <Canvas model={model} onOpen={onOpen} /> : null}
      <FlowLegend legend={model.legend} />
    </div>
  );
}

/** The reading in the address bar. A link to this screen should reopen what
 *  the sender was looking at — which flow, which node, the traced route, the
 *  isolated colour — so it can be pasted into a thread and answered. The URL
 *  is hydrated once on arrival and mirrored afterwards; mirroring replaces
 *  the history entry rather than pushing, so Back still means "the previous
 *  screen", not "the previous click on this one". */
function useFlowUrl(
  opts: ReturnType<typeof useViewOptions>["flow"],
  apply: ReturnType<typeof useViewOptions>["applyFlowReading"],
) {
  const route = useRoute();
  const hydrated = useRef(false);

  useEffect(() => {
    if (hydrated.current || route.name !== "flow") return;
    hydrated.current = true;
    const [from = null, to = null] = (route.r ?? "").split("~");
    const paint = FLOW_PAINTS.find((p) => p === route.paint) ?? null;
    const isolate = (route.k ?? "").split(",").filter((k) => k.length > 0);
    // Only what the link actually carries is applied; the rest keeps
    // whatever this session was already showing.
    apply({
      ...(route.f !== null && route.f !== undefined ? { flow: route.f } : {}),
      ...(route.n ? { selected: route.n, center: Date.now() } : {}),
      ...(from ? { from } : {}),
      ...(to ? { to } : {}),
      ...(isolate.length > 0 ? { isolate: new Set(isolate) } : {}),
      ...(paint !== null ? { paint } : {}),
    });
  }, [route, apply]);

  const openIssue = route.name === "flow" ? (route.issue ?? null) : null;
  useEffect(() => {
    if (!hydrated.current || route.name !== "flow") return;
    replaceRoute({
      name: "flow",
      issue: openIssue,
      f: opts.flow === ALL_FLOWS ? null : opts.flow,
      n: opts.selected,
      r: opts.from !== null && opts.to !== null ? `${opts.from}~${opts.to}` : null,
      k: opts.isolate.size > 0 ? [...opts.isolate].join(",") : null,
      paint: opts.paint === "state" ? null : opts.paint,
    });
  }, [opts, route.name, openIssue]);
}

/** A fence that is there and unreadable. The diagram is still drawn — a
 *  typo in one document must never cost someone their diagram — so this
 *  says what is wrong and exactly where, above it. */
function ShapeProblem({ problem }: { problem: FlowShapeProblemDto }) {
  return (
    <div className="fproblem" role="status">
      <AlertTriangle className="i" aria-hidden />
      <span className="t">
        <strong>
          {problem.path}:{problem.line}
        </strong>
        {problem.detail} — the phases in that fence are being ignored; the columns below are
        computed from <span className="mono">blocked_by</span> instead.
      </span>
    </div>
  );
}
