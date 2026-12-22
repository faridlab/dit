//! Repairing numbers held by more than one issue (ADR 0038): the oldest
//! holder keeps the number, every later one gets a new one. Ids, short refs
//! and folders never change. Text that says `#N` is reported and left alone —
//! nothing can know which of the holders its writer meant.

use std::collections::BTreeSet;

use dit_model::{is_generated_index, FieldPatch, IssueId, Numbering, DOC_ROOTS, RELEASES_DIR};

use crate::{Dit, DitError};

/// What repairing the duplicated numbers changes, and what a person has to
/// check by hand afterwards.
#[derive(Debug, Clone, Default)]
pub struct DuplicateRenumber {
    /// In the order the new numbers are handed out: oldest issue first.
    pub moves: Vec<NumberMove>,
    /// Lines of committed text naming a duplicated number.
    pub mentions: Vec<NumberMention>,
}

/// One issue leaving a number it shares.
#[derive(Debug, Clone)]
pub struct NumberMove {
    pub id: IssueId,
    pub title: String,
    pub from: u32,
    pub to: u32,
    /// The issue that keeps `from`.
    pub keeper: IssueId,
    pub keeper_title: String,
}

/// A `#N` in an issue, comment, page or release plan.
#[derive(Debug, Clone)]
pub struct NumberMention {
    pub path: String,
    pub line: u32,
    pub numbers: Vec<u32>,
    pub text: String,
}

impl Dit {
    /// The dry run: what [`Dit::renumber_duplicates`] would do. Writes nothing.
    pub fn plan_duplicate_renumber(&mut self) -> Result<DuplicateRenumber, DitError> {
        self.ensure_local_numbering()?;
        self.catch_up()?;
        self.duplicate_plan()
    }

    /// Give every issue but the oldest holder of a duplicated number a new
    /// one, in one commit. The plan is made under the write lock, so no other
    /// writer can take one of the new numbers in between.
    pub fn renumber_duplicates(&mut self) -> Result<DuplicateRenumber, DitError> {
        self.ensure_local_numbering()?;
        self.ensure_clean_for_renumber()?;
        let mut tx = self.transaction("dit")?;
        tx.dit.catch_up()?;
        let plan = tx.dit.duplicate_plan()?;
        let mut record = String::new();
        for m in &plan.moves {
            tx.set_fields(
                &m.id,
                FieldPatch {
                    number: Some(m.to),
                    ..FieldPatch::default()
                },
            )?;
            record.push_str(&format!(
                "\n#{} -> #{} {}",
                m.from,
                m.to,
                m.id.short_ref().as_str()
            ));
        }
        tx.commit(&format!(
            "dit renumber: {} issue(s) off shared numbers\n{record}",
            plan.moves.len()
        ))?;
        Ok(plan)
    }

    pub(crate) fn ensure_local_numbering(&self) -> Result<(), DitError> {
        if matches!(self.config.numbering, Numbering::Local) {
            return Ok(());
        }
        Err(DitError::Refuse(format!(
            "numbers are assigned on merge here (`numbering: {}`) — merge \
             serialization owns assignment, so this command is for `local` \
             workspaces",
            self.config.numbering.as_str()
        )))
    }

    pub(crate) fn ensure_clean_for_renumber(&self) -> Result<(), DitError> {
        if self.repo.is_clean().unwrap_or(false) {
            return Ok(());
        }
        Err(DitError::Refuse(
            "the working tree is not clean — commit or stash before renumbering".into(),
        ))
    }

    fn duplicate_plan(&self) -> Result<DuplicateRenumber, DitError> {
        let title = |id: &IssueId| -> Result<String, DitError> {
            Ok(self
                .index
                .get_issue(id)?
                .map(|hit| hit.issue.title)
                .unwrap_or_default())
        };
        let mut shared = BTreeSet::new();
        // (moving id, its old number, the keeper)
        let mut leaving: Vec<(IssueId, u32, IssueId)> = Vec::new();
        for (number, holders) in self.index.duplicate_numbers()? {
            // Ids sort by creation time, so the first holder is the oldest.
            let mut ids = Vec::new();
            for text in &holders {
                ids.push(IssueId::parse(text).map_err(|e| {
                    DitError::Refuse(format!("the index holds a bad id `{text}`: {e}"))
                })?);
            }
            let Some((keeper, rest)) = ids.split_first() else {
                continue;
            };
            shared.insert(number);
            leaving.extend(rest.iter().map(|id| (*id, number, *keeper)));
        }
        if leaving.is_empty() {
            return Ok(DuplicateRenumber::default());
        }
        leaving.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));

        let mut next = self.store.highest_issue_number()?.unwrap_or(0);
        let mut moves = Vec::new();
        for (id, from, keeper) in leaving {
            next = next.saturating_add(1);
            moves.push(NumberMove {
                id,
                title: title(&id)?,
                from,
                to: next,
                keeper,
                keeper_title: title(&keeper)?,
            });
        }
        Ok(DuplicateRenumber {
            moves,
            mentions: self.number_mentions(&shared)?,
        })
    }

    /// Committed lines naming one of `numbers` as `#N`.
    fn number_mentions(&self, numbers: &BTreeSet<u32>) -> Result<Vec<NumberMention>, DitError> {
        let layout = self.store.layout();
        let mut roots = vec![layout.content_root_rel("issues"), RELEASES_DIR.to_owned()];
        roots.extend(DOC_ROOTS.iter().map(|root| layout.content_root_rel(root)));
        let mut mentions = Vec::new();
        for hit in self.repo.grep_head("#[0-9]", &roots)? {
            // The generated index is rewritten from the issues, not by hand.
            if is_generated_index(&hit.path, layout.kind()) {
                continue;
            }
            let named: Vec<u32> = numbers_named(&hit.text)
                .into_iter()
                .filter(|n| numbers.contains(n))
                .collect();
            if !named.is_empty() {
                mentions.push(NumberMention {
                    path: hit.path,
                    line: hit.line,
                    numbers: named,
                    text: hit.text,
                });
            }
        }
        Ok(mentions)
    }
}

/// The numbers a line names as `#N`, each once. A `#` glued to a word before
/// it (`page#3`, `&#39;`) or digits running into letters (a colour, a short
/// ref) do not name an issue.
fn numbers_named(line: &str) -> BTreeSet<u32> {
    let mut found = BTreeSet::new();
    for (at, _) in line.match_indices('#') {
        let glued = line[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '#' | '&' | '_'));
        if glued {
            continue;
        }
        let rest = &line[at + 1..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let runs_on = rest[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if !runs_on {
            if let Ok(n) = rest[..end].parse() {
                found.insert(n);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::numbers_named;

    #[test]
    fn only_a_free_standing_hash_number_names_an_issue() {
        let named: Vec<u32> = numbers_named("#1, (#13) and #1; page#3 &#39; #4a ##5 #")
            .into_iter()
            .collect();
        assert_eq!(named, vec![1, 13]);
    }
}
