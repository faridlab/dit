//! Doc pages: listing and reading them from the tree (ADR 0010), the
//! writes that create, move and delete them, and the generated issue index
//! page (ADR 0008).

use dit_index::IndexedIssue;
use dit_model::{DocEntry, DocPath, WorkflowStatus, DOC_ROOTS, GENERATED_INDEX_MARKER};

use crate::{acquire_lock_or_busy, rel_to_root, Dit, DitError, Transaction};

/// This build's version, stamped into the generated index marker so a reader
/// can tell which dit wrote the file (ADR 0008).
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Relative link from the generated `issues/README.md` to an issue's folder:
/// strip the issues-root prefix and the body file name, keep the trailing
/// slash so a forge renders the folder's `README.md` body (ADR 0006/0008).
fn folder_link(repo_path: &str) -> String {
    let Some((_, rest)) = repo_path.split_once("issues/") else {
        return repo_path.to_owned();
    };
    let Some((dir, _)) = rest.rsplit_once('/') else {
        return rest.to_owned();
    };
    format!("{dir}/")
}

impl Dit {
    /// Every doc page (§13) under the four doc roots, path-sorted.
    ///
    /// The one read here that answers from the filesystem instead of the
    /// index — deliberately, per ADR 0010: pages have no index rows yet, so
    /// the file tree *is* the list. When the doc index lands (labels,
    /// wiki-links), this moves under I2 with it. Files whose names fall
    /// outside `DocPath` rules (hand-made uppercase, dotfiles) are skipped,
    /// not fatal: the listing must not die on one odd file.
    pub fn list_docs(&self) -> Vec<DocEntry> {
        let root = self.store.layout().root().to_owned();
        let mut out = Vec::new();
        for name in DOC_ROOTS {
            let dir = self.store.layout().content_dir(name);
            let mut stack = vec![dir];
            while let Some(dir) = stack.pop() {
                let entries = match std::fs::read_dir(&dir) {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                for entry in entries.flatten() {
                    let file_name = entry.file_name().to_string_lossy().into_owned();
                    if file_name.starts_with('.') {
                        continue;
                    }
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                        continue;
                    }
                    if !file_name.ends_with(".md") {
                        continue;
                    }
                    let Ok(rel) = path.strip_prefix(&root) else {
                        continue;
                    };
                    // Layout-safe on every platform git runs: forward slashes.
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    let Ok(doc_path) = DocPath::parse(&rel) else {
                        continue;
                    };
                    let (updated_ms, bytes) = match entry.metadata() {
                        Ok(meta) => (
                            meta.modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(0),
                            meta.len(),
                        ),
                        Err(_) => continue,
                    };
                    out.push(DocEntry {
                        path: doc_path,
                        updated_ms,
                        bytes,
                    });
                }
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// Read one doc page. File-backed like [`Dit::list_docs`] — the page on
    /// disk is the source of truth, and git holds its history.
    pub fn read_doc(&self, path: &str) -> Result<String, DitError> {
        let doc_path = DocPath::parse(path)?;
        let file = self.store.layout().doc_file(&doc_path);
        match std::fs::read_to_string(&file) {
            Ok(text) => Ok(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(DitError::Missing(format!("page `{}`", doc_path.as_str())))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Write the generated issues index (ADR 0008). `Ok(false)` means the
    /// file was already current — the caller's "nothing to do" is already
    /// true. CI/dit-bot is the intended writer; nothing else writes it as a
    /// side effect of issue writes.
    pub fn build_docs_index(&mut self) -> Result<bool, DitError> {
        let rendered = self.render_issue_index()?;
        let path = self.store.layout().content_dir("issues").join("README.md");
        let prior = std::fs::read_to_string(&path).ok();
        if prior.as_deref() == Some(rendered.as_str()) {
            return Ok(false);
        }
        let lock_path = self.store.layout().write_lock();
        let lock = acquire_lock_or_busy(&lock_path, "")?;
        let result = (|| {
            dit_store::atomic::write(&path, &rendered)?;
            let rel = rel_to_root(self.repo.root(), &path);
            if let Err(e) = self
                .repo
                .add(&rel)
                .and_then(|_| self.repo.commit("dit docs build --index").map(|_| ()))
            {
                // The tree goes back to exactly what it was — a failed
                // generation must not leave a stray file for the next writer
                // to commit by accident.
                match &prior {
                    Some(old) => dit_store::atomic::write(&path, old)?,
                    None => {
                        let _ = std::fs::remove_file(&path);
                    }
                }
                return Err(e.into());
            }
            Ok(true)
        })();
        drop(lock);
        result
    }

    /// The generated `issues/README.md` content (ADR 0008): every issue
    /// grouped by workflow column, ordered by number, linking into the
    /// folder that holds its `README.md` body. The offline-unique short ref
    /// stands in for issues with no number yet. A pure function of the index
    /// and this build's version — an unchanged repo renders byte-identically,
    /// so CI never commits churn.
    pub(crate) fn render_issue_index(&self) -> Result<String, DitError> {
        let mut issues = self.query("", None)?;
        // Numbers are identifiers, not sequence (ADR 0007) — but a listing
        // for humans reads best counted up, with unnumbered issues last in
        // stable id order.
        issues.sort_by(|a, b| {
            match (&a.issue.number, &b.issue.number) {
                (Some(x), Some(y)) => x.cmp(y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
            .then_with(|| a.issue.id.as_str().cmp(b.issue.id.as_str()))
        });

        let columns: Vec<&WorkflowStatus> = self.workflow.board_columns().collect();
        let mut groups: Vec<(&str, Vec<&IndexedIssue>)> = columns
            .iter()
            .map(|s| (s.label.as_str(), Vec::new()))
            .collect();
        let mut strays: Vec<&IndexedIssue> = Vec::new();
        for hit in &issues {
            match columns.iter().position(|s| s.id == hit.issue.status) {
                Some(i) => groups[i].1.push(hit),
                None => strays.push(hit),
            }
        }
        if !strays.is_empty() {
            groups.push(("not in workflow", strays));
        }

        let mut out = format!(
            "{GENERATED_INDEX_MARKER} {VERSION} — do not edit; run dit docs build --index -->\n\n\
             # Issues\n"
        );
        for (label, group) in groups {
            if group.is_empty() {
                continue;
            }
            out.push_str(&format!("\n## {label}\n\n"));
            for hit in group {
                // The hash belongs to numbers alone — prefixing it to a short
                // ref would read as a number handle (every pre-ADR-0007
                // workspace would render `#06M5683`).
                let handle = match hit.issue.number {
                    Some(n) => format!("#{n}"),
                    None => hit.issue.id.short_ref().as_str().to_owned(),
                };
                let link = folder_link(&hit.path);
                out.push_str(&format!("- **{handle}** [{}]({link})\n", hit.issue.title));
            }
        }
        Ok(out)
    }
}

impl<'a> Transaction<'a> {
    /// Write a doc page (§13), formatted by `dit fmt` like every other
    /// write. The §16 name; the path string is validated into a `DocPath`
    /// here so no caller below the facade ever re-derives the sandbox.
    pub fn write_doc(&mut self, path: &str, content: &str) -> Result<(), DitError> {
        let doc_path = DocPath::parse(path)?;
        Ok(self.store_tx.write_doc(&doc_path, content)?)
    }

    /// Delete a doc page. Mapping the store's "not there" onto the facade's
    /// `Missing` keeps delivery able to 404 uniformly.
    pub fn delete_doc(&mut self, path: &str) -> Result<(), DitError> {
        let doc_path = DocPath::parse(path)?;
        match self.store_tx.remove_doc(&doc_path) {
            Ok(()) => Ok(()),
            Err(dit_store::StoreError::NotFound(name)) => {
                Err(DitError::Missing(format!("page `{name}`")))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Move (rename) a doc page in one commit. Byte-identical content at the
    /// new path plus removal of the old one is what makes git record a
    /// rename, so the page's history follows it. An occupied target is a
    /// `Refuse`, not an error in the write path — nothing is ever partially
    /// moved.
    pub fn move_doc(&mut self, from: &str, to: &str) -> Result<(), DitError> {
        let from_path = DocPath::parse(from)?;
        let to_path = DocPath::parse(to)?;
        match self.store_tx.move_doc(&from_path, &to_path) {
            Ok(()) => Ok(()),
            Err(dit_store::StoreError::NotFound(name)) => {
                Err(DitError::Missing(format!("page `{name}`")))
            }
            Err(dit_store::StoreError::Conflict(name)) => Err(DitError::Refuse(format!(
                "a page already exists at `{name}` — nothing was moved"
            ))),
            Err(e) => Err(e.into()),
        }
    }
}
