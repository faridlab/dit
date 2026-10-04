//! Morse (§20) on the wire: the catalogue and runs, the workbench's scenario and step shapes (ADR
//! 0023), environments and imports (ADR 0027).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Morse (§20, ADR 0022). A read-only view: the catalogue derived from each
/// registered OpenAPI document, and every scenario judged against it. No
/// endpoint here sends a request — Morse 1 has no egress at all (I11).
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseOperationDto {
    pub operation_id: String,
    pub method: String,
    pub path: String,
    pub summary: Option<String>,
    /// The operation's first OpenAPI tag — how the explorer groups it.
    pub tag: Option<String>,
    pub params: Vec<MorseParamDto>,
    /// Top-level JSON body fields, to pre-fill a draft from.
    pub body: Vec<MorseFieldDto>,
    pub responses: Vec<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseParamDto {
    pub name: String,
    /// `path` | `query` | `header` | `cookie`.
    pub location: String,
    pub required: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseFieldDto {
    pub name: String,
    pub kind: String,
    pub required: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseServerDto {
    pub url: String,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseSpecDto {
    pub id: String,
    /// The linked repo holding it (Mode A), absent for this workspace.
    pub repo: Option<String>,
    pub path: String,
    pub title: Option<String>,
    pub version: Option<String>,
    pub head: Option<String>,
    /// The document's `servers:`. A relative `/` names no host, and the
    /// screen says so before anyone presses Send.
    pub servers: Vec<MorseServerDto>,
    pub operations: Vec<MorseOperationDto>,
    /// Why the document could not be read. A spec with a problem is still
    /// listed: a service whose document went missing is worth saying.
    pub problem: Option<String>,
}

/// One step of a run, as a screen shows it. No response body and no captured
/// value: a response is the likeliest place in the product for a real token
/// to appear, so what crosses this boundary is that a capture happened, not
/// what it was (§20.7).
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseRunStepDto {
    pub id: String,
    pub method: String,
    pub status: Option<u16>,
    pub duration_ms: u64,
    /// The response body's size — present only for a run just made.
    pub bytes: Option<u64>,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseRunDto {
    pub scenario: String,
    /// Seconds since the epoch.
    pub ran_at: i64,
    pub passed: bool,
    /// Set when this machine does not allow the host, carrying the command
    /// that would change that. The browser never changes it itself.
    pub refused: Option<String>,
    pub steps: Vec<MorseRunStepDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseScenarioDto {
    pub scenario: String,
    pub path: String,
    pub line: usize,
    pub spec_id: String,
    pub pin: String,
    pub env: Option<String>,
    pub steps: Vec<String>,
    /// Variable *names* the environment must provide — never values.
    pub requires: Vec<String>,
    /// `fresh` | `stale` | `broken` | `unreadable`.
    pub health: String,
    /// Commits the spec has moved since the pin, when stale.
    pub stale_by: Option<usize>,
    /// Why it cannot be run as written, or why the fence did not parse.
    pub reasons: Vec<String>,
    /// The most recent run in this workspace, gone at the next reindex.
    pub last_run: Option<MorseRunDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseReportDto {
    pub specs: Vec<MorseSpecDto>,
    pub scenarios: Vec<MorseScenarioDto>,
    /// Nothing broken or unreadable. Stale does not make it dirty.
    pub clean: bool,
}

pub fn morse_report_dto(report: &dit_core::MorseReport) -> MorseReportDto {
    MorseReportDto {
        clean: report.is_clean(),
        specs: report
            .specs
            .iter()
            .map(|s| MorseSpecDto {
                id: s.id.clone(),
                repo: s.repo.clone(),
                path: s.path.clone(),
                title: s.title.clone(),
                version: s.version.clone(),
                head: s.head.clone(),
                servers: s
                    .servers
                    .iter()
                    .map(|v| MorseServerDto {
                        url: v.url.clone(),
                        description: v.description.clone(),
                    })
                    .collect(),
                operations: s
                    .operations
                    .iter()
                    .map(|o| MorseOperationDto {
                        operation_id: o.operation_id.clone(),
                        method: o.method.clone(),
                        path: o.path.clone(),
                        summary: o.summary.clone(),
                        tag: o.tag.clone(),
                        params: o
                            .params
                            .iter()
                            .map(|p| MorseParamDto {
                                name: p.name.clone(),
                                location: p.location.clone(),
                                required: p.required,
                            })
                            .collect(),
                        body: o
                            .body
                            .iter()
                            .map(|f| MorseFieldDto {
                                name: f.name.clone(),
                                kind: f.kind.clone(),
                                required: f.required,
                            })
                            .collect(),
                        responses: o.responses.clone(),
                    })
                    .collect(),
                problem: s.problem.clone(),
            })
            .collect(),
        scenarios: report
            .scenarios
            .iter()
            .map(|s| {
                let (stale_by, reasons) = match &s.health {
                    dit_core::ScenarioHealth::Stale { commits } => (Some(*commits), Vec::new()),
                    dit_core::ScenarioHealth::Broken { reasons } => (None, reasons.clone()),
                    dit_core::ScenarioHealth::Unreadable { detail } => (None, vec![detail.clone()]),
                    dit_core::ScenarioHealth::Fresh => (None, Vec::new()),
                };
                MorseScenarioDto {
                    scenario: s.scenario.clone(),
                    path: s.path.clone(),
                    line: s.line,
                    spec_id: s.spec_id.clone(),
                    pin: s.pin.clone(),
                    env: s.env.clone(),
                    steps: s.steps.clone(),
                    requires: s.requires.clone(),
                    health: s.health.label().to_owned(),
                    stale_by,
                    reasons,
                    last_run: s.last_run.as_ref().map(|run| MorseRunDto {
                        scenario: s.scenario.clone(),
                        ran_at: run.ran_at,
                        passed: run.passed,
                        refused: run.refused.clone(),
                        steps: run.steps.iter().map(run_step_dto).collect(),
                    }),
                }
            })
            .collect(),
    }
}

fn run_step_dto(step: &dit_core::RunStepLine) -> MorseRunStepDto {
    MorseRunStepDto {
        id: step.id.clone(),
        method: step.method.clone(),
        status: step.status,
        duration_ms: step.duration_ms,
        bytes: None,
        passed: step.passed,
        detail: step.detail.clone(),
    }
}

/// What a run the browser asked for did.
pub fn morse_run_dto(outcome: &dit_core::RunOutcome) -> MorseRunDto {
    MorseRunDto {
        scenario: outcome.scenario.clone(),
        // A run just made happened now; the screen shows it as such.
        ran_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        passed: outcome.passed(),
        refused: outcome.refused.clone(),
        steps: outcome
            .steps
            .iter()
            .map(|s| MorseRunStepDto {
                id: s.id.clone(),
                method: s.method.clone(),
                status: s.status,
                duration_ms: s.duration_ms,
                bytes: s.bytes,
                passed: s.passed(),
                detail: if s.failures.is_empty() && s.error.is_none() {
                    s.captured
                        .iter()
                        .map(|(n, _)| format!("captured {n}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                } else {
                    s.error
                        .clone()
                        .into_iter()
                        .chain(s.failures.iter().cloned())
                        .collect::<Vec<_>>()
                        .join("; ")
                },
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MorsePairDto {
    pub key: String,
    pub value: String,
}

/// A step's body in one of its four shapes (ADR 0027). `json` carries the
/// JSON as text, the way the Body tab edits it.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[ts(export)]
pub enum MorseBodyDto {
    Json {
        text: String,
    },
    Form {
        fields: Vec<MorsePairDto>,
    },
    Raw {
        media_type: String,
        text: Option<String>,
        file: Option<String>,
    },
    Multipart {
        parts: Vec<MorsePartDto>,
    },
}

/// One change to a scenario from the screen (ADR 0027).
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
#[ts(export)]
pub enum MorseScenarioEditDto {
    Rename { to: String },
    SetEnv { env: Option<String> },
    SetRequires { names: Vec<String> },
    DeleteStep { step: String },
    MoveStep { step: String, to: usize },
    DuplicateStep { step: String, as_id: String },
    RenameStep { step: String, to: String },
}

impl From<MorseScenarioEditDto> for dit_core::ScenarioEdit {
    fn from(dto: MorseScenarioEditDto) -> Self {
        use dit_core::ScenarioEdit as E;
        match dto {
            MorseScenarioEditDto::Rename { to } => E::Rename {
                to: to.trim().to_owned(),
            },
            MorseScenarioEditDto::SetEnv { env } => E::SetEnv(env),
            MorseScenarioEditDto::SetRequires { names } => E::SetRequires(names),
            MorseScenarioEditDto::DeleteStep { step } => E::DeleteStep { step },
            MorseScenarioEditDto::MoveStep { step, to } => E::MoveStep { step, to },
            MorseScenarioEditDto::DuplicateStep { step, as_id } => E::DuplicateStep {
                step,
                as_id: as_id.trim().to_owned(),
            },
            MorseScenarioEditDto::RenameStep { step, to } => E::RenameStep {
                step,
                to: to.trim().to_owned(),
            },
        }
    }
}

/// Register an OpenAPI document as a spec (ADR 0027).
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseRegisterSpecDto {
    pub id: String,
    pub path: String,
    /// A `repos:` entry holding the file (Mode A); absent for this repo.
    #[serde(default)]
    #[ts(optional)]
    pub repo: Option<String>,
}

/// What to import (ADR 0027): a `curl` command or a Postman collection.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseImportDto {
    /// `curl` or `postman`.
    pub kind: String,
    pub text: String,
    /// The scenario a curl import is called.
    #[serde(default)]
    #[ts(optional)]
    pub scenario: Option<String>,
    /// The spec a `{{baseUrl}}` host, or a host nothing names, stands for.
    #[serde(default)]
    #[ts(optional)]
    pub spec: Option<String>,
    /// Where the fences go; required to import, ignored by a preview.
    #[serde(default)]
    #[ts(optional)]
    pub doc: Option<String>,
}

impl MorseImportDto {
    pub fn source(&self) -> Result<dit_core::ImportSource, String> {
        match self.kind.as_str() {
            "curl" => Ok(dit_core::ImportSource::Curl {
                command: self.text.clone(),
                scenario: self
                    .scenario
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "imported".into()),
            }),
            "postman" => Ok(dit_core::ImportSource::Postman {
                json: self.text.clone(),
            }),
            other => Err(format!(
                "`{other}` is not something Morse imports — `curl` or `postman`"
            )),
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseImportStepDto {
    pub id: String,
    pub method: String,
    /// `<spec>/<operationId>`, or `request <path>` for one no spec describes.
    pub target: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseImportScenarioDto {
    pub name: String,
    pub spec: String,
    pub requires: Vec<String>,
    pub steps: Vec<MorseImportStepDto>,
}

/// What an import would write — or, after an import, what it wrote.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseImportPreviewDto {
    pub scenarios: Vec<MorseImportScenarioDto>,
    pub notes: Vec<String>,
}

pub fn import_preview_dto(
    report: &dit_core::ImportReport,
    catalogue: &dit_core::MorseReport,
) -> MorseImportPreviewDto {
    MorseImportPreviewDto {
        scenarios: report
            .scenarios
            .iter()
            .map(|s| MorseImportScenarioDto {
                name: s.name.clone(),
                spec: s.spec.clone(),
                requires: s.requires.clone(),
                steps: s
                    .steps
                    .iter()
                    .map(|st| {
                        let (method, target) = match &st.operation {
                            dit_core::StepTarget::Operation(op) => (
                                catalogue
                                    .specs
                                    .iter()
                                    .find(|sp| sp.id == op.spec)
                                    .and_then(|sp| {
                                        sp.operations
                                            .iter()
                                            .find(|o| o.operation_id == op.operation)
                                    })
                                    .map(|o| o.method.clone())
                                    .unwrap_or_default(),
                                op.qualified(),
                            ),
                            dit_core::StepTarget::Inline(id) => {
                                let r = s.requests.iter().find(|r| &r.id == id);
                                (
                                    r.map(|r| r.method.clone()).unwrap_or_default(),
                                    format!(
                                        "request {}",
                                        r.map(|r| r.path.as_str()).unwrap_or("?")
                                    ),
                                )
                            }
                        };
                        MorseImportStepDto {
                            id: st.id.clone(),
                            method,
                            target,
                        }
                    })
                    .collect(),
            })
            .collect(),
        notes: report.notes.clone(),
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseImportedDto {
    pub scenarios: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseImportEnvDto {
    pub text: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseEnvImportedDto {
    pub name: String,
    pub notes: Vec<String>,
    pub envs: MorseEnvsDto,
}

/// One `multipart/form-data` part: a value or a repository file.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MorsePartDto {
    pub name: String,
    pub value: Option<String>,
    pub file: Option<String>,
    pub media_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MorseCheckDto {
    /// A JSONPath into the response body.
    pub path: String,
    /// `exists` | `equals`.
    pub rule: String,
    /// What `equals` compares with — a literal or a `{{name}}`.
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MorseCaptureDto {
    pub name: String,
    /// `$.path`, `header:Name` or `status`.
    pub from: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MorseStepDto {
    pub id: String,
    /// `<spec>/<operationId>`, or absent when the step calls `request`.
    pub operation: Option<String>,
    /// An inline request declared in the fence's `requests:`.
    pub request: Option<String>,
    pub params: Vec<MorsePairDto>,
    pub query: Vec<MorsePairDto>,
    pub headers: Vec<MorsePairDto>,
    /// Absent for no body.
    pub body: Option<MorseBodyDto>,
    pub status: Option<u16>,
    pub checks: Vec<MorseCheckDto>,
    pub capture: Vec<MorseCaptureDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MorseInlineRequestDto {
    pub id: String,
    pub method: String,
    pub path: String,
    pub summary: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseScenarioDetailDto {
    pub scenario: String,
    pub path: String,
    pub line: usize,
    pub spec_id: String,
    pub pin: String,
    pub env: Option<String>,
    pub requires: Vec<String>,
    pub requests: Vec<MorseInlineRequestDto>,
    pub steps: Vec<MorseStepDto>,
    /// The fence as the document holds it — what the Fence panel shows.
    pub fence: String,
    /// False when the fence has a `#` comment, which a form would drop.
    pub editable: bool,
}

/// What the Send control posts.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MorseSendDto {
    pub env: Option<String>,
    pub step: MorseStepDto,
    /// What an inline step calls (ADR 0027): the spec whose server it goes
    /// to, and the method and path the page typed. Never a host.
    #[serde(default)]
    #[ts(optional)]
    pub request: Option<MorseSendRequestDto>,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseSendRequestDto {
    pub spec: String,
    pub method: String,
    pub path: String,
}

/// A step to save, and — when it calls a request the page typed — that
/// request, so both land in one commit (ADR 0027).
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseSaveStepDto {
    #[serde(flatten)]
    pub step: MorseStepDto,
    #[serde(default)]
    #[ts(optional)]
    pub define_request: Option<MorseInlineRequestDto>,
}

pub fn inline_request_from(dto: &MorseInlineRequestDto) -> dit_core::InlineRequest {
    dit_core::InlineRequest {
        id: dto.id.trim().to_owned(),
        method: dto.method.trim().to_owned(),
        path: dto.path.trim().to_owned(),
        summary: dto.summary.clone().filter(|s| !s.trim().is_empty()),
    }
}

/// What "Save to scenario" posts for a scenario that does not exist yet.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MorseCreateDto {
    /// The document the fence is appended to, created if absent.
    pub doc: String,
    pub name: String,
    pub spec_id: String,
    pub env: Option<String>,
    pub step: MorseStepDto,
    /// Requests the first step calls that no spec describes (ADR 0027).
    #[serde(default)]
    #[ts(optional)]
    pub requests: Option<Vec<MorseInlineRequestDto>>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseEnvDto {
    pub name: String,
    pub server: Option<String>,
    /// Variable *names*. A value never crosses this boundary (§20.6).
    pub vars: Vec<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MorseEnvsDto {
    pub envs: Vec<MorseEnvDto>,
    pub allow_hosts: Vec<String>,
}

/// Set an environment's server and values from the page (ADR 0027). Values
/// travel one way: the answer to this is `MorseEnvsDto`, which holds names.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseEnvSetDto {
    /// Absent keeps the server; `null` clears it.
    #[serde(default, deserialize_with = "present")]
    #[ts(optional)]
    pub server: Option<Option<String>>,
    #[serde(default)]
    pub vars: Vec<MorseEnvVarSetDto>,
}

/// One variable: a value to set, or `null` to remove it.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct MorseEnvVarSetDto {
    pub name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
#[ts(export)]
pub enum MorseEnvEditDto {
    Rename { to: String },
}

/// A field that was sent at all, even as `null` — so "clear it" and "leave
/// it" are different requests.
fn present<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::deserialize(deserializer)?))
}

pub fn morse_envs_dto(view: &dit_core::MorseEnvsView) -> MorseEnvsDto {
    MorseEnvsDto {
        envs: view
            .envs
            .iter()
            .map(|e| MorseEnvDto {
                name: e.name.clone(),
                server: e.server.clone(),
                vars: e.vars.clone(),
            })
            .collect(),
        allow_hosts: view.allow_hosts.clone(),
    }
}

pub fn morse_runs_dto(records: &[dit_core::MorseRunRecord]) -> Vec<MorseRunDto> {
    records
        .iter()
        .map(|r| MorseRunDto {
            scenario: r.key.clone(),
            ran_at: r.run.ran_at,
            passed: r.run.passed,
            refused: r.run.refused.clone(),
            steps: r.run.steps.iter().map(run_step_dto).collect(),
        })
        .collect()
}

fn pair_value(value: &dit_core::MorseValue) -> String {
    match value {
        dit_core::MorseValue::Str(text) => text.clone(),
        other => dit_core::morse_value_to_json(other),
    }
}

fn pairs_dto(pairs: &[(String, dit_core::MorseValue)]) -> Vec<MorsePairDto> {
    pairs
        .iter()
        .map(|(k, v)| MorsePairDto {
            key: k.clone(),
            value: pair_value(v),
        })
        .collect()
}

/// A pair's value back into a fence value. Text stays text; a value that
/// is a JSON array or object — how a structured one was shown — is read back
/// into its structure.
fn pair_from(value: &str) -> dit_core::MorseValue {
    let trimmed = value.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(parsed) = dit_core::morse_value_from_json(value) {
            return parsed;
        }
    }
    dit_core::MorseValue::Str(value.to_owned())
}

fn pairs_from(pairs: &[MorsePairDto]) -> Vec<(String, dit_core::MorseValue)> {
    pairs
        .iter()
        .filter(|p| !p.key.trim().is_empty())
        .map(|p| (p.key.trim().to_owned(), pair_from(&p.value)))
        .collect()
}

fn body_dto(body: &dit_core::RequestBody) -> MorseBodyDto {
    use dit_core::{PartContent, RawContent, RequestBody};
    match body {
        RequestBody::Json(value) => MorseBodyDto::Json {
            text: dit_core::morse_value_to_json(value),
        },
        RequestBody::Form(pairs) => MorseBodyDto::Form {
            fields: pairs_dto(pairs),
        },
        RequestBody::Raw {
            media_type,
            content,
        } => MorseBodyDto::Raw {
            media_type: media_type.clone(),
            text: match content {
                RawContent::Text(t) => Some(t.clone()),
                RawContent::File(_) => None,
            },
            file: match content {
                RawContent::File(f) => Some(f.clone()),
                RawContent::Text(_) => None,
            },
        },
        RequestBody::Multipart(parts) => MorseBodyDto::Multipart {
            parts: parts
                .iter()
                .map(|p| MorsePartDto {
                    name: p.name.clone(),
                    value: match &p.content {
                        PartContent::Value(v) => Some(pair_value(v)),
                        PartContent::File(_) => None,
                    },
                    file: match &p.content {
                        PartContent::File(f) => Some(f.clone()),
                        PartContent::Value(_) => None,
                    },
                    media_type: p.media_type.clone(),
                })
                .collect(),
        },
    }
}

/// A body from the page, checked as the fence reader checks one. An empty
/// JSON text means no body, as before there were shapes.
fn body_from(dto: &MorseBodyDto) -> Result<Option<dit_core::RequestBody>, String> {
    use dit_core::{PartContent, RawContent, RequestBody};
    let file = |path: &str| -> Result<String, String> {
        let path = path.trim();
        match dit_core::morse_file_path_problem(path) {
            None => Ok(path.to_owned()),
            Some(problem) => Err(format!("`{path}`: {problem}")),
        }
    };
    let media_type = |raw: &str| -> Result<String, String> {
        let raw = raw.trim();
        if dit_core::is_media_type(raw) {
            Ok(raw.to_owned())
        } else {
            Err(format!(
                "`{raw}` is not a media type — like `application/xml`"
            ))
        }
    };
    Ok(match dto {
        MorseBodyDto::Json { text } if text.trim().is_empty() => None,
        MorseBodyDto::Json { text } => Some(RequestBody::Json(
            dit_core::morse_value_from_json(text.trim()).map_err(|e| e.to_string())?,
        )),
        MorseBodyDto::Form { fields } => Some(RequestBody::Form(pairs_from(fields))),
        MorseBodyDto::Raw {
            media_type: kind,
            text,
            file: path,
        } => {
            let content = match (
                text,
                path.as_deref().map(str::trim).filter(|p| !p.is_empty()),
            ) {
                (_, Some(path)) => RawContent::File(file(path)?),
                (Some(text), None) => RawContent::Text(text.clone()),
                (None, None) => RawContent::Text(String::new()),
            };
            Some(RequestBody::Raw {
                media_type: media_type(kind)?,
                content,
            })
        }
        MorseBodyDto::Multipart { parts } => {
            let mut out = Vec::new();
            for part in parts {
                let name = part.name.trim();
                if name.is_empty() {
                    continue;
                }
                if name.contains(['"', '\r', '\n']) {
                    return Err(format!(
                        "part `{name}`: a name may not hold quotes or line breaks"
                    ));
                }
                let content = match part
                    .file
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                {
                    Some(path) => PartContent::File(file(path)?),
                    None => PartContent::Value(pair_from(part.value.as_deref().unwrap_or(""))),
                };
                let kind = match part
                    .media_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    Some(t) => Some(media_type(t)?),
                    None => None,
                };
                out.push(dit_core::MultipartPart {
                    name: name.to_owned(),
                    content,
                    media_type: kind,
                });
            }
            Some(RequestBody::Multipart(out))
        }
    })
}

pub fn morse_step_dto(step: &dit_core::MorseStep) -> MorseStepDto {
    let (operation, request) = match &step.operation {
        dit_core::StepTarget::Operation(op) => (Some(op.qualified()), None),
        dit_core::StepTarget::Inline(id) => (None, Some(id.clone())),
    };
    MorseStepDto {
        id: step.id.clone(),
        operation,
        request,
        params: pairs_dto(&step.params),
        query: pairs_dto(&step.query),
        headers: pairs_dto(&step.headers),
        body: step.body.as_ref().map(body_dto),
        status: step.expect.status,
        checks: step
            .expect
            .json
            .iter()
            .map(|c| match &c.rule {
                dit_core::ExpectRule::Exists => MorseCheckDto {
                    path: c.path.clone(),
                    rule: "exists".into(),
                    value: String::new(),
                },
                dit_core::ExpectRule::Equals(v) => MorseCheckDto {
                    path: c.path.clone(),
                    rule: "equals".into(),
                    value: v.clone(),
                },
            })
            .collect(),
        capture: step
            .capture
            .iter()
            .map(|c| MorseCaptureDto {
                name: c.name.clone(),
                from: match &c.from {
                    dit_core::Selector::Status => "status".into(),
                    dit_core::Selector::Header(h) => format!("header:{h}"),
                    dit_core::Selector::JsonPath(p) => p.clone(),
                },
            })
            .collect(),
    }
}

/// A step from the page, checked the way the fence reader would check it.
/// Every refusal names the field, so the tab can point at it.
pub fn morse_step_from(dto: &MorseStepDto) -> Result<dit_core::MorseStep, String> {
    let id = dto.id.trim();
    if id.is_empty() || id.contains(char::is_whitespace) {
        return Err("a step id is one word".into());
    }
    let operation = match (&dto.operation, &dto.request) {
        (Some(op), None) => dit_core::StepTarget::Operation(
            dit_core::OperationRef::parse(op)
                .ok_or_else(|| format!("`{op}` is not `<spec>/<operationId>`"))?,
        ),
        (None, Some(request)) => dit_core::StepTarget::Inline(request.trim().to_owned()),
        _ => return Err("a step calls exactly one operation or one request".into()),
    };
    let body = match &dto.body {
        None => None,
        Some(shape) => body_from(shape)?,
    };
    let mut json = Vec::new();
    for check in &dto.checks {
        if check.path.trim().is_empty() {
            continue;
        }
        let rule = match check.rule.as_str() {
            "exists" => dit_core::ExpectRule::Exists,
            "equals" => dit_core::ExpectRule::Equals(check.value.clone()),
            other => return Err(format!("`{other}` is not a check — `exists` or `equals`")),
        };
        json.push(dit_core::JsonCheck {
            path: check.path.trim().to_owned(),
            rule,
        });
    }
    let mut capture = Vec::new();
    for c in &dto.capture {
        if c.name.trim().is_empty() {
            continue;
        }
        let from = dit_core::morse_selector(&c.from).ok_or_else(|| {
            format!(
                "capture `{}`: `{}` is not a selector — `$.path`, `header:Name` or `status`",
                c.name, c.from
            )
        })?;
        capture.push(dit_core::Capture {
            name: c.name.trim().to_owned(),
            from,
        });
    }
    if let Some(status) = dto.status {
        if !(100..=599).contains(&status) {
            return Err(format!("`{status}` is not an HTTP status"));
        }
    }
    Ok(dit_core::MorseStep {
        id: id.to_owned(),
        operation,
        params: pairs_from(&dto.params),
        query: pairs_from(&dto.query),
        headers: pairs_from(&dto.headers),
        body,
        expect: dit_core::Expect {
            status: dto.status,
            json,
        },
        capture,
    })
}

pub fn morse_scenario_detail_dto(detail: &dit_core::MorseScenarioDetail) -> MorseScenarioDetailDto {
    let s = &detail.scenario;
    MorseScenarioDetailDto {
        scenario: s.scenario.clone(),
        path: detail.path.clone(),
        line: detail.line,
        spec_id: s.spec.id.clone(),
        pin: s.spec.commit.clone(),
        env: s.env.clone(),
        requires: s.requires.clone(),
        requests: s
            .requests
            .iter()
            .map(|r| MorseInlineRequestDto {
                id: r.id.clone(),
                method: r.method.clone(),
                path: r.path.clone(),
                summary: r.summary.clone(),
            })
            .collect(),
        steps: s.steps.iter().map(morse_step_dto).collect(),
        fence: detail.fence.clone(),
        editable: detail.editable,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod morse_boundary_tests {
    use super::*;

    fn step_with(body: MorseBodyDto) -> MorseStepDto {
        MorseStepDto {
            id: "one".into(),
            operation: Some("auth/x".into()),
            request: None,
            params: vec![],
            query: vec![],
            headers: vec![],
            body: Some(body),
            status: None,
            checks: vec![],
            capture: vec![],
        }
    }

    #[test]
    fn every_body_shape_survives_the_wire_both_ways() {
        let shapes = [
            // JSON comes back pretty-printed, the way the Body tab shows it.
            MorseBodyDto::Json {
                text: "{\n  \"a\": \"{{b}}\"\n}".into(),
            },
            MorseBodyDto::Form {
                fields: vec![MorsePairDto {
                    key: "grant_type".into(),
                    value: "password".into(),
                }],
            },
            MorseBodyDto::Raw {
                media_type: "application/xml".into(),
                text: Some("<a/>".into()),
                file: None,
            },
            MorseBodyDto::Raw {
                media_type: "image/png".into(),
                text: None,
                file: Some("fixtures/a.png".into()),
            },
            MorseBodyDto::Multipart {
                parts: vec![
                    MorsePartDto {
                        name: "t".into(),
                        value: Some("x".into()),
                        file: None,
                        media_type: None,
                    },
                    MorsePartDto {
                        name: "f".into(),
                        value: None,
                        file: Some("fixtures/a.png".into()),
                        media_type: Some("image/png".into()),
                    },
                ],
            },
        ];
        for shape in shapes {
            let step = morse_step_from(&step_with(shape.clone())).unwrap();
            let back = morse_step_dto(&step).body.unwrap();
            assert_eq!(
                serde_json::to_value(&back).unwrap(),
                serde_json::to_value(&shape).unwrap()
            );
        }
    }

    #[test]
    fn a_body_from_the_page_is_checked_like_a_fence() {
        let bad = [
            MorseBodyDto::Raw {
                media_type: "text/plain\r\nX-Evil: 1".into(),
                text: Some("a".into()),
                file: None,
            },
            MorseBodyDto::Raw {
                media_type: "application/octet-stream".into(),
                text: None,
                file: Some("../../.ssh/id_rsa".into()),
            },
            MorseBodyDto::Multipart {
                parts: vec![MorsePartDto {
                    name: "f".into(),
                    value: None,
                    file: Some(".dit/morse.local.yaml".into()),
                    media_type: None,
                }],
            },
            MorseBodyDto::Multipart {
                parts: vec![MorsePartDto {
                    name: "a\"b".into(),
                    value: Some("x".into()),
                    file: None,
                    media_type: None,
                }],
            },
        ];
        for shape in bad {
            assert!(
                morse_step_from(&step_with(shape.clone())).is_err(),
                "{shape:?}"
            );
        }
        // An empty JSON text is no body, as it was before shapes.
        let none = morse_step_from(&step_with(MorseBodyDto::Json { text: "  ".into() })).unwrap();
        assert!(none.body.is_none());
    }

    #[test]
    fn a_response_body_and_a_captured_value_never_reach_the_page() {
        let outcome = dit_core::RunOutcome {
            scenario: "send:auth/getUser".into(),
            refused: None,
            steps: vec![dit_core::StepOutcome {
                id: "getUser".into(),
                method: "GET".into(),
                url: "http://localhost/users/1".into(),
                status: Some(200),
                duration_ms: 3,
                bytes: Some(32),
                body: Some(r#"{"token":"body-secret"}"#.into()),
                failures: vec![],
                captured: vec![("token".into(), "captured-secret".into())],
                error: None,
            }],
        };
        let wire = serde_json::to_string(&morse_run_dto(&outcome)).unwrap();
        assert!(!wire.contains("body-secret"), "{wire}");
        assert!(!wire.contains("captured-secret"), "{wire}");
        assert!(
            wire.contains("captured token"),
            "that it happened does cross: {wire}"
        );
        assert!(
            wire.contains("\"bytes\":32"),
            "and so does the size: {wire}"
        );
    }
}
