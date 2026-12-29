//! Reading and writing the `ai_context` block of an issue (ADR 0041).
//!
//! The block is read with the parser every frontmatter goes through: its
//! lines, with their indentation removed, are a document of their own whose
//! keys hold text and lists. A block that breaks a rule is answered as its
//! problems and never fails the issue holding it.

use dit_model::{
    AiContext, AiContextDraft, AiContextProblem, AiContextRead, AiField, AiProblemKind,
    AI_CONTEXT_KEY,
};

use crate::frontmatter::{split_trailing_comment, unquote, Document, Value};

/// The keys of version 1, in the order they are written.
const KEYS: [AiField; 6] = [
    AiField::Version,
    AiField::Summary,
    AiField::Acceptance,
    AiField::OutOfScope,
    AiField::Docs,
    AiField::Code,
];
/// The most characters of a version nobody here can read.
const VERSION_CHARS: usize = 20;

/// The `ai_context` entry of an issue as its file holds it, lines joined with
/// `\n`, for [`read_ai_context_entry`]; `None` when it has none. A key written
/// twice is kept twice, so that reading it can say so.
pub fn ai_context_entry(doc: &Document) -> Option<String> {
    let lines: Vec<&str> = doc
        .entries_of(AI_CONTEXT_KEY)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The same as [`read_ai_context`], from the text [`ai_context_entry`] kept.
pub fn read_ai_context_entry(entry: Option<&str>) -> AiContextRead {
    let Some(entry) = entry else {
        return AiContextRead::Absent;
    };
    match Document::parse(&format!("---\n{entry}\n---\n")) {
        Ok(doc) => read_ai_context(&doc),
        Err(_) => invalid(AiField::Block, AiProblemKind::Unparseable),
    }
}

/// What an issue's document says under `ai_context`.
pub fn read_ai_context(doc: &Document) -> AiContextRead {
    if doc.entries_of(AI_CONTEXT_KEY).len() > 1 {
        return invalid(AiField::Block, AiProblemKind::Duplicate);
    }
    let lines = match doc.get(AI_CONTEXT_KEY) {
        None | Some(Value::Scalar(None)) => return AiContextRead::Absent,
        Some(Value::Scalar(Some(_)) | Value::Seq(_)) => {
            return invalid(AiField::Block, AiProblemKind::NotAMapping)
        }
        Some(Value::Map(lines)) => lines,
    };
    match Block::parse(&lines) {
        Some(block) => block.read(),
        None => invalid(AiField::Block, AiProblemKind::Unparseable),
    }
}

fn invalid(field: AiField, kind: AiProblemKind) -> AiContextRead {
    AiContextRead::Invalid {
        problems: vec![AiContextProblem::of(field, kind)],
    }
}

/// The block as a document of its own.
struct Block {
    inner: Document,
}

impl Block {
    /// `None` when the lines are not one list of `key: value` entries.
    fn parse(lines: &[String]) -> Option<Block> {
        let first = lines.iter().find(|l| !l.trim().is_empty())?;
        let indent = " ".repeat(first.len() - first.trim_start_matches(' ').len());
        let mut text = String::from("---\n");
        for line in lines {
            match line.strip_prefix(&indent) {
                Some(rest) => text.push_str(rest),
                None if line.trim().is_empty() => {}
                None => return None,
            }
            text.push('\n');
        }
        text.push_str("---\n");
        let inner = Document::parse(&text).ok()?;
        // A `---` line of its own would end the block early.
        inner.body().is_empty().then_some(Block { inner })
    }

    fn read(&self) -> AiContextRead {
        match self.inner.get(AiField::Version.as_str()) {
            None | Some(Value::Scalar(None)) => {
                return invalid(AiField::Version, AiProblemKind::Missing)
            }
            Some(Value::Scalar(Some(version))) if version == "1" => {}
            Some(Value::Scalar(Some(version))) => {
                return AiContextRead::Unsupported {
                    version: version.chars().take(VERSION_CHARS).collect(),
                }
            }
            Some(_) => return invalid(AiField::Version, AiProblemKind::NotSingleLine),
        }
        let (draft, mut problems) = draft_in(&self.inner);
        match AiContext::new(draft) {
            Ok(context) if problems.is_empty() => {
                return AiContextRead::Present {
                    context,
                    unknown_keys: unknown_keys(&self.inner),
                }
            }
            Ok(_) => {}
            Err(broken) => {
                // A field whose shape is wrong was read as empty, which is
                // not a second problem.
                let fresh: Vec<AiContextProblem> = broken
                    .into_iter()
                    .filter(|b| {
                        b.kind != AiProblemKind::Missing
                            || !problems.iter().any(|p| p.field == b.field)
                    })
                    .collect();
                problems.extend(fresh);
            }
        }
        problems.sort_by_key(|p| (p.field, p.item));
        AiContextRead::Invalid { problems }
    }
}

fn unknown_keys(inner: &Document) -> Vec<String> {
    inner
        .keys()
        .into_iter()
        .filter(|key| !KEYS.iter().any(|known| known.as_str() == *key))
        .map(str::to_owned)
        .collect()
}

/// The five authored fields as written, and what is wrong with their shape.
fn draft_in(inner: &Document) -> (AiContextDraft, Vec<AiContextProblem>) {
    let mut problems = Vec::new();
    for field in KEYS {
        if inner.entries_of(field.as_str()).len() > 1 {
            problems.push(AiContextProblem::of(field, AiProblemKind::Duplicate));
        }
    }
    let summary = match inner.get(AiField::Summary.as_str()) {
        None | Some(Value::Scalar(None)) => String::new(),
        Some(Value::Scalar(Some(text))) => text,
        Some(_) => {
            problems.push(AiContextProblem::of(
                AiField::Summary,
                AiProblemKind::NotSingleLine,
            ));
            String::new()
        }
    };
    let mut list = |field| {
        items(inner, field).unwrap_or_else(|problem| {
            problems.push(problem);
            Vec::new()
        })
    };
    let draft = AiContextDraft {
        summary,
        acceptance: list(AiField::Acceptance),
        out_of_scope: list(AiField::OutOfScope),
        docs: list(AiField::Docs),
        code: list(AiField::Code),
    };
    (draft, problems)
}

/// The items of one list. Stricter than [`Document::get`], which takes a
/// comment, or an item's second line, for an item of its own.
fn items(inner: &Document, field: AiField) -> Result<Vec<String>, AiContextProblem> {
    let not_a_list = || AiContextProblem::of(field, AiProblemKind::NotAList);
    let below = match inner.get(field.as_str()) {
        None | Some(Value::Scalar(None)) => return Ok(Vec::new()),
        Some(Value::Scalar(Some(_))) => return Err(not_a_list()),
        Some(Value::Seq(_) | Value::Map(_)) => inner.entry(field.as_str()).unwrap_or_default(),
    };
    let (key_line, below) = below.split_first().ok_or_else(not_a_list)?;
    if below.is_empty() {
        let written = split_trailing_comment(key_line).map_or(key_line.as_str(), |(v, _)| v);
        return match inner.get(field.as_str()) {
            Some(Value::Seq(items)) if written.trim_end().ends_with(']') => Ok(items),
            _ => Err(not_a_list()),
        };
    }
    let mut items: Vec<String> = Vec::new();
    let mut indent = None;
    for line in below {
        let text = line.trim_start();
        if text.trim().is_empty() || text.starts_with('#') {
            continue;
        }
        let depth = line.len() - text.len();
        let item = text
            .strip_prefix('-')
            .filter(|rest| rest.is_empty() || rest.starts_with(' '));
        match item {
            Some(rest) if *indent.get_or_insert(depth) == depth => {
                let rest = rest.trim_start();
                items.push(unquote(
                    split_trailing_comment(rest).map_or(rest, |(value, _)| value),
                ));
            }
            _ if items.is_empty() => return Err(not_a_list()),
            _ => {
                return Err(AiContextProblem {
                    field,
                    item: Some(items.len()),
                    kind: AiProblemKind::NotSingleLine,
                })
            }
        }
    }
    Ok(items)
}
