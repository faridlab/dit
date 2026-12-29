//! The `ai_context` block of an issue file: what each state of it reads as,
//! and that writing it leaves every other byte alone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use dit_model::{AiContext, AiContextDraft, AiContextRead};
use dit_parse::{ai_context_entry, parse_issue, read_ai_context, read_ai_context_entry, Document};

const LEGACY: &str = include_str!("fixtures/ai_context/legacy.md");
const ENGLISH: &str = include_str!("fixtures/ai_context/english.md");
const INDONESIAN: &str = include_str!("fixtures/ai_context/indonesian.md");
const UNICODE: &str = include_str!("fixtures/ai_context/unicode.md");
const UNKNOWN_KEYS: &str = include_str!("fixtures/ai_context/unknown-keys.md");
const UNKNOWN_VERSION: &str = include_str!("fixtures/ai_context/unknown-version.md");

/// Read a file's block, and check on the way what holds for every file: the
/// issue parses with its other fields, and the text the index keeps reads as
/// the file does.
fn read(file: &str) -> AiContextRead {
    let (issue, doc) = parse_issue(file).unwrap_or_else(|e| panic!("{e}\n{file}"));
    assert_eq!(issue.number, Some(12));
    assert_eq!(issue.status, "todo");
    assert_eq!(issue.ai_context, ai_context_entry(&doc));
    let read = read_ai_context(&doc);
    assert_eq!(read_ai_context_entry(issue.ai_context.as_deref()), read);
    read
}

fn present(file: &str) -> (AiContext, Vec<String>) {
    match read(file) {
        AiContextRead::Present {
            context,
            unknown_keys,
        } => (context, unknown_keys),
        other => panic!("not present: {other:?}\n{file}"),
    }
}

/// The legacy file with this block added.
fn with_block(block: &str) -> String {
    LEGACY.replacen("created:", &format!("{block}\ncreated:"), 1)
}

fn texts(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_owned()).collect()
}

fn english() -> AiContextDraft {
    AiContextDraft {
        summary: "An unsubmitted invoice draft is restored when its editor is reopened.".into(),
        acceptance: texts(&[
            "Reopening the editor restores the most recent unsubmitted draft.",
            "A draft older than seven days is not restored.",
        ]),
        out_of_scope: texts(&["Submitted invoices", "Drafts on other devices"]),
        docs: texts(&["docs/decisions/invoice-draft-retention.md"]),
        code: texts(&["billing:src/drafts/**"]),
    }
}

fn indonesian() -> AiContextDraft {
    AiContextDraft {
        summary: "Draf faktur yang belum dikirim dipulihkan saat editornya dibuka kembali.".into(),
        acceptance: texts(&[
            "Membuka kembali editor memulihkan draf terakhir yang belum dikirim.",
            "Batas waktu: draf yang lebih tua dari tujuh hari tidak dipulihkan.",
        ]),
        out_of_scope: texts(&["Faktur yang sudah dikirim"]),
        docs: texts(&["docs/decisions/retensi-draf-faktur.md"]),
        code: vec![],
    }
}

#[test]
fn an_issue_without_a_block_or_with_an_empty_key_has_none() {
    assert_eq!(read(LEGACY), AiContextRead::Absent);
    assert_eq!(read(&with_block("ai_context:")), AiContextRead::Absent);
    assert_eq!(
        read(&with_block("ai_context: # later")),
        AiContextRead::Absent
    );
}

#[test]
fn a_block_that_follows_the_schema_is_read_whole() {
    assert_eq!(present(ENGLISH).0.to_draft(), english());
    assert_eq!(present(INDONESIAN).0.to_draft(), indonesian());
    let (context, unknown) = present(UNICODE);
    assert_eq!(context.summary(), "下書きが復元される — déjà vu 🙂");
    assert_eq!(
        context.acceptance(),
        [
            "期限: 七日",
            "- starts with a dash",
            "She said \"it's done\"",
        ]
    );
    assert!(unknown.is_empty());
}

#[test]
fn what_a_person_may_type_is_read_and_unknown_keys_are_named() {
    let (context, unknown) = present(UNKNOWN_KEYS);
    assert_eq!(context.summary(), "Drafts are restored.");
    assert_eq!(
        context.acceptance(),
        ["Reopening restores the draft", "Old: gone"]
    );
    assert_eq!(context.out_of_scope(), ["Submitted invoices"]);
    assert_eq!(unknown, ["future_key"]);
}

#[test]
fn a_block_of_another_version_is_named_and_not_read() {
    let version = |v: &str| AiContextRead::Unsupported { version: v.into() };
    assert_eq!(read(UNKNOWN_VERSION), version("2"));
    assert_eq!(
        read(&with_block(
            "ai_context:\n  version: 2026-12-29-and-more\n  summary: x"
        )),
        version("2026-12-29-and-more")
    );
    assert_eq!(
        read(&with_block(&format!(
            "ai_context:\n  version: {}",
            "9".repeat(50)
        ))),
        version(&"9".repeat(20))
    );
}

#[test]
fn a_malformed_block_is_its_problems_and_the_issue_still_parses() {
    let v1 = |rest: &str| format!("ai_context:\n  version: 1\n  summary: Fine\n{rest}");
    let criteria: String = (1..=11).map(|i| format!("\n    - item {i}")).collect();
    let cases: Vec<(String, &[&str])> = vec![
        ("ai_context: yes".into(), &["ai_context not_a_mapping"]),
        ("ai_context: [a, b]".into(), &["ai_context not_a_mapping"]),
        ("ai_context:\n  - a".into(), &["ai_context not_a_mapping"]),
        (
            "ai_context:\n  version: 1\n\tsummary: x".replace("\n\t", "\n \t"),
            &["ai_context unparseable"],
        ),
        (
            "ai_context:\n    version: 1\n  summary: x".into(),
            &["ai_context unparseable"],
        ),
        (
            "ai_context:\n  version: 1\n  just words".into(),
            &["ai_context unparseable"],
        ),
        (
            "ai_context:\n  version: 1\n  ---\n  summary: x".into(),
            &["ai_context unparseable"],
        ),
        (
            "ai_context:\n  version: 1\n  summary: x\n  ---".into(),
            &["ai_context unparseable"],
        ),
        (
            "ai_context:\n  version: 1\n  summary: |\n    a\n    b".into(),
            &["ai_context unparseable"],
        ),
        (
            "ai_context:\n  version: 1\nai_context:\n  version: 1".into(),
            &["ai_context duplicate"],
        ),
        ("ai_context:\n  summary: x".into(), &["version missing"]),
        (
            "ai_context:\n  version: [1]\n  summary: x".into(),
            &["version not_single_line"],
        ),
        ("ai_context:\n  version: 1".into(), &["summary missing"]),
        (
            "ai_context:\n  version: 1\n  summary: [a]".into(),
            &["summary not_single_line"],
        ),
        (
            "ai_context:\n  version: 1\n  summary: a\n  summary: b".into(),
            &["summary duplicate"],
        ),
        (
            format!("ai_context:\n  version: 1\n  summary: {}", "x".repeat(281)),
            &["summary too_long"],
        ),
        (
            "ai_context:\n  version: 1\n  summary: a\u{1b}cb".into(),
            &["summary control_character"],
        ),
        (
            v1(&format!("  acceptance:{criteria}")),
            &["acceptance too_many"],
        ),
        (v1("  acceptance: one"), &["acceptance not_a_list"]),
        (
            v1("  acceptance:\n    first: a"),
            &["acceptance not_a_list"],
        ),
        (v1("  acceptance: [a, b] c"), &["acceptance not_a_list"]),
        (
            v1("  acceptance:\n    - one\n    - two\n      goes on\n    - three"),
            &["acceptance:2 not_single_line"],
        ),
        (
            v1("  acceptance:\n    - one\n    -"),
            &["acceptance:2 empty"],
        ),
        (
            v1("  docs: [https://example.com/x.md]"),
            &["docs:1 bad_path"],
        ),
        (v1("  code: [\"billing:../secrets\"]"), &["code:1 bad_path"]),
        (
            "ai_context:\n  version: 1\n  acceptance: one\n  docs: [gate]".into(),
            &[
                "summary missing",
                "acceptance not_a_list",
                "docs:1 bad_path",
            ],
        ),
    ];
    for (block, expected) in cases {
        let AiContextRead::Invalid { problems } = read(&with_block(&block)) else {
            panic!("read as valid:\n{block}");
        };
        let found: Vec<String> = problems
            .iter()
            .map(|p| {
                let item = p.item.map(|i| format!(":{i}")).unwrap_or_default();
                format!("{}{item} {}", p.field.as_str(), p.kind.as_str())
            })
            .collect();
        assert_eq!(found, expected, "{block}");
    }
}

/// Every nested frontmatter value has this limit in every release: a blank
/// line ends it, so what follows is not frontmatter. Pinned because the guide
/// tells authors so.
#[test]
fn a_blank_line_inside_the_block_still_makes_the_file_unreadable() {
    let file = with_block("ai_context:\n  version: 1\n\n  summary: x");
    assert!(Document::parse(&file).is_err());
}
