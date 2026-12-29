//! Reading and writing the `ai_context` block of an issue (ADR 0041).
//!
//! The block is read with the parser every frontmatter goes through: its
//! lines, with their indentation removed, are a document of their own whose
//! keys hold text and lists. A block that breaks a rule is answered as its
//! problems and never fails the issue holding it.

use dit_model::{
    disturbs_a_line, parse_rfc3339, AiContext, AiContextDraft, AiContextProblem, AiContextRead,
    AiField, AiProblemKind, TimeError, AI_CONTEXT_KEY, AI_CONTEXT_VERSION,
};

use crate::frontmatter::{
    serialize_scalar, split_trailing_comment, unquote, Document, FrontmatterError, Value,
};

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
/// The most characters of an input a message repeats.
const SHOWN_CHARS: usize = 60;
/// The most text read as one AI context; its values are 4000 bytes at most.
const MAX_TEXT_BYTES: usize = 65_536;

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
        Ok(block) => block.read(),
        // A later version may be laid out in a way nobody here can read; what
        // it says is then not ours to overwrite or remove.
        Err(_) => match another_version(&lines) {
            Some(version) => AiContextRead::Unsupported { version },
            None => invalid(AiField::Block, AiProblemKind::Unparseable),
        },
    }
}

/// The version on the `version:` line of a block that does not parse, when it
/// is not the one read here. A line deeper than the block's keys is not it.
fn another_version(lines: &[String]) -> Option<String> {
    let depth = indentation(lines);
    let key = format!("{}:", AiField::Version.as_str());
    let line = lines
        .iter()
        .filter(|line| line.len() - line.trim_start().len() <= depth)
        .map(|line| line.trim_start())
        .find(|line| line.starts_with(&key))?;
    let line = Document::parse(&format!("---\n{line}\n---\n")).ok()?;
    let version = written_version(&line).ok()??;
    (version != AI_CONTEXT_VERSION.to_string()).then(|| plain(&version, VERSION_CHARS))
}

/// How deep the keys of a block stand: as deep as its first line, not counting
/// comments, which may stand at any depth.
fn indentation<L: AsRef<str>>(lines: &[L]) -> usize {
    lines
        .iter()
        .map(AsRef::as_ref)
        .find(|line| !is_loose(line))
        .map_or(2, |first| first.len() - first.trim_start_matches(' ').len())
}

fn invalid(field: AiField, kind: AiProblemKind) -> AiContextRead {
    AiContextRead::Invalid {
        problems: vec![AiContextProblem::of(field, kind)],
    }
}

/// A comment or a blank line: it says nothing about how a block is laid out.
fn is_loose(line: &str) -> bool {
    let text = line.trim_start();
    text.is_empty() || text.starts_with('#')
}

/// The block as a document of its own, and the indentation taken off it. A
/// comment keeps its whole line in there, so that it is written back as typed
/// and, starting with a space, does not end the list it stands in.
struct Block {
    indent: String,
    inner: Document,
}

impl Block {
    /// Refused when the lines are not one list of `key: value` entries,
    /// naming the line, counted from 1.
    fn parse<L: AsRef<str>>(lines: &[L]) -> Result<Block, FrontmatterError> {
        let bad = |line: usize| FrontmatterError::BadEntry {
            line: line + 1,
            text: lines[line].as_ref().to_owned(),
        };
        let indent = " ".repeat(indentation(lines));
        let mut text = String::from("---\n");
        for (i, line) in lines.iter().map(AsRef::as_ref).enumerate() {
            if is_loose(line) {
                if !line.starts_with(' ') {
                    text.push(' ');
                }
                text.push_str(line);
            } else {
                match line.strip_prefix(&indent) {
                    // Would end the block here, and what follows be lost.
                    Some(rest) if matches!(rest.trim_end(), "---" | "...") => return Err(bad(i)),
                    Some(rest) => text.push_str(rest),
                    None => return Err(bad(i)),
                }
            }
            text.push('\n');
        }
        text.push_str("---\n");
        let inner = Document::parse(&text)?;
        Ok(Block { indent, inner })
    }

    /// Write the known keys whose value differs, in the order of the schema.
    fn set(&mut self, context: &AiContext) -> Result<(), FrontmatterError> {
        for field in KEYS {
            self.inner.remove_but_comments(field.as_str(), 1);
        }
        let draft = context.to_draft();
        // Written bare: `serialize_scalar` would quote the number.
        let version = AI_CONTEXT_VERSION.to_string();
        let summary = serialize_scalar(&draft.summary);
        for (field, value, written) in [
            (AiField::Version, &version, &version),
            (AiField::Summary, &draft.summary, &summary),
        ] {
            let key = field.as_str();
            if self.inner.get_str(key).flatten().as_ref() != Some(value) {
                if self.inner.entry(key).is_some_and(|raw| raw.len() > 1) {
                    self.inner.remove_but_comments(key, 0);
                }
                self.inner.set_raw(key, written);
            }
        }
        for (field, list) in lists(&draft) {
            let key = field.as_str();
            if items(&self.inner, field).as_ref() == Ok(list) {
                continue;
            }
            if list.is_empty() {
                self.inner.remove_but_comments(key, 0);
                continue;
            }
            let old = self.inner.entry(key).and_then(|raw| raw.get(1..));
            let lines = relisted(old.unwrap_or_default(), list);
            self.inner.set_block(key, &lines)?;
        }
        Ok(())
    }

    /// The lines below the `ai_context:` key.
    fn lines(&self) -> Vec<String> {
        self.text()
            .lines()
            .map(|line| {
                if is_loose(line) && line.starts_with(' ') {
                    line.to_owned()
                } else {
                    format!("{}{line}", self.indent)
                }
            })
            .collect()
    }

    /// Every comment in the block, in order, without the text before it.
    fn comments(&self) -> Vec<String> {
        self.text()
            .lines()
            .filter_map(|line| {
                let text = line.trim();
                if text.starts_with('#') {
                    return Some(text.to_owned());
                }
                let text = item_text(line).map_or(text, |(_, text)| text);
                split_trailing_comment(text).map(|(_, comment)| comment.trim().to_owned())
            })
            .collect()
    }

    /// The keys at column 0, without the delimiters of a document.
    fn text(&self) -> String {
        let text = self.inner.serialize();
        let text = text.strip_prefix("---\n").unwrap_or(&text);
        text.strip_suffix("---\n").unwrap_or(text).to_owned()
    }

    fn read(&self) -> AiContextRead {
        match written_version(&self.inner) {
            Ok(Some(version)) if version == AI_CONTEXT_VERSION.to_string() => {}
            Ok(Some(version)) => {
                return AiContextRead::Unsupported {
                    version: plain(&version, VERSION_CHARS),
                }
            }
            Ok(None) => return invalid(AiField::Version, AiProblemKind::Missing),
            Err(kind) => return invalid(AiField::Version, kind),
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

/// The version a block names; `None` when it names none.
fn written_version(inner: &Document) -> Result<Option<String>, AiProblemKind> {
    Ok(scalar(inner, AiField::Version)?.filter(|v| !v.is_empty()))
}

/// The one line of text under a key; `None` when there is none, also when
/// only comments stand below it.
fn scalar(inner: &Document, field: AiField) -> Result<Option<String>, AiProblemKind> {
    let below = inner.entry(field.as_str()).and_then(|raw| raw.get(1..));
    match inner.get(field.as_str()) {
        None => Ok(None),
        Some(Value::Scalar(text)) => Ok(text),
        Some(_) if below.is_some_and(|b| !b.is_empty() && b.iter().all(|l| is_loose(l))) => {
            Ok(None)
        }
        Some(_) => Err(AiProblemKind::NotSingleLine),
    }
}

/// The lists of a brief, in the order they are written.
fn lists(draft: &AiContextDraft) -> [(AiField, &Vec<String>); 4] {
    [
        (AiField::Acceptance, &draft.acceptance),
        (AiField::OutOfScope, &draft.out_of_scope),
        (AiField::Docs, &draft.docs),
        (AiField::Code, &draft.code),
    ]
}

/// The lines below the key of a list.
fn item_lines(items: &[String]) -> Vec<String> {
    let line = |item: &String| format!("  - {}", serialize_scalar(item));
    items.iter().map(line).collect()
}

/// The lines below the key of a list that holds `items` from now on. An item
/// that was there keeps its line. A comment line moves with the item below it;
/// when that item is gone, it stays below the one that stood above it, and a
/// comment below the last item stays last.
fn relisted(old: &[String], items: &[String]) -> Vec<String> {
    struct Old<'a> {
        line: &'a String,
        value: String,
        above: Vec<&'a String>,
        below: Vec<&'a String>,
        stays: bool,
    }
    let mut depth = None;
    let mut olds: Vec<Old<'_>> = Vec::new();
    let mut loose = Vec::new();
    for line in old {
        if is_loose(line) {
            loose.push(line);
            continue;
        }
        match item_text(line) {
            Some((at, text)) if *depth.get_or_insert(at) == at => olds.push(Old {
                line,
                value: item_value(text),
                above: std::mem::take(&mut loose),
                below: Vec::new(),
                stays: false,
            }),
            // No item: what a broken list holds is replaced.
            _ => {}
        }
    }
    let taken: Vec<Option<usize>> = items
        .iter()
        .map(|item| {
            let at = olds.iter().position(|o| !o.stays && o.value == *item)?;
            olds[at].stays = true;
            Some(at)
        })
        .collect();

    let mut lines = Vec::new();
    let mut last = None;
    for at in 0..olds.len() {
        if olds[at].stays {
            last = Some(at);
            continue;
        }
        let orphans = std::mem::take(&mut olds[at].above);
        match last {
            Some(kept) => olds[kept].below.extend(orphans),
            None => lines.extend(orphans.into_iter().cloned()),
        }
    }
    let indent = " ".repeat(depth.unwrap_or(2));
    for (item, at) in items.iter().zip(taken) {
        match at {
            Some(at) => {
                let old = &olds[at];
                let all = old.above.iter().copied().chain([old.line]);
                lines.extend(all.chain(old.below.iter().copied()).cloned());
            }
            None => lines.push(format!("{indent}- {}", serialize_scalar(item))),
        }
    }
    lines.extend(loose.into_iter().cloned());
    lines
}

/// How deep a list item stands and what follows its dash, a comment included;
/// `None` for any other line.
fn item_text(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start();
    let rest = text
        .strip_prefix('-')
        .filter(|rest| rest.is_empty() || rest.starts_with(' '))?;
    Some((line.len() - text.len(), rest.trim_start()))
}

/// The value of an item, from what follows its dash.
fn item_value(text: &str) -> String {
    unquote(split_trailing_comment(text).map_or(text, |(value, _)| value))
}

/// The comments of `before` that `after` holds no more, in order.
fn dropped(before: Vec<String>, mut after: Vec<String>) -> Vec<String> {
    before
        .into_iter()
        .filter(|comment| match after.iter().position(|c| c == comment) {
            Some(at) => {
                after.swap_remove(at);
                false
            }
            None => true,
        })
        .collect()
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
    let summary = scalar(inner, AiField::Summary).unwrap_or_else(|kind| {
        problems.push(AiContextProblem::of(AiField::Summary, kind));
        None
    });
    let mut list = |field| {
        items(inner, field).unwrap_or_else(|problem| {
            problems.push(problem);
            Vec::new()
        })
    };
    let draft = AiContextDraft {
        summary: summary.unwrap_or_default(),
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
    let mut depth = None;
    for line in below {
        if is_loose(line) {
            continue;
        }
        match item_text(line) {
            Some((at, text)) if *depth.get_or_insert(at) == at => items.push(item_value(text)),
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

/// Why an AI context was not written; nothing changed.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum AiContextWriteError {
    #[error("this AI context was written for version {0} — upgrade DIT to change it")]
    Unsupported(String),
    #[error(
        "the stored AI context cannot be read — remove it first (`dit issue context clear`), \
         or fix the file"
    )]
    Unreadable,
    #[error(
        "the AI context would not read back as given beside what the stored one holds — remove \
         the stored one first (`dit issue context clear`), or fix the file"
    )]
    NotReadBack,
    #[error(transparent)]
    Frontmatter(#[from] FrontmatterError),
    #[error(transparent)]
    Time(#[from] TimeError),
}

/// What [`set_ai_context`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiContextChange {
    /// `false` when the file already said exactly this.
    pub changed: bool,
    /// The comments that are in the block no more: those on the line of a
    /// value that was removed or reworded.
    pub dropped_comments: Vec<String>,
}

/// Write the block: the six keys DIT knows, each only when its value differs,
/// so everything else in the block stays as typed. In a list that changes, the
/// lines of the items that stay do too, and so does every comment line. What is written is read back first: a result that
/// does not say `context` is refused.
pub fn set_ai_context(
    doc: &mut Document,
    context: &AiContext,
    updated_rfc3339: &str,
) -> Result<AiContextChange, AiContextWriteError> {
    parse_rfc3339(updated_rfc3339)?;
    let mut block = match (read_ai_context(doc), doc.get(AI_CONTEXT_KEY)) {
        (AiContextRead::Absent, _) => Block::parse(&["  version: 1"])?,
        (AiContextRead::Unsupported { version }, _) => {
            return Err(AiContextWriteError::Unsupported(version))
        }
        // Written twice, or not a mapping: what to keep is not ours to say.
        (_, Some(Value::Map(lines))) if doc.entries_of(AI_CONTEXT_KEY).len() == 1 => {
            Block::parse(&lines).map_err(|_| AiContextWriteError::Unreadable)?
        }
        _ => return Err(AiContextWriteError::Unreadable),
    };
    let (before, comments) = (block.text(), block.comments());
    block.set(context)?;
    if block.text() == before {
        return Ok(AiContextChange::default());
    }
    let mut written = doc.clone();
    written.set_block(AI_CONTEXT_KEY, &block.lines())?;
    written.set_raw("updated", &serialize_scalar(updated_rfc3339));
    match read_ai_context(&Document::parse(&written.to_string())?) {
        AiContextRead::Present { context: kept, .. } if kept == *context => {}
        _ => return Err(AiContextWriteError::NotReadBack),
    }
    *doc = written;
    Ok(AiContextChange {
        changed: true,
        dropped_comments: dropped(comments, block.comments()),
    })
}

/// Remove the block. `Ok(false)` when there is none.
pub fn clear_ai_context(
    doc: &mut Document,
    updated_rfc3339: &str,
) -> Result<bool, AiContextWriteError> {
    parse_rfc3339(updated_rfc3339)?;
    match read_ai_context(doc) {
        // An empty key reads as none; it is left as typed.
        AiContextRead::Absent => return Ok(false),
        AiContextRead::Unsupported { version } => {
            return Err(AiContextWriteError::Unsupported(version))
        }
        AiContextRead::Present { .. } | AiContextRead::Invalid { .. } => {}
    }
    doc.remove(AI_CONTEXT_KEY);
    doc.set_raw("updated", &serialize_scalar(updated_rfc3339));
    Ok(true)
}

/// Why a text is not an AI context.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum AiContextTextError {
    #[error("the text is too large for an AI context")]
    TooLarge,
    #[error("{0}")]
    Syntax(String),
    #[error("unknown key `{0}` — the keys are summary, acceptance, out_of_scope, docs, code")]
    UnknownKey(String),
    #[error("version `{0}` is not one this DIT writes — leave the line out, or write 1")]
    Version(String),
    #[error("{}", joined(.0))]
    Problems(Vec<AiContextProblem>),
}

fn joined(problems: &[AiContextProblem]) -> String {
    let all: Vec<String> = problems.iter().map(ToString::to_string).collect();
    all.join("; ")
}

/// The six keys as text, in the form DIT writes them: what
/// [`parse_ai_context_text`] reads.
pub fn ai_context_text(context: &AiContext) -> String {
    let draft = context.to_draft();
    let mut text = format!(
        "{}: {AI_CONTEXT_VERSION}\n{}: {}\n",
        AiField::Version.as_str(),
        AiField::Summary.as_str(),
        serialize_scalar(&draft.summary)
    );
    for (field, list) in lists(&draft) {
        if !list.is_empty() {
            text.push_str(&format!("{}:\n", field.as_str()));
        }
        for line in item_lines(list) {
            text.push_str(&line);
            text.push('\n');
        }
    }
    text
}

/// Read what a person or a program wrote as an AI context: the keys, or the
/// block as it stands in a file, under `ai_context:`. Blank lines are fine and
/// `version` may be left out. A key nobody knows is a typo here, not data to
/// keep. [`AiContext::new`] then checks the values.
pub fn parse_ai_context_text(text: &str) -> Result<AiContextDraft, AiContextTextError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(AiContextTextError::TooLarge);
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Lines keep their number, for naming the one that is wrong.
    let (numbers, lines): (Vec<usize>, Vec<&str>) = text
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line))
        .filter(|(_, line)| !line.trim().is_empty())
        .unzip();
    let parse = |from: usize| {
        Block::parse(&lines[from..]).map_err(|e| {
            AiContextTextError::Syntax(match e {
                FrontmatterError::BadEntry { line, text } => {
                    let line = numbers.get(from + line - 1).copied().unwrap_or(line);
                    let text = plain(&text, SHOWN_CHARS);
                    format!("line {line}: `{text}` is not a `key: value` entry or a list item under one")
                }
                other => plain(&other.to_string(), 2 * SHOWN_CHARS),
            })
        })
    };
    let mut inner = parse(0)?.inner;
    if inner.keys() == [AI_CONTEXT_KEY] {
        if let Some(Value::Map(_)) = inner.get(AI_CONTEXT_KEY) {
            let key_line = lines
                .iter()
                .position(|l| l.trim_start().starts_with(AI_CONTEXT_KEY));
            inner = parse(key_line.map_or(0, |i| i + 1))?.inner;
        }
    }
    if let Some(key) = unknown_keys(&inner).first() {
        return Err(AiContextTextError::UnknownKey(plain(key, SHOWN_CHARS)));
    }
    let (draft, problems) = draft_in(&inner);
    if !problems.is_empty() {
        return Err(AiContextTextError::Problems(problems));
    }
    match written_version(&inner) {
        Ok(Some(version)) if version != AI_CONTEXT_VERSION.to_string() => {
            Err(AiContextTextError::Version(plain(&version, VERSION_CHARS)))
        }
        Ok(_) => Ok(draft),
        Err(kind) => Err(AiContextTextError::Problems(vec![AiContextProblem::of(
            AiField::Version,
            kind,
        )])),
    }
}

/// Text from an input, short and harmless enough to repeat in a message.
fn plain(text: &str, max: usize) -> String {
    text.chars()
        .take(max)
        .map(|c| if disturbs_a_line(c) { ' ' } else { c })
        .collect()
}
