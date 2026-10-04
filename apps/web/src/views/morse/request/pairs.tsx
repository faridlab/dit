// The Params and Headers tabs: name-value rows over one shared table.

import { Lock, Plus, ShieldAlert, X } from "lucide-react";
import { cn } from "../../../lib/cn";
import type { MorseOperationDto, MorsePairDto, MorseStepDto } from "../../../lib/types";

export function PairTable({
  head,
  rows,
  onRows,
  placeholderKey,
  placeholderValue,
  errRows = [],
  addLabel,
}: {
  head: string;
  rows: MorsePairDto[];
  onRows: (rows: MorsePairDto[]) => void;
  placeholderKey: string;
  placeholderValue: string;
  errRows?: number[];
  addLabel: string;
}) {
  const set = (i: number, patch: Partial<MorsePairDto>) =>
    onRows(rows.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  return (
    <table className="mw-kv">
      <thead>
        <tr>
          <th style={{ width: "34%" }}>{head}</th>
          <th>Value</th>
          <th className="rm" />
        </tr>
      </thead>
      <tbody>
        {rows.map((r, i) => (
          <tr key={i} className={cn(errRows.includes(i) && "err")}>
            <td>
              <input
                aria-label={`${head} ${i + 1} name`}
                value={r.key}
                placeholder={placeholderKey}
                onChange={(e) => set(i, { key: e.target.value })}
              />
            </td>
            <td>
              <input
                aria-label={`${head} ${i + 1} value`}
                value={r.value}
                placeholder={placeholderValue}
                onChange={(e) => set(i, { value: e.target.value })}
              />
            </td>
            <td className="rm">
              <button type="button" className="mw-ib" title="Remove" onClick={() => onRows(rows.filter((_, j) => j !== i))}>
                <X className="i" aria-hidden />
              </button>
            </td>
          </tr>
        ))}
        <tr>
          <td colSpan={3}>
            <button type="button" className="mw-btn sm" style={{ margin: 6 }} onClick={() => onRows([...rows, { key: "", value: "" }])}>
              <Plus className="i" aria-hidden />
              {addLabel}
            </button>
          </td>
        </tr>
      </tbody>
    </table>
  );
}

export function ParamsPane({
  draft,
  op,
  onParams,
  onQuery,
}: {
  draft: MorseStepDto;
  op: MorseOperationDto;
  onParams: (p: MorsePairDto[]) => void;
  onQuery: (p: MorsePairDto[]) => void;
}) {
  return (
    <>
      {draft.params.length ? (
        <table className="mw-kv" style={{ marginBottom: 12 }}>
          <thead>
            <tr>
              <th style={{ width: "28%" }}>Path parameter</th>
              <th>Value</th>
              <th style={{ width: "26%" }}>Description</th>
            </tr>
          </thead>
          <tbody>
            {draft.params.map((p, i) => (
              <tr key={p.key}>
                <td className="ro">
                  {p.key}
                  <span className="reqd">*</span>
                </td>
                <td>
                  <input
                    aria-label={`path parameter ${p.key}`}
                    value={p.value}
                    placeholder={`{{${p.key}}} or a literal`}
                    onChange={(e) => onParams(draft.params.map((q, j) => (j === i ? { ...q, value: e.target.value } : q)))}
                  />
                </td>
                <td className="note">in path · required</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}
      <PairTable
        head="Query"
        rows={draft.query}
        onRows={onQuery}
        placeholderKey="key"
        placeholderValue="value or {{name}}"
        addLabel="Add query parameter"
      />
      <p className="mw-hint">
        {draft.params.length
          ? "Each value goes into the path percent-encoded, so a captured ../admin stays one segment. An empty path parameter is refused before anything is sent."
          : `${op.method} ${op.path} takes no path parameters.`}
      </p>
    </>
  );
}

export function HeadersPane({
  draft,
  secret,
  onHeaders,
}: {
  draft: MorseStepDto;
  secret: number[];
  onHeaders: (p: MorsePairDto[]) => void;
}) {
  const hasAuth = draft.headers.some((h) => h.key.toLowerCase() === "authorization");
  return (
    <>
      <PairTable
        head="Header"
        rows={draft.headers}
        onRows={onHeaders}
        placeholderKey="Header"
        placeholderValue="value or {{name}}"
        errRows={secret}
        addLabel="Add header"
      />
      {!hasAuth ? (
        <button
          type="button"
          className="mw-btn sm"
          style={{ marginTop: 8 }}
          onClick={() => onHeaders([...draft.headers, { key: "Authorization", value: "Bearer {{token}}" }])}
        >
          <Lock className="i" aria-hidden />
          Add Authorization: Bearer {"{{token}}"}
        </button>
      ) : null}
      {secret.length ? (
        <div className="mw-errline">
          <ShieldAlert className="i" aria-hidden />
          <span>
            This looks like a real credential written out. It would stay in git history for good, so Save is blocked.
            Put the value in <code>.dit/morse.local.yaml</code> and write <code>Bearer {"{{token}}"}</code>. You can
            still Send.
          </span>
        </div>
      ) : (
        <p className="mw-hint">
          Use <code>{"{{name}}"}</code> for anything secret. The environment or an earlier step fills it in; the value
          is never written into the repo.
        </p>
      )}
    </>
  );
}
