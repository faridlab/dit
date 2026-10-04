// A request's Docs tab: what the spec says about the operation.

import type { MorseOperationDto, MorseSpecDto } from "../../../lib/types";

export function DocsPane({ spec, op }: { spec: MorseSpecDto; op: MorseOperationDto }) {
  return (
    <div className="mw-docs">
      <h3>{op.summary ?? op.operation_id}</h3>
      <dl>
        <dt>operationId</dt>
        <dd className="mw-mono">
          {spec.id}/{op.operation_id}
        </dd>
        <dt>method · path</dt>
        <dd className="mw-mono">
          {op.method} {op.path}
        </dd>
        <dt>tag</dt>
        <dd>{op.tag ?? "—"}</dd>
        <dt>parameters</dt>
        <dd>
          {op.params.length
            ? op.params.map((p) => (
                <span key={`${p.location}:${p.name}`} className="mw-chip mono">
                  {p.name} · {p.location}
                  {p.required ? " *" : ""}
                </span>
              ))
            : "none"}
        </dd>
        <dt>request body</dt>
        <dd>
          {op.body.length
            ? op.body.map((f) => (
                <span key={f.name} className="mw-chip mono">
                  {f.name}: {f.kind}
                  {f.required ? " *" : ""}
                </span>
              ))
            : "none"}
        </dd>
        <dt>responses</dt>
        <dd>
          {op.responses.map((r) => (
            <span key={r} className="mw-chip mono">
              {r}
            </span>
          ))}
        </dd>
        <dt>from</dt>
        <dd className="mw-mono">
          {spec.repo ? `${spec.repo}:` : ""}
          {spec.path} @ {spec.head?.slice(0, 7) ?? "—"}
        </dd>
      </dl>
      <p className="mw-hint">
        Read from the spec at HEAD. Nothing about this operation is copied into a DIT file. If the spec renames it,
        every scenario that uses it is reported <b>broken</b> by name.
      </p>
    </div>
  );
}
