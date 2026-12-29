//! Document templates (ADR 0031): the kinds of document a project may need,
//! built in and overridable per workspace, and a page made from one.
//!
//! A template is a Markdown file whose frontmatter describes the template —
//! `name`, `summary`, `folder` — and whose body is the page to write, with
//! `{{title}}`, `{{date}}` and `{{author}}` filled in. The page gets its own
//! frontmatter: `kind` and `title`, both authored facts (I5).

use std::path::PathBuf;

use dit_model::DocPath;
use dit_parse::{serialize_scalar, Document};
use time::OffsetDateTime;

use crate::{Dit, DitError, Transaction};

/// Where a workspace keeps its own templates, inside its docs root.
pub const DOC_TEMPLATE_DIR: &str = ".templates";

/// The built-in kinds, in the order a project usually writes them.
const BUILT_IN: [(&str, &str); 11] = [
    ("brd", include_str!("../templates/docs/brd.md")),
    ("prd", include_str!("../templates/docs/prd.md")),
    ("srs", include_str!("../templates/docs/srs.md")),
    ("fsd", include_str!("../templates/docs/fsd.md")),
    (
        "business-flow",
        include_str!("../templates/docs/business-flow.md"),
    ),
    ("tsd", include_str!("../templates/docs/tsd.md")),
    (
        "data-model",
        include_str!("../templates/docs/data-model.md"),
    ),
    (
        "api-contract",
        include_str!("../templates/docs/api-contract.md"),
    ),
    ("adr", include_str!("../templates/docs/adr.md")),
    ("test-plan", include_str!("../templates/docs/test-plan.md")),
    (
        "release-notes",
        include_str!("../templates/docs/release-notes.md"),
    ),
];

/// One kind of document a page can be made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocTemplate {
    pub id: String,
    pub name: String,
    /// What the document answers, in a sentence.
    pub summary: String,
    /// Where a page of this kind is placed, e.g. `docs/business`.
    pub folder: String,
    /// DIT ships this kind.
    pub built_in: bool,
    /// The workspace's own file replaces the built-in.
    pub overridden: bool,
}

/// A template with the page body it writes.
struct Loaded {
    meta: DocTemplate,
    body: String,
}

fn load(id: &str, text: &str, built_in: bool, overridden: bool) -> Result<Loaded, DitError> {
    let bad = |why: String| {
        DitError::Refuse(format!(
            "the `{id}` document template cannot be used: {why}"
        ))
    };
    let doc = Document::parse(text).map_err(|e| bad(e.to_string()))?;
    let field = |key: &str| doc.get_str(key).flatten().filter(|v| !v.trim().is_empty());
    let folder = field("folder").unwrap_or_else(|| "docs".to_owned());
    let folder = folder.trim_end_matches('/').to_owned();
    // The folder must be a place a page may live — checked once, here.
    DocPath::parse(&format!("{folder}/page.md"))
        .map_err(|e| bad(format!("folder `{folder}`: {e}")))?;
    Ok(Loaded {
        meta: DocTemplate {
            id: id.to_owned(),
            name: field("name").unwrap_or_else(|| id.to_owned()),
            summary: field("summary").unwrap_or_default(),
            folder,
            built_in,
            overridden,
        },
        body: doc.body().to_owned(),
    })
}

/// A template id is a file name a person can type: lowercase words.
fn is_template_id(id: &str) -> bool {
    !id.is_empty()
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A page's file name from its title: `Checkout: the shopper's way` →
/// `checkout-the-shopper-s-way`.
fn slug(title: &str) -> String {
    dit_model::slugify(title, 80)
}

impl Dit {
    fn doc_template_dir(&self) -> PathBuf {
        self.store.layout().docs_dir().join(DOC_TEMPLATE_DIR)
    }

    /// The workspace's own template files, by id.
    fn own_templates(&self) -> Result<Vec<(String, String)>, DitError> {
        let dir = self.doc_template_dir();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut own = Vec::new();
        for entry in entries {
            let path = entry?.path();
            let Some(id) = path
                .extension()
                .filter(|e| *e == "md")
                .and_then(|_| path.file_stem())
                .and_then(|s| s.to_str())
            else {
                continue;
            };
            if is_template_id(id) {
                own.push((id.to_owned(), std::fs::read_to_string(&path)?));
            }
        }
        own.sort();
        Ok(own)
    }

    fn loaded_templates(&self) -> Result<Vec<Loaded>, DitError> {
        let own = self.own_templates()?;
        let mut all = Vec::new();
        for (id, text) in BUILT_IN {
            match own.iter().find(|(o, _)| o == id) {
                Some((_, mine)) => all.push(load(id, mine, true, true)?),
                None => all.push(load(id, text, true, false)?),
            }
        }
        for (id, text) in &own {
            if !BUILT_IN.iter().any(|(b, _)| b == id) {
                all.push(load(id, text, false, false)?);
            }
        }
        Ok(all)
    }

    /// Every kind of document a page can be made from: the built-ins in the
    /// order a project writes them (each replaced by the workspace's own
    /// `docs/.templates/<id>.md` when there is one), then the workspace's
    /// own kinds.
    pub fn doc_templates(&self) -> Result<Vec<DocTemplate>, DitError> {
        Ok(self
            .loaded_templates()?
            .into_iter()
            .map(|l| l.meta)
            .collect())
    }
}

impl Transaction<'_> {
    /// Write a new page of kind `kind` titled `title`, at
    /// `<folder>/<slug of title>.md`, and answer its path. A page already
    /// there is never overwritten.
    pub fn write_doc_from_template(&mut self, kind: &str, title: &str) -> Result<String, DitError> {
        let title = title.trim();
        let template = self
            .dit
            .loaded_templates()?
            .into_iter()
            .find(|t| t.meta.id == kind)
            .ok_or_else(|| {
                DitError::Missing(format!(
                    "document template `{kind}` — `dit docs templates` lists them"
                ))
            })?;
        let name = slug(title);
        if name.is_empty() {
            return Err(DitError::Refuse(
                "a document title needs letters or digits".into(),
            ));
        }
        let path = format!("{}/{name}.md", template.meta.folder);
        DocPath::parse(&path)?;
        match self.dit.read_doc(&path) {
            Ok(_) => {
                return Err(DitError::Refuse(format!(
                    "a page already exists at `{path}` — open it, or choose another title"
                )))
            }
            Err(DitError::Missing(_)) => {}
            Err(e) => return Err(e),
        }
        let today = OffsetDateTime::now_utc().date().to_string();
        let body = template
            .body
            .replace("{{title}}", title)
            .replace("{{date}}", &today)
            .replace("{{author}}", self.store_tx.author());
        let mut page = Document::parse("").map_err(|e| DitError::Refuse(e.to_string()))?;
        page.set_raw("kind", &serialize_scalar(kind));
        page.set_raw("title", &serialize_scalar(title));
        page.set_body(body);
        self.write_doc(&path, &page.serialize())?;
        Ok(path)
    }

    /// A digest page (proposal Part 2, N4.2): what one agent read out of a
    /// big source, with the source recorded in a `dit-digest` fence — its
    /// content hash, so `dit doctor` can say when the source moved. A local
    /// file is hashed through git, the content hash this system already
    /// speaks; a URL is recorded verbatim and never fetched, carrying no
    /// hash, because whether it moved is only the agent that read it can
    /// judge. `body` is the digest itself; without one the page is seeded
    /// with the sections a digest wants.
    pub fn write_digest(
        &mut self,
        source: &str,
        name: &str,
        body: Option<String>,
    ) -> Result<String, DitError> {
        let name = slug(name);
        if name.is_empty() {
            return Err(DitError::Refuse(
                "a digest name needs letters or digits".into(),
            ));
        }
        let url = source.starts_with("http://") || source.starts_with("https://");
        let (recorded, hash) = if url {
            (source.to_owned(), None)
        } else {
            let given = std::path::Path::new(source);
            let abs = if given.is_absolute() {
                given.to_path_buf()
            } else {
                std::env::current_dir()
                    .map_err(|e| DitError::Refuse(format!("cannot read `{source}`: {e}")))?
                    .join(given)
            };
            let bytes = std::fs::read(&abs)
                .map_err(|e| DitError::Refuse(format!("cannot read `{source}`: {e}")))?;
            let abs = abs.canonicalize().unwrap_or(abs);
            // A source inside the workspace is recorded relative, so the
            // page travels with it; one outside stays absolute.
            // Both canonical: on Windows that form differs from the one git
            // gives the root in.
            let root = self.dit.root();
            let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
            let recorded = match abs.starts_with(&root) {
                true => crate::rel_to_root(&root, &abs),
                false => abs.to_string_lossy().into_owned(),
            };
            let repo = self.dit.repo_for(None).map_err(DitError::Refuse)?;
            (recorded, Some(repo.get().hash_bytes(&bytes)?))
        };
        let path = format!("docs/digests/{name}.md");
        DocPath::parse(&path)?;
        match self.dit.read_doc(&path) {
            Ok(_) => {
                return Err(DitError::Refuse(format!(
                    "a page already exists at `{path}` — open it, or choose another name"
                )))
            }
            Err(DitError::Missing(_)) => {}
            Err(e) => return Err(e),
        }
        let today = OffsetDateTime::now_utc().date().to_string();
        let digest = dit_parse::digest::Digest {
            source: recorded,
            hash,
            digested: today.clone(),
        };
        let body = body
            .unwrap_or_else(|| "## What it says\n\n## Rules to keep\n\n## Open questions".into());
        let mut page = Document::parse("").map_err(|e| DitError::Refuse(e.to_string()))?;
        page.set_raw("kind", &serialize_scalar("digest"));
        page.set_raw("title", &serialize_scalar(&name));
        page.set_body(format!(
            "A digest of `{}`, read {}.\n\n{}\n\n{body}",
            digest.source,
            today,
            dit_parse::digest::fence(&digest),
        ));
        self.write_doc(&path, &page.serialize())?;
        Ok(path)
    }

    /// A note page (proposal Part 2, N4.5): a fact with its why, pinned to
    /// what it describes — a code symbol, a range of lines, or a branch — so
    /// `dit doctor` can say when the pin moved. A whole file is deliberately
    /// not a pin: it would flag the note stale on every unrelated edit, and
    /// stale warnings nobody believes are worse than none. The pin is
    /// validated here — a note pinned to something that does not exist is
    /// refused at birth — and the `lines` hash, which only this side can
    /// compute, is filled in from HEAD.
    pub fn write_note(
        &mut self,
        title: &str,
        pin: &str,
        body: Option<String>,
    ) -> Result<String, DitError> {
        use dit_parse::note::{note_fence, NotePin};
        let name = slug(title);
        if name.is_empty() {
            return Err(DitError::Refuse(
                "a note title needs letters or digits".into(),
            ));
        }
        let mut pin = NotePin::parse_pin(pin).ok_or_else(|| {
            DitError::Refuse(format!(
                "cannot read the pin `{pin}` — it is written as one of                  `symbol <root>:<path> <name>`, `lines <path> <a>-<b>`, `branch <name>`"
            ))
        })?;
        match &mut pin {
            NotePin::Symbol { root, path, name } => {
                if !self.dit.config.code.iter().any(|r| &r.id == root) {
                    return Err(DitError::Refuse(format!(
                        "`{root}` is not a registered code root — `dit code` maps the roots in                          .dit/config.yaml"
                    )));
                }
                let defined = self
                    .dit
                    .index
                    .code_symbols_of(root, path)
                    .map(|symbols| symbols.iter().any(|s| &s.name == name))
                    .unwrap_or(false);
                if !defined {
                    return Err(DitError::Refuse(format!(
                        "`{path}` in root `{root}` defines no `{name}` — run `dit code refresh`                          if the map is behind"
                    )));
                }
            }
            NotePin::Lines {
                path,
                start,
                end,
                hash,
            } => {
                let text = self
                    .dit
                    .repo
                    .show_text(&format!("HEAD:{path}"))
                    .ok_or_else(|| DitError::Refuse(format!("`{path}` is not in HEAD")))?;
                let lines: Vec<&str> = text.lines().collect();
                if *end as usize > lines.len() {
                    return Err(DitError::Refuse(format!(
                        "`{path}` has {} lines — the pin names {start} to {end}",
                        lines.len()
                    )));
                }
                let slice = lines[*start as usize - 1..*end as usize].join("\n");
                *hash = self.dit.repo.hash_bytes(slice.as_bytes())?;
            }
            NotePin::Branch { name } => {
                if !self.dit.repo.has_branch(name) {
                    return Err(DitError::Refuse(format!(
                        "no branch `{name}` — a note pinned to what does not exist is born stale"
                    )));
                }
            }
        }
        let path = format!("docs/notes/{name}.md");
        DocPath::parse(&path)?;
        match self.dit.read_doc(&path) {
            Ok(_) => {
                return Err(DitError::Refuse(format!(
                    "a page already exists at `{path}` — open it, or choose another title"
                )))
            }
            Err(DitError::Missing(_)) => {}
            Err(e) => return Err(e),
        }
        let body = body.unwrap_or_else(|| "## Fact\n\n## Why".into());
        let mut page = Document::parse("").map_err(|e| DitError::Refuse(e.to_string()))?;
        page.set_raw("kind", &serialize_scalar("note"));
        page.set_raw("title", &serialize_scalar(&name));
        page.set_body(format!(
            "Pinned to `{}`.\n\n{}\n\n{body}",
            pin.written(),
            note_fence(&pin),
        ));
        self.write_doc(&path, &page.serialize())?;
        Ok(path)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_file_name() {
        assert_eq!(
            slug("Checkout: the shopper's way"),
            "checkout-the-shopper-s-way"
        );
        assert_eq!(slug("  Q3 — Plan  "), "q3-plan");
        assert_eq!(slug("!!!"), "");
    }

    #[test]
    fn every_built_in_template_loads() {
        for (id, text) in BUILT_IN {
            let loaded = load(id, text, true, false).unwrap();
            assert!(loaded.body.contains("{{title}}"), "{id}");
        }
    }
}
