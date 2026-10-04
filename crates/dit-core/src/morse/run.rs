//! Morse 2 (§20.4, §20.5): firing a scenario or one request through
//! `dit-morse`, recording what happened, and writing a proof back into the
//! fence when asked. The only path in `dit-core` that reaches the network.

use std::collections::BTreeMap;

use dit_model::{Capture, Expect, MorseValue, OperationRef};
use dit_morse::{PlannedStep, Policy, RunOutcome, RunPlan};

use super::{LastRun, RunStepLine};
use crate::{Dit, DitError};

/// What `dit morse sync` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    pub run: RunOutcome,
    /// The commit the pin was moved to, when it moved. `None` means the run
    /// was not green and the pin was left exactly where it was — a pin that
    /// advanced on a red run would be a claim nobody made.
    pub moved_to: Option<String>,
    /// The document the pin lives in, so a caller can say what it changed.
    pub path: String,
    /// The environment the run was proven in — `--env`, else the fence's
    /// `env:`, else `default`. A green sync records a proof under it.
    pub env: String,
}

/// One operation as a tab drafted it. It has no field that could name a
/// host: the method and path come from the spec, the base URL from the spec
/// or this machine (§20.6, ADR 0023).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendDraft {
    pub target: SendTarget,
    pub params: Vec<(String, MorseValue)>,
    pub query: Vec<(String, MorseValue)>,
    pub headers: Vec<(String, MorseValue)>,
    pub body: Option<dit_model::RequestBody>,
    pub expect: Expect,
    pub capture: Vec<Capture>,
}

/// What a Send calls: an operation in a spec's catalogue, or a request the
/// page typed — a method and a path, resolved against `spec`'s server or
/// this machine's environment, never against an address of its own
/// (ADR 0027).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendTarget {
    Operation(OperationRef),
    Request {
        spec: String,
        request: dit_model::InlineRequest,
    },
}

/// A run or a send, as History lists it. `key` is the scenario name, or
/// `send:<spec>/<operationId>` for a single operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MorseRunRecord {
    pub key: String,
    pub run: LastRun,
}

/// The prefix a single operation's run is kept under, so it can never be
/// mistaken for a scenario's.
pub const SEND_KEY_PREFIX: &str = "send:";

/// Rewrite the `commit:` of one scenario's fence, leaving every other byte
/// alone. Surgical rather than re-serialised, for the same reason issue files
/// are: a document holds a person's prose, and a rewrite would take it.
fn repin(document: &str, scenario: &str, commit: &str) -> Option<String> {
    let mut out = String::new();
    let mut in_fence = false;
    let mut is_ours = false;
    let mut done = false;
    for line in document.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_fence {
                in_fence = false;
                is_ours = false;
            } else {
                in_fence = true;
                is_ours = trimmed.trim_start_matches('`').trim() == dit_parse::MORSE_FENCE;
            }
            out.push_str(line);
            continue;
        }
        if in_fence && is_ours && trimmed.starts_with("scenario:") {
            let named = trimmed["scenario:".len()..]
                .trim()
                .trim_matches('"')
                .trim_matches('\'');
            is_ours = named == scenario;
        }
        if in_fence && is_ours && !done && trimmed.starts_with("spec:") {
            if let Some(replaced) = replace_commit(line, commit) {
                out.push_str(&replaced);
                done = true;
                continue;
            }
        }
        out.push_str(line);
    }
    done.then_some(out)
}

/// Record that one scenario was proven green in `env` (ADR 0024): set that
/// environment's line under the fence's `proven:` block, adding the block at
/// the end of the fence when there is none. Every other line — other
/// environments, comments, prose outside the fence — is left byte for byte,
/// for the reason `repin` gives. `None` when no fence names `scenario`.
fn reprove(document: &str, scenario: &str, env: &str, commit: &str, on: &str) -> Option<String> {
    let lines: Vec<&str> = document.split_inclusive('\n').collect();
    // Find the opening and closing lines of the fence that names `scenario`.
    let mut ours: Option<(usize, usize)> = None;
    let mut open: Option<usize> = None;
    let mut named = false;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            match open {
                Some(start) => {
                    if named {
                        ours = Some((start, i));
                        break;
                    }
                    open = None;
                }
                None if trimmed.trim_start_matches('`').trim() == dit_parse::MORSE_FENCE => {
                    open = Some(i);
                    named = false;
                }
                None => {}
            }
            continue;
        }
        if open.is_some() && trimmed.starts_with("scenario:") {
            let name = trimmed["scenario:".len()..]
                .trim()
                .trim_matches('"')
                .trim_matches('\'');
            named = name == scenario;
        }
    }
    let (start, close) = ours?;
    let entry = format!("  {env}: {{ commit: {commit}, on: {on} }}\n");

    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
    let block = (start + 1..close).find(|&i| lines[i].trim_end() == "proven:");
    match block {
        Some(at) => {
            let mut end = at + 1;
            while end < close && lines[end].starts_with([' ', '\t']) {
                end += 1;
            }
            let prefix = format!("{env}:");
            match (at + 1..end).find(|&i| lines[i].trim_start().starts_with(&prefix)) {
                Some(i) => out[i] = entry,
                None => out.insert(end, entry),
            }
        }
        None => {
            if let Some(last) = out.get_mut(close - 1) {
                if !last.ends_with('\n') {
                    last.push('\n');
                }
            }
            out.insert(close, entry);
            out.insert(close, "proven:\n".to_owned());
        }
    }
    Some(out.concat())
}

/// Swap the value of `commit:` inside a `spec: { id: .., commit: .. }` line.
fn replace_commit(line: &str, commit: &str) -> Option<String> {
    let at = line.find("commit:")?;
    let after = &line[at + "commit:".len()..];
    let start = after.len() - after.trim_start().len();
    let value = after[start..].trim_start();
    let end = value.find([',', '}', ' ', '\n']).unwrap_or(value.len());
    let mut out = String::from(&line[..at + "commit:".len()]);
    out.push_str(&after[..start]);
    out.push_str(commit);
    out.push_str(&value[end..]);
    Some(out)
}

pub(super) fn parse_run_line(line: &str) -> Option<RunStepLine> {
    let mut parts = line.split('\t');
    let id = parts.next()?.to_owned();
    let method = parts.next()?.to_owned();
    let status = parts.next()?.parse::<u16>().ok();
    let duration_ms = parts.next()?.parse::<u64>().unwrap_or(0);
    let passed = parts.next()? == "ok";
    Some(RunStepLine {
        id,
        method,
        status,
        duration_ms,
        passed,
        detail: parts.next().unwrap_or_default().to_owned(),
    })
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Dit {
    /// Run one scenario against a live environment. Nothing in DIT calls
    /// this: it exists for `dit morse run`, `dit morse sync` and the Run
    /// control, which is the whole of §20.5.
    pub fn morse_run(&mut self, scenario: &str, env: Option<&str>) -> Result<RunOutcome, DitError> {
        let plan = self.plan(scenario, env)?;
        let policy = Policy {
            allow: self.morse_local(env.unwrap_or("default"))?,
            timeout_secs: 30,
        };
        let outcome = dit_morse::run(&plan, &policy);
        self.record_run(&outcome)?;
        Ok(outcome)
    }

    /// Keep the last run in the index, so the screen shows what the terminal
    /// just did and a reload does not lose it. Nothing of it reaches a file.
    fn record_run(&mut self, outcome: &RunOutcome) -> Result<(), DitError> {
        let steps = outcome
            .steps
            .iter()
            .map(|s| {
                let detail = if s.failures.is_empty() && s.error.is_none() {
                    s.captured
                        .iter()
                        .map(|(n, _)| format!("captured {n}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                } else {
                    // Values are never kept — only that a capture happened,
                    // and why a step failed.
                    s.error
                        .clone()
                        .into_iter()
                        .chain(s.failures.iter().cloned())
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    s.id,
                    s.method,
                    s.status.map_or_else(|| "-".to_owned(), |v| v.to_string()),
                    s.duration_ms,
                    if s.passed() { "ok" } else { "fail" },
                    detail.replace('\t', " ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.index.record_morse_run(&dit_index::StoredMorseRun {
            scenario: outcome.scenario.clone(),
            ran_at: now_seconds(),
            passed: outcome.passed(),
            refused: outcome.refused.clone(),
            steps,
        })?;
        Ok(())
    }

    /// Run a scenario and, only if every step passed, move its `commit:` pin
    /// to where the spec stands now. The pin then means "this was proven to
    /// work at this commit" rather than "these operations still exist"
    /// (§20.4), which is why nothing else may move it.
    pub fn morse_sync(
        &mut self,
        scenario: &str,
        env: Option<&str>,
        author: &str,
    ) -> Result<SyncOutcome, DitError> {
        let run = self.morse_run(scenario, env)?;
        let stored = self.stored_scenario(scenario)?;
        let parsed = dit_parse::parse_morse_scenario(&stored.body)
            .map_err(|e| DitError::Refuse(format!("scenario `{scenario}`: {e}")))?;
        let env_name = env
            .or(parsed.env.as_deref())
            .unwrap_or("default")
            .to_owned();
        if !run.passed() {
            return Ok(SyncOutcome {
                run,
                moved_to: None,
                path: stored.path,
                env: env_name,
            });
        }
        let entry = self.spec_entry(&parsed.spec.id)?;
        let repo = self.spec_repo(&entry).map_err(DitError::Refuse)?;
        let head = repo
            .get()
            .head()
            .map_err(|e| DitError::Refuse(format!("the spec's repo has no HEAD: {e}")))?;

        let body = self.read_doc(&stored.path)?;
        let repinned = repin(&body, scenario, &head).ok_or_else(|| {
            DitError::Refuse(format!(
                "the `commit:` of scenario `{scenario}` could not be found in {}",
                stored.path
            ))
        })?;
        let today = time::OffsetDateTime::now_utc().date().to_string();
        let updated = reprove(&repinned, scenario, &env_name, &head, &today).ok_or_else(|| {
            DitError::Refuse(format!(
                "the fence of scenario `{scenario}` could not be found in {}",
                stored.path
            ))
        })?;
        let mut tx = self.transaction(author)?;
        tx.write_doc(&stored.path, &updated)?;
        tx.commit(&format!(
            "dit morse sync {scenario}: verified green on {env_name} against {}",
            &head[..7.min(head.len())]
        ))?;
        Ok(SyncOutcome {
            run,
            moved_to: Some(head),
            path: stored.path,
            env: env_name,
        })
    }

    /// Send one operation as a tab drafted it (ADR 0023). A one-step plan
    /// through the same gates as a run: the operation must resolve at HEAD,
    /// the host must be allowed here, and nothing is written but the index
    /// row that says what happened.
    pub fn morse_send(
        &mut self,
        draft: &SendDraft,
        env: Option<&str>,
    ) -> Result<RunOutcome, DitError> {
        let (key, spec_id, id, method, path) = match &draft.target {
            SendTarget::Operation(op_ref) => {
                let (spec, _, _) = self.target(&op_ref.spec, env)?;
                let op = spec.operation(&op_ref.operation).ok_or_else(|| {
                    DitError::Refuse(format!(
                        "`{}` is not an operation the spec describes at HEAD",
                        op_ref.qualified()
                    ))
                })?;
                (
                    format!("{SEND_KEY_PREFIX}{}", op_ref.qualified()),
                    op_ref.spec.clone(),
                    op_ref.operation.clone(),
                    op.method.clone(),
                    op.path.clone(),
                )
            }
            SendTarget::Request { spec, request } => {
                if let Some(problem) =
                    dit_parse::inline_request_problem(&request.method, &request.path)
                {
                    return Err(DitError::Refuse(format!(
                        "request `{}`: {problem}",
                        request.id
                    )));
                }
                (
                    format!("{SEND_KEY_PREFIX}{spec}/{}", request.id),
                    spec.clone(),
                    request.id.clone(),
                    request.method.trim().to_ascii_uppercase(),
                    request.path.trim().to_owned(),
                )
            }
        };
        let (_, base_url, vars) = self.target(&spec_id, env)?;
        let mut plan = RunPlan {
            scenario: key,
            base_url,
            files: BTreeMap::new(),
            vars,
            steps: vec![PlannedStep {
                id,
                base_url: None,
                method,
                path,
                params: draft.params.clone(),
                headers: draft.headers.clone(),
                query: draft.query.clone(),
                body: draft.body.clone(),
                expect: draft.expect.clone(),
                capture: draft.capture.clone(),
            }],
        };
        plan.files = self.files_sent_by(&plan.steps)?;
        let policy = Policy {
            allow: self.morse_local(env.unwrap_or("default"))?,
            timeout_secs: 30,
        };
        let outcome = dit_morse::run(&plan, &policy);
        self.record_run(&outcome)?;
        Ok(outcome)
    }

    /// Every run and send this workspace has kept since its last reindex,
    /// newest first.
    pub fn morse_runs(&self) -> Result<Vec<MorseRunRecord>, DitError> {
        Ok(self
            .index
            .morse_runs_all()?
            .into_iter()
            .map(|row| MorseRunRecord {
                key: row.scenario,
                run: LastRun {
                    ran_at: row.ran_at,
                    passed: row.passed,
                    refused: row.refused,
                    steps: row.steps.lines().filter_map(parse_run_line).collect(),
                },
            })
            .collect())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod reprove_tests {
    use super::*;

    const DOC: &str = "# Pay\n\n```dit-morse\nscenario: slip-pdf\nspec: { id: payroll, commit: a3f9c2d }\nsteps:\n  - id: pdf\n    operation: payroll/getSalarySlip\n```\n\nProse after.\n";

    #[test]
    fn a_first_proof_adds_the_block_inside_the_fence() {
        let out = reprove(DOC, "slip-pdf", "local-hrperf", "b7e0d11", "2026-09-27").unwrap();
        assert!(
            out.contains("    operation: payroll/getSalarySlip\nproven:\n  local-hrperf: { commit: b7e0d11, on: 2026-09-27 }\n```\n"),
            "{out}"
        );
        assert!(out.ends_with("Prose after.\n"));
    }

    #[test]
    fn proving_the_same_environment_again_replaces_its_line() {
        let once = reprove(DOC, "slip-pdf", "local", "a3f9c2d", "2026-09-26").unwrap();
        let twice = reprove(&once, "slip-pdf", "local", "c1c1c1c", "2026-09-28").unwrap();
        assert!(
            twice.contains("  local: { commit: c1c1c1c, on: 2026-09-28 }\n"),
            "{twice}"
        );
        assert_eq!(twice.matches("  local:").count(), 1, "{twice}");
    }

    #[test]
    fn another_environment_joins_the_block_and_leaves_the_first() {
        let once = reprove(DOC, "slip-pdf", "local", "a3f9c2d", "2026-09-26").unwrap();
        let both = reprove(&once, "slip-pdf", "local-hrperf", "b7e0d11", "2026-09-27").unwrap();
        assert!(
            both.contains("proven:\n  local: { commit: a3f9c2d, on: 2026-09-26 }\n  local-hrperf: { commit: b7e0d11, on: 2026-09-27 }\n```"),
            "{both}"
        );
        let fence = dit_parse::morse_fences(&both).remove(0);
        let parsed = dit_parse::parse_morse_scenario(&fence.body).unwrap();
        assert_eq!(parsed.proven.len(), 2);
    }

    #[test]
    fn another_scenario_s_fence_is_left_alone() {
        assert!(reprove(DOC, "someone-else", "local", "a3f9c2d", "2026-09-26").is_none());
    }
}
