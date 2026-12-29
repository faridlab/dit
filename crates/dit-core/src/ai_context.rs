//! The AI context of an issue (ADR 0041): what its author wrote for an AI
//! session, read from the index and written like any other field.

use dit_model::{AiContext, AiContextDraft, AiContextRead, IssueId};
use dit_store::StoreError;

use crate::{Dit, DitError, Transaction};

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
}

impl Transaction<'_> {
    /// Stage the issue's AI context, all of it. A draft that breaks a rule of
    /// the schema, or whose summary repeats the title, is refused. `false`
    /// when the issue already says exactly this.
    pub fn set_ai_context(
        &mut self,
        id: &IssueId,
        draft: AiContextDraft,
    ) -> Result<bool, DitError> {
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
fn answered(result: Result<bool, StoreError>) -> Result<bool, DitError> {
    result.map_err(|e| match e {
        StoreError::AiContext(why) => DitError::Refuse(why.to_string()),
        other => other.into(),
    })
}
