// The response panel: what crossed the boundary — status, time, size,
// whether each check held, and the names of what was captured (§20.7).

import { AlertTriangle, CircleCheck, CircleX, Lock, Play, ShieldAlert } from "lucide-react";
import { cn } from "../../../lib/cn";
import type { MorseStepDto } from "../../../lib/types";
import type { RunState } from "../RequestTab";
import { Banner, Coded, CopyCmd, allowCommand } from "../common";

export function ResponsePanel({
  result,
  draft,
  base,
  capturedEarlier,
  cli,
}: {
  result: RunState | undefined;
  draft: MorseStepDto;
  base: string | null;
  capturedEarlier: string[];
  cli: string;
}) {
  if (!result) {
    return (
      <div className="mw-resp">
        <div className="mw-resp-h">
          <b>Response</b>
        </div>
        <div className="mw-resp-b">
          <div className="mw-empty">
            <Play className="i big" aria-hidden />
            <div>
              Send fires this one request{base ? <> to <b>{base}</b></> : null}.
            </div>
            <div className="mw-hint" style={{ margin: 0 }}>
              Only to a host this machine allows · redirects are never followed · nothing fires when a tab opens
            </div>
          </div>
        </div>
      </div>
    );
  }
  if (result.state === "pending") {
    return (
      <div className="mw-resp">
        <div className="mw-resp-h">
          <b>Response</b>
          <span className="mw-spin" />
          <span className="mw-meta">sending…</span>
        </div>
        <div className="mw-resp-b" />
      </div>
    );
  }
  if (result.state === "error") {
    return (
      <div className="mw-resp">
        <div className="mw-resp-h">
          <b>Response</b>
          <span className="mw-stat bad">not sent</span>
        </div>
        <div className="mw-resp-b">
          <Banner tone="warn" icon={<AlertTriangle className="i" aria-hidden />}>
            <Coded text={result.message} />
          </Banner>
        </div>
      </div>
    );
  }
  const run = result.run;
  if (run.refused) {
    const command = allowCommand(run.refused);
    return (
      <div className="mw-resp">
        <div className="mw-resp-h">
          <b>Response</b>
          <span className="mw-stat bad">refused</span>
          <span className="mw-meta">nothing was sent</span>
        </div>
        <div className="mw-resp-b">
          <Banner tone="crit" icon={<ShieldAlert className="i" aria-hidden />}>
            {(run.refused.split("If you trust it")[0] ?? "").trim()} The page can fire a request but cannot decide what to
            trust — run this in your terminal if you trust the host:
            <br />
            {command ? <CopyCmd command={command} /> : null}
          </Banner>
        </div>
      </div>
    );
  }
  const step = run.steps[0];
  if (!step) return null;
  const details = step.detail ? step.detail.split("; ") : [];
  const captured = details.filter((d) => d.startsWith("captured ")).map((d) => d.slice("captured ".length));
  const failures = step.passed ? [] : details;
  const unboundEarlier = failures
    .map((f) => f.match(/`\{\{([^}]+)\}\}` is not bound/)?.[1])
    .find((name): name is string => !!name && capturedEarlier.includes(name));
  return (
    <div className="mw-resp">
      <div className="mw-resp-h">
        <b>Response</b>
        {step.status !== null ? (
          <span className={cn("mw-stat", step.passed ? "ok" : "bad")}>{step.status}</span>
        ) : (
          <span className="mw-stat bad">no response</span>
        )}
        <span className="mw-meta">{step.duration_ms} ms</span>
        {step.bytes !== null ? <span className="mw-meta">{formatBytes(Number(step.bytes))}</span> : null}
        <span className="mw-sp" />
        <span className={cn("mw-pill", step.passed ? "pass" : "fail")}>{step.passed ? "checks held" : "failed"}</span>
      </div>
      <div className="mw-resp-b">
        <div className="mw-checks">
          {step.passed ? (
            <>
              {draft.status ? (
                <div className="mw-ck ok">
                  <CircleCheck className="i" aria-hidden />
                  <span>
                    status is <code>{draft.status}</code>
                  </span>
                </div>
              ) : null}
              {draft.checks
                .filter((c) => c.path)
                .map((c, i) => (
                  <div key={i} className="mw-ck ok">
                    <CircleCheck className="i" aria-hidden />
                    <span>
                      <code>{c.path}</code> {c.rule === "exists" ? "exists" : <>equals <code>{c.value}</code></>}
                    </span>
                  </div>
                ))}
              {!draft.status && !draft.checks.some((c) => c.path) ? (
                <div className="mw-ck ok">
                  <CircleCheck className="i" aria-hidden />
                  <span>sent — nothing was expected, so any response counts</span>
                </div>
              ) : null}
            </>
          ) : (
            failures.map((f, i) => (
              <div key={i} className="mw-ck no">
                <CircleX className="i" aria-hidden />
                <span>
                  <Coded text={f} />
                </span>
              </div>
            ))
          )}
          {captured.map((name) => (
            <div key={name} className="mw-ck ok">
              <Lock className="i" aria-hidden />
              <span>
                captured <code>{name}</code> · the value stays out of the browser
              </span>
            </div>
          ))}
        </div>
        {unboundEarlier ? (
          <p className="mw-hint">
            <code>{`{{${unboundEarlier}}}`}</code> is captured by an earlier step. A step sent on its own has no
            captured values — Run the scenario to send the chain, or type a literal in its place to try this step
            alone.
          </p>
        ) : null}
        <div className="mw-vault">
          <Lock className="i" aria-hidden />
          <div>
            The response body stayed on the server. Bodies and captured values never reach this page, because a
            response is where a real token is most likely to turn up. To read the body, run the same request in your
            terminal:
            <br />
            <CopyCmd command={cli} />
          </div>
        </div>
      </div>
    </div>
  );
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  return `${(n / 1024).toFixed(1)} KB`;
}
