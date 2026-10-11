// One request: an operation drafted in a tab, or a step of a scenario.
//
// The same editor serves both, and they differ only in where an edit goes.
// An operation's draft lives in this browser until "Save to scenario" writes
// it into a fence; a step's edit is written back to its fence after a pause,
// one commit per pause, like a document (ADR 0023).
//
// What the response panel shows is what crosses the boundary: status, time,
// size, whether each check held, and the *names* of what was captured. The
// body and the captured values stay with the server (§20.7), and the panel
// hands over the terminal command that prints them.

import { useEffect, useRef } from "react";
import {
  AlertTriangle,
  ChevronRight,
  Code2,
  Copy,
  GitCommitHorizontal,
  Layers,
  Play,
  Save,
} from "lucide-react";
import { cn } from "../../lib/cn";
import {
  type InlineDef,
  METHODS,
  bodyKind,
  pathSegments,
  requestProblem,
  secretHeaders,
  stepPreview,
  syncPathParams,
} from "../../lib/morse";
import type {
  MorseEnvDto,
  MorseOperationDto,
  MorsePairDto,
  MorseRunDto,
  MorseSpecDto,
  MorseStepDto,
} from "../../lib/types";
import { Banner, copyText } from "./common";
import { OperationPicker } from "./request/OperationPicker";
import { ResponsePanel } from "./request/ResponsePanel";
import { BodyPane } from "./request/body";
import { CapturePane, ExpectPane } from "./request/checks";
import { DocsPane } from "./request/docs";
import { HeadersPane, ParamsPane } from "./request/pairs";

export type RunState =
  | { state: "pending" }
  | { state: "done"; run: MorseRunDto }
  | { state: "error"; message: string };

export type SaveState = { state: "saved" | "saving" | "editing" } | { state: "error"; message: string };

type Sub = "docs" | "params" | "headers" | "body" | "expect" | "capture";

const SUBS: { id: Sub; label: string }[] = [
  { id: "docs", label: "Docs" },
  { id: "params", label: "Params" },
  { id: "headers", label: "Headers" },
  { id: "body", label: "Body" },
  { id: "expect", label: "Expect" },
  { id: "capture", label: "Capture" },
];

export function RequestTab({
  kind,
  draft,
  onChange,
  sub,
  onSub,
  spec,
  op,
  env,
  envName,
  result,
  onSend,
  onSave,
  save,
  scenario,
  capturedEarlier,
  editable,
  fence,
  showFence,
  onToggleFence,
  inline,
}: {
  kind: "op" | "step" | "req";
  draft: MorseStepDto;
  onChange: (next: MorseStepDto) => void;
  sub: Sub;
  onSub: (sub: Sub) => void;
  spec: MorseSpecDto | undefined;
  op: MorseOperationDto | undefined;
  env: MorseEnvDto | null;
  envName: string | null;
  result: RunState | undefined;
  /** Absent on a team server (ADR 0037): it sends nothing. */
  onSend?: () => void;
  onSave?: () => void;
  save?: SaveState;
  scenario?: { name: string; doc: string };
  /** Names an earlier step of the scenario captures — not there when one
   *  step is sent on its own. */
  capturedEarlier: string[];
  editable: boolean;
  fence: string;
  showFence: boolean;
  onToggleFence: () => void;
  /** A request no spec describes (ADR 0027): its method, path and the spec
   *  whose server it goes to are edited in the address bar. */
  inline?: {
    def: InlineDef;
    specs: MorseSpecDto[];
    onChange: (def: InlineDef) => void;
  };
}) {
  const secret = secretHeaders(draft);
  const sendRef = useRef(onSend);
  sendRef.current = onSend;
  const saveRef = useRef(onSave);
  saveRef.current = onSave;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.key === "Enter") {
        e.preventDefault();
        sendRef.current?.();
      } else if (mod && e.key.toLowerCase() === "s" && saveRef.current) {
        e.preventDefault();
        saveRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!op || !spec) {
    return (
      <div className="mw-page">
        <Banner tone="crit" icon={<AlertTriangle className="i" aria-hidden />}>
          <code>{draft.operation ?? draft.request}</code> is not an operation the spec describes at HEAD, so there is
          nothing to send. {scenario ? <>Point the step at one that exists in its fence, in {scenario.doc}.</> : null}
        </Banner>
      </div>
    );
  }

  const base = env?.server ?? (spec.servers[0]?.url.includes("://") ? spec.servers[0].url : null);
  const counts: Partial<Record<Sub, number>> = {
    params: draft.params.length + draft.query.filter((q) => q.key).length,
    headers: draft.headers.filter((h) => h.key).length,
    expect: (draft.status ? 1 : 0) + draft.checks.filter((c) => c.path).length,
    capture: draft.capture.filter((c) => c.name).length,
  };
  const setPairs = (field: "params" | "query" | "headers", pairs: MorsePairDto[]) =>
    onChange({ ...draft, [field]: pairs });

  return (
    <div className="mw-req">
      <div className="mw-req-h">
        <div className="mw-crumb">
          <Layers className="i" aria-hidden />
          <span>{spec.id}</span>
          <ChevronRight className="i" aria-hidden />
          <span>{op.tag ?? "untagged"}</span>
          <ChevronRight className="i" aria-hidden />
          <b>{op.summary ?? op.operation_id}</b>
          {kind === "step" && editable && draft.operation ? (
            <OperationPicker
              spec={spec}
              current={op.operation_id}
              onPick={(picked) =>
                onChange(
                  syncPathParams(
                    { ...draft, operation: `${spec.id}/${picked.operation_id}`, request: null },
                    picked.path,
                  ),
                )
              }
            />
          ) : null}
          {scenario ? (
            <span className="mw-chip">
              step&nbsp;<b>{draft.id}</b>&nbsp;of {scenario.name}
            </span>
          ) : null}
        </div>
        <span className="mw-sp" />
        {kind === "step" ? <SavedNote save={save} editable={editable} doc={scenario?.doc ?? ""} /> : null}
        {kind === "op" || kind === "req" ? (
          <button
            type="button"
            className="mw-btn"
            disabled={secret.length > 0}
            title={secret.length ? "A credential literal can't be committed — use {{token}}" : "Add this request to a scenario (⌘S)"}
            onClick={onSave}
          >
            <Save className="i" aria-hidden />
            Save to scenario
          </button>
        ) : null}
        <button
          type="button"
          className={cn("mw-btn", showFence && "on")}
          aria-pressed={showFence}
          title="Show the dit-morse fence this request is written in"
          onClick={onToggleFence}
        >
          <Code2 className="i" aria-hidden />
          Fence
        </button>
      </div>

      <div className="mw-urlrow">
        <div className="mw-url">
          {inline ? (
            <select
              className={cn("m mw-msel", `mw-v-${op.method}`)}
              aria-label="Method"
              value={inline.def.method.toUpperCase()}
              disabled={!editable}
              onChange={(e) => inline.onChange({ ...inline.def, method: e.target.value })}
            >
              {METHODS.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>
          ) : (
            <span className={cn("m", `mw-v-${op.method}`)}>{op.method}</span>
          )}
          {inline && inline.specs.length > 1 ? (
            <select
              className="mw-specsel"
              aria-label="Spec whose server this goes to"
              title="The host comes from this spec's servers: or the environment"
              value={inline.def.spec}
              disabled={!editable || kind === "step"}
              onChange={(e) => inline.onChange({ ...inline.def, spec: e.target.value })}
            >
              {inline.specs.map((sp) => (
                <option key={sp.id} value={sp.id}>
                  {sp.id}
                </option>
              ))}
            </select>
          ) : null}
          <span
            className={cn("base", !base && "bad")}
            title={
              base
                ? env?.server
                  ? `server: from environment ${envName}`
                  : "from the spec's servers:"
                : "The spec's servers: names no host — choose an environment with a server:"
            }
          >
            {base ?? "no server"}
          </span>
          {inline ? (
            <input
              className="path mw-pathin"
              aria-label="Path"
              value={inline.def.path}
              spellCheck={false}
              disabled={!editable}
              placeholder="/path/{id}"
              onChange={(e) => inline.onChange({ ...inline.def, path: e.target.value })}
            />
          ) : null}
          <span className="path" hidden={!!inline}>
            {pathSegments(op.path, draft.params).map((seg, i) => (
              <span key={i} className={seg.kind === "param" ? "mw-pp" : seg.kind === "filled" ? "mw-vv" : undefined}>
                {seg.text}
              </span>
            ))}
            {draft.query.some((q) => q.key && q.value) ? (
              <>
                ?
                {draft.query
                  .filter((q) => q.key && q.value)
                  .map((q, i) => (
                    <span key={i}>
                      {i ? "&" : ""}
                      {q.key}=<span className="mw-vv">{q.value}</span>
                    </span>
                  ))}
              </>
            ) : null}
          </span>
        </div>
        {onSend ? (
          <button
            type="button"
            className="mw-btn pri mw-send"
            onClick={onSend}
            disabled={result?.state === "pending"}
            title="Send (⌘Enter)"
          >
            <Play className="i" aria-hidden />
            Send
          </button>
        ) : (
          <span className="mw-hint" style={{ margin: 0 }}>
            A team server sends no requests — save it as a scenario and prove it from your machine with{" "}
            <code>dit morse sync</code>.
          </span>
        )}
      </div>

      {inline && requestProblem(inline.def.method, inline.def.path) ? (
        <div className="mw-errline" style={{ margin: "0 16px 8px" }}>
          <AlertTriangle className="i" aria-hidden />
          <span>{requestProblem(inline.def.method, inline.def.path)}</span>
        </div>
      ) : null}

      <div className="mw-subtabs" role="tablist">
        {SUBS.map((s) => (
          <button
            key={s.id}
            type="button"
            role="tab"
            aria-selected={sub === s.id}
            className={cn(sub === s.id && "on")}
            onClick={() => onSub(s.id)}
          >
            {s.label}
            {counts[s.id] ? <span className="c">{counts[s.id]}</span> : null}
            {s.id === "body" && bodyKind(draft.body) !== "none" ? <span className="g" /> : null}
          </button>
        ))}
      </div>

      <div className={cn("mw-split", showFence && "withfence")}>
        <div className="mw-editor">
          {sub === "docs" ? <DocsPane spec={spec} op={op} /> : null}
          {sub === "params" ? (
            <ParamsPane
              draft={draft}
              op={op}
              onParams={(p) => setPairs("params", p)}
              onQuery={(p) => setPairs("query", p)}
            />
          ) : null}
          {sub === "headers" ? (
            <HeadersPane draft={draft} secret={secret} onHeaders={(p) => setPairs("headers", p)} />
          ) : null}
          {sub === "body" ? <BodyPane draft={draft} op={op} onBody={(body) => onChange({ ...draft, body })} /> : null}
          {sub === "expect" ? <ExpectPane draft={draft} op={op} onChange={onChange} /> : null}
          {sub === "capture" ? <CapturePane draft={draft} onChange={onChange} /> : null}
        </div>
        {showFence ? (
          <div className="mw-fence">
            <div className="mw-fence-h">
              <Code2 className="i" aria-hidden />
              <span>
                {kind === "step" ? `the fence in ${scenario?.doc ?? ""}` : "the step Save adds to a fence (preview)"}
              </span>
              <span className="mw-sp" />
              <button type="button" className="mw-ib" title="Copy" onClick={() => copyText(kind === "step" ? fence : stepPreview(draft), "Fence copied")}>
                <Copy className="i" aria-hidden />
              </button>
            </div>
            <pre>{kind === "step" ? fence : stepPreview(draft)}</pre>
          </div>
        ) : null}
        <ResponsePanel
          result={result}
          draft={draft}
          base={base}
          capturedEarlier={capturedEarlier}
          cli={
            kind === "step" && scenario
              ? `dit morse run ${scenario.name}${envName ? ` --env ${envName}` : ""}`
              : cliFor(draft, envName)
          }
        />
      </div>
    </div>
  );
}

function cliFor(d: MorseStepDto, envName: string | null): string {
  const quote = (s: string) => (/^[\w./:@{}-]*$/.test(s) ? s : `'${s.replace(/'/g, "'\\''")}'`);
  const parts = [`dit morse send ${d.operation ?? ""}`];
  if (envName) parts.push(`--env ${envName}`);
  for (const p of d.params.filter((p) => p.key && p.value)) parts.push(`--param ${quote(`${p.key}=${p.value}`)}`);
  for (const p of d.query.filter((p) => p.key && p.value)) parts.push(`--query ${quote(`${p.key}=${p.value}`)}`);
  for (const h of d.headers.filter((h) => h.key)) parts.push(`--header ${quote(`${h.key}: ${h.value}`)}`);
  // `dit morse send --body` takes JSON; another shape is sent from its saved
  // step with `dit morse run`.
  if (d.body?.kind === "json" && d.body.text.trim()) parts.push(`--body ${quote(d.body.text.replace(/\s*\n\s*/g, " "))}`);
  return parts.join(" ");
}

function SavedNote({ save, editable, doc }: { save: SaveState | undefined; editable: boolean; doc: string }) {
  if (!editable) {
    return (
      <span className="mw-saved bad" title="A form would drop the fence's comments">
        <AlertTriangle className="i" aria-hidden />
        read-only here — the fence has a comment; edit it in {doc}
      </span>
    );
  }
  if (!save || save.state === "saved") {
    return (
      <span className="mw-saved">
        <GitCommitHorizontal className="i" aria-hidden />
        in sync with the fence
      </span>
    );
  }
  if (save.state === "error") {
    return (
      <span className="mw-saved bad">
        <AlertTriangle className="i" aria-hidden />
        not saved — {save.message}
      </span>
    );
  }
  return (
    <span className="mw-saved">
      <GitCommitHorizontal className="i" aria-hidden />
      {save.state === "saving" ? "committing…" : "editing…"}
    </span>
  );
}
