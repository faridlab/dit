//! The three categories every workflow status falls into.
//!
//! Statuses themselves are configured per workspace in
//! `.dit/schema/workflow.yaml` and read as [`crate::WorkflowStatus`]; this
//! module holds only the fixed part — whether a status means work not
//! started, under way, or finished. Boards, readiness and reports reason
//! about categories, so a workspace can rename or add statuses freely.

use serde::{Deserialize, Serialize};

/// Not started, under way, or finished — what a status means, whatever it
/// is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusCategory {
    Todo,
    Doing,
    Done,
}

impl StatusCategory {
    /// The spelling `workflow.yaml` uses for this category.
    pub fn as_str(self) -> &'static str {
        match self {
            StatusCategory::Todo => "todo",
            StatusCategory::Doing => "doing",
            StatusCategory::Done => "done",
        }
    }
}
