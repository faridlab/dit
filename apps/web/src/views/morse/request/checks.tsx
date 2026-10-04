// The Expect and Capture tabs: what a response must hold, and the names
// later steps read from it.

import { AlertTriangle, Plus, X } from "lucide-react";
import { cn } from "../../../lib/cn";
import { isSelector } from "../../../lib/morse";
import type { MorseOperationDto, MorseStepDto } from "../../../lib/types";

export function ExpectPane({
  draft,
  op,
  onChange,
}: {
  draft: MorseStepDto;
  op: MorseOperationDto;
  onChange: (d: MorseStepDto) => void;
}) {
  const setCheck = (i: number, patch: Partial<MorseStepDto["checks"][number]>) =>
    onChange({ ...draft, checks: draft.checks.map((c, j) => (j === i ? { ...c, ...patch } : c)) });
  return (
    <>
      <table className="mw-kv">
        <tbody>
          <tr>
            <td className="ro" style={{ width: "28%" }}>
              status
            </td>
            <td>
              <input
                aria-label="Expected status"
                inputMode="numeric"
                value={draft.status ?? ""}
                placeholder="any"
                onChange={(e) => {
                  const n = Number(e.target.value.trim());
                  onChange({ ...draft, status: e.target.value.trim() && Number.isInteger(n) ? n : null });
                }}
              />
            </td>
            <td className="note" style={{ width: "30%" }}>
              spec lists {op.responses.join(", ") || "none"}
            </td>
          </tr>
        </tbody>
      </table>
      <table className="mw-kv" style={{ marginTop: 12 }}>
        <thead>
          <tr>
            <th style={{ width: "36%" }}>JSONPath</th>
            <th style={{ width: "20%" }}>Rule</th>
            <th>Value</th>
            <th className="rm" />
          </tr>
        </thead>
        <tbody>
          {draft.checks.map((c, i) => (
            <tr key={i}>
              <td>
                <input aria-label={`check ${i + 1} path`} value={c.path} placeholder="$.data.id" onChange={(e) => setCheck(i, { path: e.target.value })} />
              </td>
              <td>
                <select aria-label={`check ${i + 1} rule`} value={c.rule} onChange={(e) => setCheck(i, { rule: e.target.value })}>
                  <option value="exists">exists</option>
                  <option value="equals">equals</option>
                </select>
              </td>
              <td>
                <input
                  aria-label={`check ${i + 1} value`}
                  value={c.value}
                  disabled={c.rule === "exists"}
                  placeholder={c.rule === "exists" ? "—" : "literal or {{name}}"}
                  onChange={(e) => setCheck(i, { value: e.target.value })}
                />
              </td>
              <td className="rm">
                <button
                  type="button"
                  className="mw-ib"
                  title="Remove"
                  onClick={() => onChange({ ...draft, checks: draft.checks.filter((_, j) => j !== i) })}
                >
                  <X className="i" aria-hidden />
                </button>
              </td>
            </tr>
          ))}
          <tr>
            <td colSpan={4}>
              <button
                type="button"
                className="mw-btn sm"
                style={{ margin: 6 }}
                onClick={() => onChange({ ...draft, checks: [...draft.checks, { path: "", rule: "exists", value: "" }] })}
              >
                <Plus className="i" aria-hidden />
                Add check
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <p className="mw-hint">
        This is where Postman has test scripts. A check compares with a literal or a bound name, and that is all —
        there is no expression language, because a pulled file that runs code is code execution by pull request.
      </p>
    </>
  );
}

export function CapturePane({ draft, onChange }: { draft: MorseStepDto; onChange: (d: MorseStepDto) => void }) {
  const set = (i: number, patch: Partial<MorseStepDto["capture"][number]>) =>
    onChange({ ...draft, capture: draft.capture.map((c, j) => (j === i ? { ...c, ...patch } : c)) });
  const bad = draft.capture.some((c) => c.name && c.from && !isSelector(c.from));
  return (
    <>
      <table className="mw-kv">
        <thead>
          <tr>
            <th style={{ width: "30%" }}>Name</th>
            <th>From</th>
            <th className="rm" />
          </tr>
        </thead>
        <tbody>
          {draft.capture.map((c, i) => (
            <tr key={i} className={cn(c.from && !isSelector(c.from) && "err")}>
              <td>
                <input aria-label={`capture ${i + 1} name`} value={c.name} placeholder="party_id" onChange={(e) => set(i, { name: e.target.value })} />
              </td>
              <td>
                <input
                  aria-label={`capture ${i + 1} source`}
                  value={c.from}
                  placeholder="$.data.id · header:Location · status"
                  onChange={(e) => set(i, { from: e.target.value })}
                />
              </td>
              <td className="rm">
                <button
                  type="button"
                  className="mw-ib"
                  title="Remove"
                  onClick={() => onChange({ ...draft, capture: draft.capture.filter((_, j) => j !== i) })}
                >
                  <X className="i" aria-hidden />
                </button>
              </td>
            </tr>
          ))}
          <tr>
            <td colSpan={3}>
              <button
                type="button"
                className="mw-btn sm"
                style={{ margin: 6 }}
                onClick={() => onChange({ ...draft, capture: [...draft.capture, { name: "", from: "" }] })}
              >
                <Plus className="i" aria-hidden />
                Add capture
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      {bad ? (
        <div className="mw-errline">
          <AlertTriangle className="i" aria-hidden />
          <span>
            A capture reads one of exactly three things: a JSONPath (<code>$.…</code>), a header (
            <code>header:Name</code>) or <code>status</code>.
          </span>
        </div>
      ) : (
        <p className="mw-hint">
          Later steps read a captured value as <code>{"{{name}}"}</code>. The value stays with the run and is never
          shown here or stored.
        </p>
      )}
    </>
  );
}
