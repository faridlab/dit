//! Issues: reading them from the index, resolving a reference a person
//! typed, their comments and field history, and the writes that create and
//! change them. Issue templates live here too — they seed an issue's body.

use dit_index::{IndexedIssue, WorkspaceComment};
use dit_model::{Comment, FieldPatch, IssueDraft, IssueId, Numbering, StoredFieldEvent};
use time::OffsetDateTime;

use crate::{Dit, DitError, Transaction};

/// Build the ambiguity error (ADR 0018): every candidate named with its id
/// and title, so the caller can restate the reference without a round trip.
fn ambiguous(needle: &str, candidates: Vec<(String, String)>) -> DitError {
    let listing = candidates
        .iter()
        .map(|(id, title)| format!("{id} ({title})"))
        .collect::<Vec<_>>()
        .join(", ");
    DitError::Ambiguous {
        needle: needle.to_owned(),
        count: candidates.len(),
        listing,
    }
}

/// One page of a query's matches, and how many there are in all.
#[derive(Debug, Clone)]
pub struct IssuePage {
    pub total: usize,
    pub issues: Vec<IndexedIssue>,
}

impl Dit {
    /// The workspace's issue-template names, alphabetical — what `dit
    /// templates list` shows and the UI offers.
    pub fn templates(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.store.layout().templates_dir())
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        name.strip_suffix(".md").map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort_unstable();
        names
    }

    /// Path of a named issue template. None when the name could not be a
    /// template file (shape check only — existence is the caller's question).
    pub fn template_path(&self, name: &str) -> Option<std::path::PathBuf> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return None;
        }
        Some(
            self.store
                .layout()
                .templates_dir()
                .join(format!("{name}.md")),
        )
    }

    /// A template's body text, when it exists.
    fn template_text(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.template_path(name)?).ok()
    }

    /// One issue by full id, 7-character short ref, or `#N` number handle
    /// (ADR 0007 — `#12` is display sugar over the frontmatter number, and
    /// `#Q2R7VN8` the same sugar over a short ref). Answers from the index
    /// like every read; the filesystem is never consulted.
    pub fn get(&self, needle: &str) -> Result<Option<IndexedIssue>, DitError> {
        let stripped = needle.strip_prefix('#').unwrap_or(needle);
        if needle.starts_with('#') {
            if let Ok(n) = stripped.parse::<u32>() {
                if n > 0 {
                    return Ok(self.index.issues_with_number(n)?.into_iter().next());
                }
            }
        }
        if stripped.len() == 26 {
            if let Ok(id) = IssueId::parse(stripped) {
                return self.index.get_issue(&id).map_err(DitError::Index);
            }
        }
        // Short refs go through the same compiled-query path as user queries,
        // so there is one resolution mechanism, not two.
        let query = dit_query::Query {
            filter: Some(dit_query::Expr::Cmp {
                field: dit_query::Field::ShortRef,
                op: dit_query::Op::Eq,
                value: dit_query::Val::Str(stripped.to_owned()),
            }),
            order: vec![],
            limit: Some(2),
        };
        let compiled = dit_query::compile(&query, None, OffsetDateTime::now_utc())
            .map_err(dit_query::QueryError::from)?;
        let hits = self.index.list_issues(&compiled)?;
        Ok(hits.into_iter().next())
    }

    /// Run a DQL query. `me` is the current user's alias — the one piece of
    /// context `@me` needs that cannot be derived from the workspace.
    pub fn query(&self, dql: &str, me: Option<&str>) -> Result<Vec<IndexedIssue>, DitError> {
        let compiled = dit_query::compile_str(dql, me, OffsetDateTime::now_utc())?;
        Ok(self.index.list_issues(&compiled)?)
    }

    /// How many issues the query matches — all of them, whatever page or
    /// `LIMIT` a listing of them stops at.
    pub fn count(&self, dql: &str, me: Option<&str>) -> Result<usize, DitError> {
        let compiled = dit_query::compile_str(dql, me, OffsetDateTime::now_utc())?;
        Ok(self.index.count_issues(&compiled)?)
    }

    /// One page of a query's matches — `limit` from `offset`, in the
    /// listing's order — with how many there are in all. A `LIMIT` in the
    /// query caps the set the pages are cut from.
    pub fn query_page(
        &self,
        dql: &str,
        me: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<IssuePage, DitError> {
        let compiled = dit_query::compile_str(dql, me, OffsetDateTime::now_utc())?;
        let matches = self.index.count_issues(&compiled)?;
        let total = compiled
            .limit
            .map_or(matches, |cap| matches.min(cap as usize));
        let end = offset.saturating_add(limit).min(total);
        let issues = if offset >= end {
            Vec::new()
        } else {
            let at = u32::try_from(offset).unwrap_or(u32::MAX);
            let len = u32::try_from(end - offset).unwrap_or(u32::MAX);
            self.index.issues_page(&compiled, at, len)?
        };
        Ok(IssuePage { total, issues })
    }

    /// Every issue in the workspace, unpaged. A listing a person reads is a
    /// page; a derivation — a flow, a lane, readiness, the board, the
    /// generated index — reads this, or it silently leaves out every issue
    /// past the page.
    pub(crate) fn all_issues(&self) -> Result<Vec<IndexedIssue>, DitError> {
        Ok(self.index.all_issues()?)
    }

    /// Resolve a reference to exactly one issue, or refuse (ADR 0018). The
    /// same ladder as [`Dit::get`] — `#N`, full id, short ref — but a
    /// reference matching several issues (duplicate numbers exist in real
    /// workspaces) is [`DitError::Ambiguous`] naming the candidates, never a
    /// silently chosen first hit. Every *acting* path resolves through here;
    /// `get` keeps its display semantics.
    pub fn resolve(&self, needle: &str) -> Result<IssueId, DitError> {
        let stripped = needle.strip_prefix('#').unwrap_or(needle);
        if needle.starts_with('#') {
            if let Ok(n) = stripped.parse::<u32>() {
                if n > 0 {
                    let holders = self.index.issues_with_number(n)?;
                    return match holders.as_slice() {
                        [one] => Ok(one.issue.id),
                        [] => Err(DitError::NotFound(needle.to_owned())),
                        many => Err(ambiguous(
                            needle,
                            many.iter()
                                .map(|h| (h.issue.id.as_str().to_owned(), h.issue.title.clone()))
                                .collect(),
                        )),
                    };
                }
            }
        }
        if stripped.len() == 26 {
            if let Ok(id) = IssueId::parse(stripped) {
                return match self.index.get_issue(&id)? {
                    Some(_) => Ok(id),
                    None => return Err(DitError::NotFound(needle.to_owned())),
                };
            }
        }
        let query = dit_query::Query {
            filter: Some(dit_query::Expr::Cmp {
                field: dit_query::Field::ShortRef,
                op: dit_query::Op::Eq,
                value: dit_query::Val::Str(stripped.to_owned()),
            }),
            order: vec![],
            limit: Some(2),
        };
        let compiled = dit_query::compile(&query, None, OffsetDateTime::now_utc())
            .map_err(dit_query::QueryError::from)?;
        match self.index.list_issues(&compiled)?.as_slice() {
            [one] => Ok(one.issue.id),
            [] => Err(DitError::NotFound(needle.to_owned())),
            many => Err(ambiguous(
                needle,
                many.iter()
                    .map(|h| (h.issue.id.as_str().to_owned(), h.issue.title.clone()))
                    .collect(),
            )),
        }
    }

    /// Field history of one issue, oldest first.
    pub fn history(
        &self,
        id: &IssueId,
        field: Option<&str>,
    ) -> Result<Vec<StoredFieldEvent>, DitError> {
        Ok(self.index.field_events(id, field)?)
    }

    /// Comments of one issue, oldest first.
    pub fn comments(&self, id: &IssueId) -> Result<Vec<Comment>, DitError> {
        Ok(self.index.comments_for(id)?)
    }

    /// The most recent comments across the whole workspace, newest first,
    /// each joined to its issue — what a timeline shows.
    pub fn recent_comments(&self, limit: usize) -> Result<Vec<WorkspaceComment>, DitError> {
        Ok(self.index.recent_comments(limit.clamp(1, 500))?)
    }
}

impl<'a> Transaction<'a> {
    /// Create an issue. An empty body is seeded from the workspace's template
    /// for the draft's kind (falling back to `default.md`), so every delivery
    /// surface — CLI, server, bot — writes the same shape. Under
    /// `numbering: local` (ADR 0007) a missing number is assigned
    /// `max(existing) + 1` from the issue files; callers never choose it.
    pub fn create_issue(&mut self, mut draft: IssueDraft) -> Result<IssueId, DitError> {
        if let Some(s) = &draft.status {
            if !self.dit.workflow.contains_status(s) {
                return Err(DitError::Refuse(format!(
                    "`{s}` is not one of this workflow's statuses — create the issue, then \
                     `dit issue set --force status={s}` if you truly mean it"
                )));
            }
        }
        self.assign_number(&mut draft)?;
        if draft.body.trim().is_empty() {
            let kind = draft.kind.as_str().to_owned();
            if let Some(text) = self
                .dit
                .template_text(&kind)
                .or_else(|| self.dit.template_text("default"))
            {
                draft.body = text;
            }
        }
        Ok(self.store_tx.create_issue(draft)?)
    }

    /// [`Transaction::create_issue`] with an explicit template name (`dit
    /// issue new --template bug`). A missing template is an error, not a
    /// silent fallback — the user asked for a shape by name.
    pub fn create_issue_from_template(
        &mut self,
        mut draft: IssueDraft,
        template: &str,
    ) -> Result<IssueId, DitError> {
        match self.dit.template_path(template) {
            Some(path) if path.is_file() => {
                if draft.body.trim().is_empty() {
                    draft.body = std::fs::read_to_string(&path)?;
                }
            }
            _ => return Err(DitError::TemplateMissing(template.to_owned())),
        }
        self.assign_number(&mut draft)?;
        Ok(self.store_tx.create_issue(draft)?)
    }

    /// Fill in `number` per the workspace's numbering policy. Explicitly-set
    /// numbers and `on-merge` workspaces are left alone — the bot owns
    /// assignment there (ADR 0007).
    fn assign_number(&mut self, draft: &mut IssueDraft) -> Result<(), DitError> {
        if draft.number.is_some() || !matches!(self.dit.config.numbering, Numbering::Local) {
            return Ok(());
        }
        let next = match self.number_cursor {
            Some(n) => n + 1,
            // From the files, not the index: this runs under the write lock,
            // and the files are what that lock protects.
            None => self
                .dit
                .store
                .highest_issue_number()?
                .map_or(1, |n| n.saturating_add(1)),
        };
        self.number_cursor = Some(next);
        draft.number = Some(next);
        Ok(())
    }

    /// Stage a field patch on an issue. A status the workflow does not
    /// know is refused; [`Transaction::set_fields_opts`] can force it.
    pub fn set_fields(&mut self, id: &IssueId, patch: FieldPatch) -> Result<(), DitError> {
        self.set_fields_opts(id, patch, false)
    }

    /// [`Transaction::set_fields`] with the `--force` escape for the status
    /// membership check (ADR 0015): today only a charset is validated and a
    /// typo silently drops the issue off the board; from now on the value
    /// must name a workflow status unless `force_status` says otherwise.
    pub fn set_fields_opts(
        &mut self,
        id: &IssueId,
        patch: FieldPatch,
        force_status: bool,
    ) -> Result<(), DitError> {
        if let Some(s) = &patch.status {
            if !force_status && !self.dit.workflow.contains_status(s) {
                let legal: Vec<&str> = self
                    .dit
                    .workflow
                    .board_columns()
                    .map(|st| st.id.as_str())
                    .collect();
                return Err(DitError::Refuse(format!(
                    "`{s}` is not one of this workflow's statuses ({}) — pass --force to write \
                     it anyway",
                    legal.join(", ")
                )));
            }
        }
        Ok(self.store_tx.set_fields(id, patch)?)
    }

    /// Replace the markdown body; frontmatter is untouched down to the byte.
    pub fn set_body(&mut self, id: &IssueId, body: &str) -> Result<(), DitError> {
        Ok(self.store_tx.set_body(id, body)?)
    }

    /// Delete an issue: its body and its comments, in one commit. The index
    /// drops the row when the commit is absorbed; its `field_events` stay —
    /// history outlives its subject, and the deletion is itself the last
    /// event. Nothing here is undoable except through git, which is the
    /// point: the file is gone from HEAD, not from history.
    pub fn delete_issue(&mut self, id: &IssueId) -> Result<(), DitError> {
        match self.store_tx.remove_issue(id) {
            Ok(()) => Ok(()),
            Err(dit_store::StoreError::NotFound(name)) => Err(DitError::NotFound(name)),
            Err(e) => Err(e.into()),
        }
    }

    /// Stage a comment on an issue, written as `alias` and optionally in
    /// reply to another comment. Returns the new comment's id.
    pub fn comment(
        &mut self,
        id: &IssueId,
        alias: &str,
        reply_to: Option<&IssueId>,
        body: &str,
    ) -> Result<IssueId, DitError> {
        Ok(self.store_tx.add_comment(id, alias, reply_to, body)?)
    }
}
