//! The workspace as a whole on the wire: status, schema, settings and Markdown rendering.

use dit_core::{DataLayout, Numbering, Workflow, WorkflowStatus};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct StatusInfo {
    pub ok: bool,
    pub version: String,
    pub repo: String,
    pub branch: String,
    pub head: Option<String>,
    pub dirty: bool,
    /// The alias writes are attributed to, if the server knows one.
    pub me: Option<String>,
    /// `workspace`, or `code` when `dit ui` serves a repository that is not a
    /// workspace: only its code map, read-only.
    pub mode: String,
    /// Files at HEAD that could not be read — their issues are missing from
    /// every list until the file is fixed.
    pub unreadable: Vec<UnreadableFileDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct UnreadableFileDto {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SchemaDto {
    pub workflow: WorkflowDto,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WorkflowDto {
    pub statuses: Vec<StatusDto>,
    pub transitions: Vec<TransitionDto>,
    pub derived: Vec<DerivedDto>,
    /// The lane registry (ADR 0015); empty when the workspace declares none.
    pub lanes: Vec<LaneDto>,
    /// The coordination knobs (ADR 0015) the UI needs to render claim age.
    pub coordination: CoordinationDto,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LaneDto {
    pub id: String,
    pub label: String,
    pub owners: Vec<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CoordinationDto {
    pub claim_ttl_minutes: u32,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct StatusDto {
    pub id: String,
    pub label: String,
    pub category: String,
    pub terminal: bool,
    pub wip_limit: Option<u32>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct TransitionDto {
    pub from: Vec<String>,
    pub to: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DerivedDto {
    pub on: String,
    pub implies: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct RenderInputDto {
    pub text: String,
}

/// The workspace's user-facing configuration (ADRs 0005 + 0007) — the thing
/// `dit ui` shows so the layout is never a surprise and never a CLI-only
/// knob. Both fields are closed enums on the wire; there is no free-form
/// path to mistype into.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SettingsDto {
    /// `root` or `dotdir` — where issue content lives.
    pub layout: String,
    /// `local` or `on-merge` — when an issue gets its `number:`.
    pub numbering: String,
    /// Template names creation can seed a body from.
    pub templates: Vec<String>,
    /// The alias writes are attributed to — the same value `/api/status`
    /// shows. Absent when the server knows nobody.
    pub me: Option<String>,
}

/// The change request. Absent fields are untouched — the same contract as
/// the issue patch.
#[derive(Debug, Deserialize, Default, TS)]
#[ts(export)]
pub struct SetSettingsDto {
    #[serde(default)]
    #[ts(optional)]
    pub layout: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub numbering: Option<String>,
    /// The alias later writes are attributed to. Saved in the clone's git
    /// config (never committed); lowercase letters, digits and dashes.
    #[serde(default)]
    #[ts(optional)]
    pub me: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RenderOutputDto {
    pub html: String,
}

pub fn parse_layout(text: &str) -> Option<DataLayout> {
    DataLayout::parse(text)
}

pub fn parse_numbering(text: &str) -> Option<Numbering> {
    Numbering::parse(text)
}

/// The settings projection: read straight off the facade, no interpretation.
/// `me` is the server's current alias, passed in because it is process state
/// (the facade only knows what the clone saved).
pub fn settings_dto(dit: &dit_core::Dit, me: &str) -> SettingsDto {
    SettingsDto {
        layout: dit.layout().as_str().to_owned(),
        numbering: dit.config().numbering.as_str().to_owned(),
        templates: dit.templates(),
        me: (!me.is_empty()).then(|| me.to_owned()),
    }
}

pub fn status_dto(status: &WorkflowStatus) -> StatusDto {
    StatusDto {
        id: status.id.clone(),
        label: status.label.clone(),
        category: status.category.as_str().to_owned(),
        terminal: status.terminal,
        wip_limit: status.wip_limit,
    }
}

pub fn schema_dto(workflow: &Workflow) -> SchemaDto {
    SchemaDto {
        workflow: WorkflowDto {
            statuses: workflow.statuses.iter().map(status_dto).collect(),
            transitions: workflow
                .transitions
                .iter()
                .map(|t| TransitionDto {
                    from: t.from.clone(),
                    to: t.to.clone(),
                })
                .collect(),
            derived: workflow
                .derived
                .iter()
                .map(|d| DerivedDto {
                    on: match d.signal {
                        dit_core::DerivedSignal::CommitTrailer => "commit_trailer",
                        dit_core::DerivedSignal::PrMerged => "pr_merged",
                    }
                    .to_owned(),
                    implies: d.implies.clone(),
                })
                .collect(),
            lanes: workflow
                .lanes
                .iter()
                .map(|l| LaneDto {
                    id: l.id.clone(),
                    label: l.label.clone(),
                    owners: l.owners.clone(),
                })
                .collect(),
            coordination: CoordinationDto {
                claim_ttl_minutes: workflow.coordination.claim_ttl_minutes,
            },
        },
    }
}
