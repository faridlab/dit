//! The AI context of an issue (ADR 0041): what its author wrote for an AI
//! session, read from the index and written like any other field.

use std::collections::HashSet;

use dit_model::{AiContext, AiContextDraft, AiContextRead, DocPath, IssueId, DOC_ROOTS};
use dit_parse::AiContextChange;
use dit_store::StoreError;

use crate::page::{code_pointer, root_states, Locator, Pointer, Unreachable};
use crate::{Dit, DitError, Transaction};

/// The open issues of one lane, and what the AI context of each holds.
#[derive(Debug, Clone, PartialEq)]
pub struct AiContextReport {
    pub issues: Vec<BriefedIssue>,
    /// Issue files that do not parse. Their lane is in the file, so any of
    /// them may belong here.
    pub unreadable_issues: usize,
}

/// One open issue and its AI context.
#[derive(Debug, Clone, PartialEq)]
pub struct BriefedIssue {
    pub id: IssueId,
    pub number: Option<u32>,
    pub title: String,
    pub read: AiContextRead,
    /// The places a present AI context names that cannot be reached here.
    pub unreachable: Vec<Pointer>,
}

impl Dit {
    /// The AI context of one issue: absent, present, invalid, or of a version
    /// this DIT does not read.
    pub fn ai_context(&self, id: &IssueId) -> Result<AiContextRead, DitError> {
        let hit = self
            .index
            .get_issue(id)?
            .ok_or_else(|| DitError::NotFound(id.as_str().to_owned()))?;
        Ok(dit_parse::read_ai_context_entry(
            hit.issue.ai_context.as_deref(),
        ))
    }

    /// The open issues of one lane by number, and what their AI context
    /// holds. A report: nothing reads it, and it changes no readiness.
    pub fn ai_context_check(&self, lane: &str) -> Result<AiContextReport, DitError> {
        let exits = self.workflow.exit_statuses();
        let mut open = self.all_issues()?;
        open.retain(|hit| {
            let status = hit.issue.status.as_str();
            hit.issue.lane.as_deref() == Some(lane)
                && !self.workflow.is_terminal(status)
                && !exits.contains(&status)
        });
        open.sort_by_key(|hit| (hit.issue.number.is_none(), hit.issue.number, hit.issue.id));

        let prefix = self.layout().content_prefix();
        let mut pages = HashSet::new();
        for root in DOC_ROOTS {
            let listed = self.repo.ls_tree(&format!("{prefix}{root}"))?;
            pages.extend(listed.into_iter().map(|(path, _)| path));
        }
        let roots = self.code_root_views()?;
        let roots = root_states(&roots);
        let issues = open
            .into_iter()
            .map(|hit| {
                let read = dit_parse::read_ai_context_entry(hit.issue.ai_context.as_deref());
                let mut pointers = Vec::new();
                if let AiContextRead::Present { context, .. } = &read {
                    let docs = context.docs().iter().map(DocPath::as_str);
                    pointers.extend(docs.map(|doc| {
                        Pointer {
                            unreachable: (!pages.contains(&format!("{prefix}{doc}")))
                                .then_some(Unreachable::Missing),
                            locator: Locator::Doc { path: doc.into() },
                        }
                    }));
                    pointers.extend(context.code().iter().map(|at| code_pointer(at, &roots)));
                }
                pointers.retain(|p| p.unreachable.is_some());
                BriefedIssue {
                    id: hit.issue.id,
                    number: hit.issue.number,
                    title: hit.issue.title,
                    read,
                    unreachable: pointers,
                }
            })
            .collect();
        Ok(AiContextReport {
            issues,
            unreadable_issues: self.broken_files()?.issues(),
        })
    }
}

impl Transaction<'_> {
    /// Stage the issue's AI context, all of it. A draft that breaks a rule of
    /// the schema, or whose summary repeats the title, is refused. Answers
    /// whether the issue changes, and which comments in its file go with what
    /// they stood on.
    pub fn set_ai_context(
        &mut self,
        id: &IssueId,
        draft: AiContextDraft,
    ) -> Result<AiContextChange, DitError> {
        let context = AiContext::new(draft).map_err(|problems| {
            let all: Vec<String> = problems.iter().map(ToString::to_string).collect();
            DitError::Refuse(format!("the AI context was not saved — {}", all.join("; ")))
        })?;
        // An issue made in this same transaction is not in the index yet, and
        // goes without this check.
        if let Some(hit) = self.dit.index.get_issue(id)? {
            if hit.issue.title.trim().to_lowercase() == context.summary().to_lowercase() {
                return Err(DitError::Refuse(
                    "the AI context was not saved — the summary repeats the title: say what is \
                     true when the work is done"
                        .into(),
                ));
            }
        }
        answered(self.store_tx.set_ai_context(id, &context))
    }

    /// Stage the removal of the issue's AI context. `false` when it has none.
    pub fn clear_ai_context(&mut self, id: &IssueId) -> Result<bool, DitError> {
        answered(self.store_tx.clear_ai_context(id))
    }
}

/// A stored block nobody may overwrite is a refusal, not a broken store.
fn answered<T>(result: Result<T, StoreError>) -> Result<T, DitError> {
    result.map_err(|e| match e {
        StoreError::AiContext(why) => DitError::Refuse(why.to_string()),
        other => other.into(),
    })
}
