//! The AI context of the issue on its context page (ADR 0041): the section a
//! session reads first. It is shown whole or not at all — a brief with half
//! its criteria reads as the whole brief — and one that cannot be read is its
//! problems, never a brief.

use std::collections::BTreeMap;

use dit_model::{AiContextRead, DocPath, Issue};

use super::{
    clip, code_pointer, render::content_json, CodeRootState, DecisionItem, DecisionState, Locator,
    Pages, Pointer, Purse, NAME_CHARS,
};
use crate::FollowUp;

/// What the issue's AI context says, and where the places it names lead.
#[derive(Debug, Clone, PartialEq)]
pub struct AiContextSection {
    pub read: AiContextRead,
    /// Where it says to start; `None` when it is not present, or the budget
    /// had no room for all of it.
    pub start: Option<AiContextStart>,
    /// The command that prints it; none when there is nothing to print.
    pub more: Vec<FollowUp>,
}

/// The places an AI context names, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiContextStart {
    pub docs: Vec<DocPointer>,
    pub code: Vec<Pointer>,
}

/// A page an AI context names, and what is known of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocPointer {
    pub pointer: Pointer,
    pub title: Option<String>,
    pub doc_kind: Option<String>,
    /// Whether it stands, when it is a decision.
    pub decision_state: Option<DecisionState>,
}

/// The pages the issue's AI context names.
pub(super) fn pages_named(read: &AiContextRead) -> Vec<String> {
    let AiContextRead::Present { context, .. } = read else {
        return Vec::new();
    };
    let docs = context.docs().iter().map(DocPath::as_str);
    docs.map(str::to_owned).collect()
}

/// The issue's AI context as its file holds it.
pub(super) fn read(issue: &Issue) -> AiContextRead {
    dit_parse::read_ai_context_entry(issue.ai_context.as_deref())
}

impl AiContextSection {
    pub(super) fn new(
        read: AiContextRead,
        pages: &Pages<'_>,
        decisions: &[DecisionItem],
        roots: &BTreeMap<&str, CodeRootState>,
        purse: &mut Purse,
        show: FollowUp,
    ) -> AiContextSection {
        let start = match &read {
            AiContextRead::Present { context, .. } => {
                let start = AiContextStart {
                    docs: pages_named(&read)
                        .into_iter()
                        .map(|path| DocPointer::to(path, pages, decisions))
                        .collect(),
                    code: context
                        .code()
                        .iter()
                        .map(|at| code_pointer(at, roots))
                        .collect(),
                };
                purse.pay(&content_json(context, &start)).then_some(start)
            }
            _ => None,
        };
        AiContextSection {
            more: match read {
                AiContextRead::Absent => Vec::new(),
                _ => vec![show],
            },
            read,
            start,
        }
    }
}

impl DocPointer {
    fn to(path: String, pages: &Pages<'_>, decisions: &[DecisionItem]) -> DocPointer {
        let decision = decisions.iter().find(|d| d.path == path);
        let (unreachable, head) = pages.look(&path);
        DocPointer {
            decision_state: decision.map(|d| d.state),
            // Shorter than elsewhere, so that a full brief with eight titled
            // pages is not over the default budget.
            title: head
                .and_then(|h| h.title.as_deref())
                .map(|t| clip(t, NAME_CHARS).0),
            doc_kind: head.and_then(|h| h.kind.clone()),
            pointer: Pointer {
                locator: Locator::Doc { path },
                unreachable,
            },
        }
    }
}
