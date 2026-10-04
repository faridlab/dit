//! Doc pages, templates and attachments on the wire.

use dit_core::DocEntry;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A page move: `from` and `to` are workspace-relative doc paths.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MoveDocDto {
    pub from: String,
    pub to: String,
}

/// One row of the Docs listing (ADR 0010). `updated_ms` is the file's
/// mtime, display metadata only — the page's real history is git.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DocEntryDto {
    pub path: String,
    pub updated_ms: i64,
    pub bytes: u64,
}

/// A kind of document a page can be made from (ADR 0031).
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DocTemplateDto {
    pub id: String,
    pub name: String,
    /// What the document answers, in a sentence.
    pub summary: String,
    /// Where a page of this kind is placed, e.g. `docs/business`.
    pub folder: String,
    pub built_in: bool,
    /// The workspace's own `docs/.templates/<id>.md` replaces the built-in.
    pub overridden: bool,
}

impl From<dit_core::DocTemplate> for DocTemplateDto {
    fn from(t: dit_core::DocTemplate) -> Self {
        DocTemplateDto {
            id: t.id,
            name: t.name,
            summary: t.summary,
            folder: t.folder,
            built_in: t.built_in,
            overridden: t.overridden,
        }
    }
}

/// Make a page from a document template.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewDocFromTemplateDto {
    pub kind: String,
    pub title: String,
}

/// Where an uploaded picture landed (ADR 0026), and the relative link to
/// write into the markdown that shows it.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AttachedDto {
    pub path: String,
    pub link: String,
}

/// A page's contents, addressed by its `docs/…` path. Saves return the
/// formatted body that landed, so the editor can show the canonical form.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DocBodyDto {
    pub path: String,
    pub body: String,
}

pub fn doc_entry_dto(entry: &DocEntry) -> DocEntryDto {
    DocEntryDto {
        path: entry.path.as_str().to_owned(),
        updated_ms: entry.updated_ms,
        bytes: entry.bytes,
    }
}
