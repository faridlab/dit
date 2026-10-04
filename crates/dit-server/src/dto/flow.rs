//! The flow diagram (ADR 0019, ADR 0020) on the wire.

use serde::Serialize;
use ts_rs::TS;

use crate::dto::issues::priority_str;

/// The flow diagram (ADR 0019): every flow with its member count.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowSummaryDto {
    pub name: String,
    pub issues: usize,
}

/// One flow rendered as a diagram: nodes on a computed stage grid, edges
/// from `blocked_by`, the critical path highlighted.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowBoardDto {
    /// Absent for the union of every flow.
    pub name: Option<String>,
    pub lanes: Vec<FlowLaneDto>,
    /// The authored columns (ADR 0020); empty when this flow has no fence.
    pub phases: Vec<FlowPhaseDto>,
    pub groups: Vec<FlowGroupDto>,
    /// A trailing "Unphased" column is drawn.
    pub unphased: bool,
    /// Why the fence could not be used, when there is one and it could not.
    pub shape_problem: Option<FlowShapeProblemDto>,
    pub stages: usize,
    pub nodes: Vec<FlowNodeDto>,
    pub edges: Vec<FlowEdgeDto>,
    /// The critical path, root first, as issue ids.
    pub main_path: Vec<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowPhaseDto {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowGroupDto {
    pub id: String,
    pub label: String,
    /// `null` is the unlaned band.
    pub lane: Option<String>,
    /// Phase ids the frame covers.
    pub phases: Vec<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowShapeProblemDto {
    pub path: String,
    pub line: usize,
    pub detail: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowLaneDto {
    /// Absent for the Unlaned band.
    pub id: Option<String>,
    pub label: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowNodeDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    /// `task` | `bug` | `story` | `spike` | `chore`.
    pub kind: String,
    pub status: String,
    pub status_label: String,
    pub category: Option<String>,
    pub priority: Option<String>,
    pub lane: Option<String>,
    /// The computed column.
    pub stage: usize,
    /// Draw order within the (lane, stage) cell.
    pub row: usize,
    /// Every phase this issue's labels claim; more than one is legal and is
    /// shown rather than hidden.
    pub phases: Vec<String>,
    /// `ready` | `not_pickable` | `blocked`.
    pub readiness: String,
    /// Blockers that are not members of this board: they gate the node but
    /// cannot be drawn, so they travel with it by name.
    pub outside_blockers: Vec<FlowOutsideBlockerDto>,
    pub claim: Option<FlowClaimDto>,
    /// Commits that have touched this issue — derived, never authored.
    pub commits: usize,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowOutsideBlockerDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub status_label: String,
    /// Through the gate already — it no longer holds the node.
    pub satisfied: bool,
    /// Not in the index at all: a dangling reference.
    pub gone: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowClaimDto {
    pub claimed_by: String,
    pub claimed_at: String,
    pub stale: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FlowEdgeDto {
    pub from: String,
    pub to: String,
    /// `satisfied` | `unsatisfied` | `broken`.
    pub disposition: String,
    /// True for `blocked_by`, false for the non-gating `fed_by`.
    pub gating: bool,
    /// The blocker sits in a later column than what it blocks.
    pub backward: bool,
    /// What the fence says this arrow means.
    pub label: Option<String>,
}

pub fn flow_summary_dto(s: &dit_core::FlowSummary) -> FlowSummaryDto {
    FlowSummaryDto {
        name: s.name.clone(),
        issues: s.issues,
    }
}

pub fn flow_board_dto(board: &dit_core::FlowBoard) -> FlowBoardDto {
    FlowBoardDto {
        name: board.name.clone(),
        stages: board.stages,
        main_path: board
            .main_path
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        lanes: board
            .lanes
            .iter()
            .map(|lane| FlowLaneDto {
                id: lane.id.clone(),
                label: lane.label.clone(),
            })
            .collect(),
        phases: board
            .phases
            .iter()
            .map(|p| FlowPhaseDto {
                id: p.id.clone(),
                label: p.label.clone(),
            })
            .collect(),
        groups: board
            .groups
            .iter()
            .map(|g| FlowGroupDto {
                id: g.id.clone(),
                label: g.label.clone(),
                lane: g.lane.clone(),
                phases: g.phases.clone(),
            })
            .collect(),
        unphased: board.unphased,
        shape_problem: board.shape_problem.as_ref().map(|p| FlowShapeProblemDto {
            path: p.path.clone(),
            line: p.line,
            detail: p.detail.clone(),
        }),
        nodes: board
            .nodes
            .iter()
            .map(|n| FlowNodeDto {
                id: n.id.as_str().to_owned(),
                short_ref: n.short_ref.clone(),
                number: n.number,
                title: n.title.clone(),
                kind: n.kind.as_str().to_owned(),
                status: n.status.clone(),
                status_label: n.status_label.clone(),
                category: n.category.map(|c| c.as_str().to_owned()),
                priority: n.priority.map(priority_str),
                lane: n.lane.clone(),
                stage: n.stage,
                row: n.row,
                phases: n.phases.clone(),
                readiness: match n.readiness {
                    dit_core::Readiness::Ready => "ready".into(),
                    dit_core::Readiness::NotPickable => "not_pickable".into(),
                    dit_core::Readiness::Blocked { .. } => "blocked".into(),
                    dit_core::Readiness::Unproven { .. } => "unproven".into(),
                },
                outside_blockers: n
                    .outside_blockers
                    .iter()
                    .map(|o| FlowOutsideBlockerDto {
                        id: o.id.as_str().to_owned(),
                        short_ref: o.short_ref.clone(),
                        number: o.number,
                        title: o.title.clone(),
                        status_label: o.status_label.clone(),
                        satisfied: o.satisfied,
                        gone: o.gone,
                    })
                    .collect(),
                commits: n.commits,
                claim: n.claim.as_ref().map(|c| FlowClaimDto {
                    claimed_by: c.claimed_by.clone(),
                    claimed_at: c.claimed_at.clone(),
                    stale: c.stale,
                }),
            })
            .collect(),
        edges: board
            .edges
            .iter()
            .map(|e| FlowEdgeDto {
                from: e.from.as_str().to_owned(),
                to: e.to.as_str().to_owned(),
                gating: e.gating,
                backward: e.backward,
                label: e.label.clone(),
                disposition: match e.disposition {
                    dit_core::EdgeDisposition::Satisfied => "satisfied".into(),
                    dit_core::EdgeDisposition::Unsatisfied => "unsatisfied".into(),
                    dit_core::EdgeDisposition::Broken => "broken".into(),
                },
            })
            .collect(),
    }
}
