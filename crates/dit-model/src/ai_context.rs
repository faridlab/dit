//! The AI context of an issue (ADR 0041): one optional statement its authors
//! write for AI sessions — the outcome, how it is checked, what is out of
//! scope, and which pages and code to read first. Authored, never derived;
//! nothing here says whether an issue is ready.

use std::fmt;

use crate::code::MapPath;
use crate::doc::DocPath;

/// The frontmatter key the block lives under.
pub const AI_CONTEXT_KEY: &str = "ai_context";
/// The one shape of the block this version reads and writes.
pub const AI_CONTEXT_VERSION: u32 = 1;
/// The most characters in the summary, and in every item of text.
pub const AI_TEXT_CHARS: usize = 280;
/// The most items in `acceptance`, and in `out_of_scope`.
pub const AI_MAX_ITEMS: usize = 10;
/// The most pointers in `docs`, and in `code`.
pub const AI_MAX_POINTERS: usize = 8;
/// The most bytes in one pointer.
pub const AI_POINTER_BYTES: usize = 200;
/// The most bytes in all values together, so the block fits the default
/// budget of the context page.
pub const AI_MAX_BYTES: usize = 4000;
const ROOT_CHARS: usize = 80;

/// What an author sends: text as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiContextDraft {
    pub summary: String,
    pub acceptance: Vec<String>,
    pub out_of_scope: Vec<String>,
    /// Page paths, with or without `.md`.
    pub docs: Vec<String>,
    /// `<root>:<glob>`, as in a code map (ADR 0025).
    pub code: Vec<String>,
}

/// An AI context that keeps every rule of version 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiContext {
    summary: String,
    acceptance: Vec<String>,
    out_of_scope: Vec<String>,
    docs: Vec<DocPath>,
    code: Vec<MapPath>,
}

/// The part of the block a problem is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AiField {
    /// The block as a whole.
    Block,
    Version,
    Summary,
    Acceptance,
    OutOfScope,
    Docs,
    Code,
}

impl AiField {
    /// The key as it is written in the file.
    pub fn as_str(self) -> &'static str {
        match self {
            AiField::Block => AI_CONTEXT_KEY,
            AiField::Version => "version",
            AiField::Summary => "summary",
            AiField::Acceptance => "acceptance",
            AiField::OutOfScope => "out_of_scope",
            AiField::Docs => "docs",
            AiField::Code => "code",
        }
    }
}

/// Which rule a value breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiProblemKind {
    NotAMapping,
    Unparseable,
    Missing,
    Empty,
    NotSingleLine,
    ControlCharacter,
    TooLong,
    TooMany,
    NotAList,
    BadPath,
    Duplicate,
    TooLarge,
}

impl AiProblemKind {
    /// The word programs match on.
    pub fn as_str(self) -> &'static str {
        match self {
            AiProblemKind::NotAMapping => "not_a_mapping",
            AiProblemKind::Unparseable => "unparseable",
            AiProblemKind::Missing => "missing",
            AiProblemKind::Empty => "empty",
            AiProblemKind::NotSingleLine => "not_single_line",
            AiProblemKind::ControlCharacter => "control_character",
            AiProblemKind::TooLong => "too_long",
            AiProblemKind::TooMany => "too_many",
            AiProblemKind::NotAList => "not_a_list",
            AiProblemKind::BadPath => "bad_path",
            AiProblemKind::Duplicate => "duplicate",
            AiProblemKind::TooLarge => "too_large",
        }
    }
}

/// One broken rule, and where. Its text names the field and what the rule
/// asks for, and never repeats the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiContextProblem {
    pub field: AiField,
    /// The 1-based position in a list; `None` for the field as a whole.
    pub item: Option<usize>,
    pub kind: AiProblemKind,
}

impl AiContextProblem {
    /// A problem with a field as a whole.
    pub fn of(field: AiField, kind: AiProblemKind) -> AiContextProblem {
        AiContextProblem {
            field,
            item: None,
            kind,
        }
    }
}

impl fmt::Display for AiContextProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.field.as_str())?;
        if let Some(item) = self.item {
            write!(f, " item {item}")?;
        }
        let pointer = matches!(self.field, AiField::Docs | AiField::Code);
        match self.kind {
            AiProblemKind::NotAMapping => f.write_str(": must be a block of indented keys"),
            AiProblemKind::Unparseable => f.write_str(": its lines do not parse"),
            AiProblemKind::Missing => f.write_str(": missing"),
            AiProblemKind::Empty => f.write_str(": empty"),
            AiProblemKind::NotSingleLine => f.write_str(": must be one line of text"),
            AiProblemKind::ControlCharacter => f.write_str(": holds a control character"),
            AiProblemKind::TooLong if pointer => {
                write!(f, ": longer than {AI_POINTER_BYTES} bytes")
            }
            AiProblemKind::TooLong => write!(f, ": longer than {AI_TEXT_CHARS} characters"),
            AiProblemKind::TooMany if pointer => write!(f, ": more than {AI_MAX_POINTERS} items"),
            AiProblemKind::TooMany => write!(f, ": more than {AI_MAX_ITEMS} items"),
            AiProblemKind::NotAList => f.write_str(": must be a list"),
            AiProblemKind::BadPath if self.field == AiField::Docs => {
                f.write_str(": not a page path such as docs/decisions/x.md")
            }
            AiProblemKind::BadPath => {
                f.write_str(": not a code root and a path inside it, such as web:src/**")
            }
            AiProblemKind::Duplicate => f.write_str(": written twice"),
            AiProblemKind::TooLarge => write!(f, ": more than {AI_MAX_BYTES} bytes in all"),
        }
    }
}

/// What an issue's frontmatter says under `ai_context`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiContextRead {
    Absent,
    Present {
        context: AiContext,
        /// Keys of the block this version does not know, in file order.
        unknown_keys: Vec<String>,
    },
    /// Shown as its problems, never as a brief.
    Invalid {
        problems: Vec<AiContextProblem>,
    },
    /// Written for another version, given as written and cut to 20 characters.
    Unsupported {
        version: String,
    },
}

impl AiContextRead {
    /// The word for the state, the same in every output.
    pub fn state(&self) -> &'static str {
        match self {
            AiContextRead::Absent => "absent",
            AiContextRead::Present { .. } => "present",
            AiContextRead::Invalid { .. } => "invalid",
            AiContextRead::Unsupported { .. } => "unsupported_version",
        }
    }
}

impl AiContext {
    /// Trim, normalise the pointers and check every rule. Every problem is
    /// answered, not only the first.
    pub fn new(draft: AiContextDraft) -> Result<AiContext, Vec<AiContextProblem>> {
        let mut check = Check::default();
        let summary = draft.summary.trim().to_owned();
        if summary.is_empty() {
            check.add(AiField::Summary, None, AiProblemKind::Missing);
        } else {
            check.text(AiField::Summary, None, &summary);
        }
        let acceptance = check.texts(AiField::Acceptance, &draft.acceptance);
        let out_of_scope = check.texts(AiField::OutOfScope, &draft.out_of_scope);
        let docs = check.pointers(AiField::Docs, &draft.docs, page, |p| p.as_str().to_owned());
        let code = check.pointers(AiField::Code, &draft.code, place, MapPath::written);
        if check.bytes > AI_MAX_BYTES {
            check.add(AiField::Block, None, AiProblemKind::TooLarge);
        }
        if !check.problems.is_empty() {
            return Err(check.problems);
        }
        Ok(AiContext {
            summary,
            acceptance,
            out_of_scope,
            docs,
            code,
        })
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn acceptance(&self) -> &[String] {
        &self.acceptance
    }

    pub fn out_of_scope(&self) -> &[String] {
        &self.out_of_scope
    }

    pub fn docs(&self) -> &[DocPath] {
        &self.docs
    }

    pub fn code(&self) -> &[MapPath] {
        &self.code
    }

    /// The same statement as a draft: pointers as text, pages with `.md`.
    pub fn to_draft(&self) -> AiContextDraft {
        AiContextDraft {
            summary: self.summary.clone(),
            acceptance: self.acceptance.clone(),
            out_of_scope: self.out_of_scope.clone(),
            docs: self.docs.iter().map(|d| d.as_str().to_owned()).collect(),
            code: self.code.iter().map(MapPath::written).collect(),
        }
    }
}

/// The problems found so far, and the bytes counted.
#[derive(Default)]
struct Check {
    problems: Vec<AiContextProblem>,
    bytes: usize,
}

impl Check {
    fn add(&mut self, field: AiField, item: Option<usize>, kind: AiProblemKind) {
        self.problems.push(AiContextProblem { field, item, kind });
    }

    /// One value of text, already trimmed and not empty.
    fn text(&mut self, field: AiField, item: Option<usize>, text: &str) {
        self.bytes += text.len();
        if let Some(kind) = not_plain(text) {
            self.add(field, item, kind);
        } else if text.chars().count() > AI_TEXT_CHARS {
            self.add(field, item, AiProblemKind::TooLong);
        }
    }

    /// The items past the limit are one problem together, not one each.
    fn texts(&mut self, field: AiField, items: &[String]) -> Vec<String> {
        if items.len() > AI_MAX_ITEMS {
            self.add(field, None, AiProblemKind::TooMany);
        }
        let mut out = Vec::new();
        for (i, text) in items.iter().take(AI_MAX_ITEMS).enumerate() {
            let text = text.trim();
            if text.is_empty() {
                self.add(field, Some(i + 1), AiProblemKind::Empty);
            } else {
                self.text(field, Some(i + 1), text);
            }
            out.push(text.to_owned());
        }
        out
    }

    fn pointers<T>(
        &mut self,
        field: AiField,
        items: &[String],
        parse: impl Fn(&str) -> Option<T>,
        written: impl Fn(&T) -> String,
    ) -> Vec<T> {
        if items.len() > AI_MAX_POINTERS {
            self.add(field, None, AiProblemKind::TooMany);
        }
        let mut out = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for (i, text) in items.iter().take(AI_MAX_POINTERS).enumerate() {
            let text = text.trim();
            let problem = if text.is_empty() {
                AiProblemKind::Empty
            } else if let Some(kind) = not_plain(text) {
                kind
            } else if text.len() > AI_POINTER_BYTES {
                AiProblemKind::TooLong
            } else if let Some(pointer) = parse(text) {
                let written = written(&pointer);
                if !seen.contains(&written) {
                    self.bytes += written.len();
                    seen.push(written);
                    out.push(pointer);
                    continue;
                }
                AiProblemKind::Duplicate
            } else {
                AiProblemKind::BadPath
            };
            self.add(field, Some(i + 1), problem);
        }
        out
    }
}

/// Whether a character can make a line look like something else than what it
/// says: a control character, a line or paragraph separator, or one of the
/// controls that reorder the text around them. Joiners and the marks of text
/// running from right to left are not among them; scripts are written with
/// those.
pub fn disturbs_a_line(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Why a value is not plain text on one line, when it is not.
fn not_plain(text: &str) -> Option<AiProblemKind> {
    if text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        Some(AiProblemKind::NotSingleLine)
    } else if text.contains(disturbs_a_line) {
        Some(AiProblemKind::ControlCharacter)
    } else {
        None
    }
}

/// The page a wiki link of this text would name.
fn page(text: &str) -> Option<DocPath> {
    let stem = text.strip_suffix(".md").unwrap_or(text);
    DocPath::parse(&format!("{stem}.md")).ok()
}

/// A place in a code root. It is never an address or a path out of the root,
/// so nothing can be reached because an issue names it (I7).
fn place(text: &str) -> Option<MapPath> {
    let at = MapPath::parse(text)?;
    let root_ok = at.root.len() <= ROOT_CHARS
        && at
            .root
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    let glob_ok = !at.glob.starts_with('/')
        && !at.glob.contains('\\')
        && !at.glob.contains("://")
        && at.glob.split('/').all(|segment| segment != "..");
    (root_ok && glob_ok).then_some(at)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn draft() -> AiContextDraft {
        AiContextDraft {
            summary: "A draft is restored.".into(),
            ..AiContextDraft::default()
        }
    }

    /// The problems of a draft, as `field[:item] code`.
    fn problems(draft: AiContextDraft) -> Vec<String> {
        match AiContext::new(draft) {
            Ok(_) => Vec::new(),
            Err(problems) => problems
                .iter()
                .map(|p| {
                    let item = p.item.map(|i| format!(":{i}")).unwrap_or_default();
                    format!("{}{item} {}", p.field.as_str(), p.kind.as_str())
                })
                .collect(),
        }
    }

    fn many(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("item {i}")).collect()
    }

    #[test]
    fn a_summary_is_required_and_is_one_line_of_at_most_280_characters() {
        let summary = |text: &str| {
            problems(AiContextDraft {
                summary: text.into(),
                ..draft()
            })
        };
        assert!(summary("Draf faktur dipulihkan.").is_empty());
        assert_eq!(summary(""), ["summary missing"]);
        assert_eq!(summary(" \t "), ["summary missing"]);
        assert_eq!(summary("one\ntwo"), ["summary not_single_line"]);
        assert_eq!(summary("one\u{1b}[31mred"), ["summary control_character"]);
        assert_eq!(summary("one\ttwo"), ["summary control_character"]);
        for c in ['\u{2028}', '\u{2029}'] {
            let text = format!("one{c}two");
            assert_eq!(summary(&text), ["summary not_single_line"], "{c:?}");
        }
        for c in ('\u{202a}'..='\u{202e}').chain('\u{2066}'..='\u{2069}') {
            let text = format!("one{c}two");
            assert_eq!(summary(&text), ["summary control_character"], "{c:?}");
        }
        // What scripts and emoji are written with: joiners, and the marks of
        // text that runs from right to left.
        for c in ['\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}', '\u{61c}'] {
            assert!(summary(&format!("one{c}two")).is_empty(), "{c:?}");
        }
        // Characters, not bytes: each of these is three bytes.
        assert!(summary(&"下".repeat(280)).is_empty());
        assert_eq!(summary(&"下".repeat(281)), ["summary too_long"]);
    }

    #[test]
    fn text_lists_hold_at_most_ten_checked_items() {
        assert!(problems(AiContextDraft {
            acceptance: many(10),
            out_of_scope: many(10),
            ..draft()
        })
        .is_empty());
        assert_eq!(
            problems(AiContextDraft {
                acceptance: many(11),
                out_of_scope: vec!["fine".into(), " ".into(), "x".repeat(281), "a\rb".into()],
                ..draft()
            }),
            [
                "acceptance too_many",
                "out_of_scope:2 empty",
                "out_of_scope:3 too_long",
                "out_of_scope:4 not_single_line",
            ]
        );
    }

    #[test]
    fn a_page_is_named_like_a_wiki_link_and_kept_with_its_extension() {
        let context = AiContext::new(AiContextDraft {
            docs: vec!["docs/decisions/gate".into(), " notes/x.md ".into()],
            ..draft()
        })
        .unwrap();
        assert_eq!(
            context.to_draft().docs,
            ["docs/decisions/gate.md", "notes/x.md"]
        );
        for bad in [
            "https://example.com/x.md",
            "docs/../../etc/passwd",
            "/docs/x.md",
            "issues/2026/x.md",
            "gate",
            "docs/x y.md",
        ] {
            assert_eq!(
                problems(AiContextDraft {
                    docs: vec!["docs/a.md".into(), bad.into()],
                    ..draft()
                }),
                ["docs:2 bad_path"],
                "{bad}"
            );
        }
    }

    #[test]
    fn a_code_pointer_is_a_root_and_a_path_inside_it() {
        let context = AiContext::new(AiContextDraft {
            code: vec![
                "billing: src/drafts/**".into(),
                "web.app_2:src/[id]/a..b.ts".into(),
            ],
            ..draft()
        })
        .unwrap();
        assert_eq!(
            context.to_draft().code,
            ["billing:src/drafts/**", "web.app_2:src/[id]/a..b.ts"]
        );
        for bad in [
            "billing",
            "billing:",
            ":src/**",
            "billing:../secrets",
            "billing:src/../../x",
            "billing:/etc/passwd",
            "https://example.com/x",
            "git:ssh://host/x",
            "C:\\temp",
            "a b:src/**",
            "$(id):src/**",
        ] {
            assert_eq!(
                problems(AiContextDraft {
                    code: vec![bad.into()],
                    ..draft()
                }),
                ["code:1 bad_path"],
                "{bad}"
            );
        }
        let long_root = format!("{}:src/**", "r".repeat(81));
        assert_eq!(
            problems(AiContextDraft {
                code: vec![long_root],
                ..draft()
            }),
            ["code:1 bad_path"]
        );
    }

    #[test]
    fn pointers_are_few_short_and_named_once() {
        let docs = |n: usize| (1..=n).map(|i| format!("docs/p{i}.md")).collect();
        let code = |n: usize| (1..=n).map(|i| format!("web:src/{i}")).collect();
        assert!(problems(AiContextDraft {
            docs: docs(8),
            code: code(8),
            ..draft()
        })
        .is_empty());
        assert_eq!(
            problems(AiContextDraft {
                docs: docs(9),
                code: code(9),
                ..draft()
            }),
            ["docs too_many", "code too_many"]
        );
        let glob = |bytes: usize| format!("web:{}", "x".repeat(bytes - 4));
        assert!(problems(AiContextDraft {
            code: vec![glob(200)],
            ..draft()
        })
        .is_empty());
        assert_eq!(
            problems(AiContextDraft {
                docs: vec!["docs/a".into(), "docs/a.md".into()],
                code: vec![glob(201), "web:a".into(), "web: a".into()],
                ..draft()
            }),
            ["docs:2 duplicate", "code:1 too_long", "code:3 duplicate"]
        );
    }

    #[test]
    fn everything_together_is_at_most_4000_bytes() {
        // 14 texts of 280 bytes are 3920; the summary makes 80 more.
        let full = |summary: usize| AiContextDraft {
            summary: "s".repeat(summary),
            acceptance: vec!["a".repeat(280); 10],
            out_of_scope: vec!["o".repeat(280); 4],
            ..AiContextDraft::default()
        };
        assert!(problems(full(80)).is_empty());
        assert_eq!(problems(full(81)), ["ai_context too_large"]);
    }

    #[test]
    fn every_problem_is_answered_at_once_and_names_its_field() {
        let found = AiContext::new(AiContextDraft {
            summary: String::new(),
            acceptance: vec!["x".repeat(281)],
            docs: vec!["nowhere".into()],
            ..AiContextDraft::default()
        })
        .unwrap_err();
        let text: Vec<String> = found.iter().map(ToString::to_string).collect();
        assert_eq!(
            text,
            [
                "summary: missing",
                "acceptance item 1: longer than 280 characters",
                "docs item 1: not a page path such as docs/decisions/x.md",
            ]
        );
    }

    #[test]
    fn values_are_trimmed_and_a_checked_context_makes_the_same_draft_again() {
        let context = AiContext::new(AiContextDraft {
            summary: "  Draf dipulihkan. ".into(),
            acceptance: vec![" é下🙂 ".into()],
            out_of_scope: vec!["b".into()],
            docs: vec!["docs/a".into()],
            code: vec!["web:src/**".into()],
        })
        .unwrap();
        assert_eq!(context.summary(), "Draf dipulihkan.");
        assert_eq!(context.acceptance(), ["é下🙂"]);
        assert_eq!(AiContext::new(context.to_draft()), Ok(context));
    }
}
