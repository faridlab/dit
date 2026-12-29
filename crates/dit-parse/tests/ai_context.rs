//! The `ai_context` block of an issue file: what each state of it reads as,
//! and that writing it leaves every other byte alone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use dit_model::{AiContext, AiContextDraft, AiContextRead};
use dit_parse::{
    ai_context_entry, ai_context_text, clear_ai_context, parse_ai_context_text, parse_issue,
    read_ai_context, read_ai_context_entry, set_ai_context, AiContextChange, AiContextWriteError,
    Document,
};

const LEGACY: &str = include_str!("fixtures/ai_context/legacy.md");
const ENGLISH: &str = include_str!("fixtures/ai_context/english.md");
const INDONESIAN: &str = include_str!("fixtures/ai_context/indonesian.md");
const UNICODE: &str = include_str!("fixtures/ai_context/unicode.md");
const UNKNOWN_KEYS: &str = include_str!("fixtures/ai_context/unknown-keys.md");
const COMMENTED: &str = include_str!("fixtures/ai_context/commented-lists.md");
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
fn a_block_of_another_version_is_named_even_when_its_lines_make_no_sense_here() {
    for block in [
        "ai_context:\n  version: 2\n  just words",
        "ai_context:\n  version: \"2\" # new\n  summary: |\n    a\n    b",
        "ai_context:\n  # note\n  summary: >\n    a\n  version: 2",
        "ai_context:\n    summary: x\n  version: 2",
    ] {
        let file = with_block(block);
        let unsupported = || AiContextWriteError::Unsupported("2".into());
        assert_eq!(
            read(&file),
            AiContextRead::Unsupported {
                version: "2".into()
            },
            "{block}"
        );
        let mut doc = Document::parse(&file).unwrap();
        assert_eq!(clear_ai_context(&mut doc, LATER), Err(unsupported()));
        assert_eq!(
            set_ai_context(&mut doc, &checked(english()), LATER),
            Err(unsupported())
        );
        assert_eq!(doc.to_string(), file);
    }
    for block in [
        "ai_context:\n  version: 1\n  just words",
        "ai_context:\n  version:\n  just words",
        "ai_context:\n  version: \"1\n  summary: x",
        "ai_context:\n  version: [2]\n  just words",
        "ai_context:\n  just words\n  future:\n    version: 2",
    ] {
        let AiContextRead::Invalid { problems } = read(&with_block(block)) else {
            panic!("no version of the block is named here:\n{block}");
        };
        assert_eq!(problems[0].kind.as_str(), "unparseable", "{block}");
    }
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

#[test]
fn a_comment_may_stand_at_any_indentation() {
    for block in [
        "ai_context:\n    # note first\n  version: 1\n  summary: fine",
        "ai_context:\n # note first\n  version: 1\n  summary: fine",
        "ai_context:\n  version: 1\n # shallow\n  summary: fine\n      # deep",
        "ai_context:\n  version: 1\n  summary: fine\n  acceptance:\n  # as the keys\n    - a\n \
         # shallow\n    - b\n  # last\n  docs:\n  # none yet",
    ] {
        let file = with_block(block);
        let (context, unknown) = present(&file);
        assert_eq!(context.summary(), "fine", "{block}");
        assert!(unknown.is_empty());
        if block.contains("- b") {
            assert_eq!(context.acceptance(), ["a", "b"]);
        }

        let mut draft = context.to_draft();
        assert_eq!(set(&file, draft.clone()), (false, file.clone()));
        draft.summary = "Better".into();
        assert_eq!(
            set(&file, draft).1,
            later(&file).replace("summary: fine", "summary: Better"),
            "every comment stays as typed"
        );
    }
    let AiContextRead::Invalid { problems } = read(&with_block(
        "ai_context:\n  version: 1\n  summary:\n  # later",
    )) else {
        panic!("a summary of comments only read as valid");
    };
    assert_eq!(problems[0].to_string(), "summary: missing");
}

/// Every nested frontmatter value has this limit in every release: a blank
/// line ends it, so what follows is not frontmatter. Pinned because the guide
/// tells authors so.
#[test]
fn a_blank_line_inside_the_block_still_makes_the_file_unreadable() {
    let file = with_block("ai_context:\n  version: 1\n\n  summary: x");
    assert!(Document::parse(&file).is_err());
}

// -- writing ------------------------------------------------------------------

const LATER: &str = "2026-12-29T10:00:00Z";

fn checked(draft: AiContextDraft) -> AiContext {
    AiContext::new(draft).unwrap()
}

/// Set a block on a file: whether it changed, and the file after.
fn set(file: &str, draft: AiContextDraft) -> (bool, String) {
    let (change, file) = change(file, draft);
    (change.changed, file)
}

fn change(file: &str, draft: AiContextDraft) -> (AiContextChange, String) {
    let mut doc = Document::parse(file).unwrap();
    let change = set_ai_context(&mut doc, &checked(draft), LATER).unwrap();
    (change, doc.to_string())
}

fn later(file: &str) -> String {
    file.replace(
        "updated: 2026-12-01T09:00:00Z",
        &format!("updated: {LATER}"),
    )
}

/// The lines two texts do not share, `-` from the first and `+` from the
/// second.
fn diff(before: &str, after: &str) -> Vec<String> {
    let only = |sign: &str, of: &str, not_in: &str| -> Vec<String> {
        let other: Vec<&str> = not_in.lines().collect();
        of.lines()
            .filter(|l| !other.contains(l))
            .map(|l| format!("{sign}{l}"))
            .collect()
    };
    [only("-", before, after), only("+", after, before)].concat()
}

#[test]
fn a_new_block_is_written_in_canonical_form() {
    for (draft, whole) in [(english(), ENGLISH), (indonesian(), INDONESIAN)] {
        let start = whole.find("ai_context:").unwrap();
        let end = whole.find("created:").unwrap();
        let block = &whole[start..end];
        let (changed, file) = set(LEGACY, draft);
        assert!(changed);
        // A new key goes after the last one.
        let expected = later(LEGACY).replace(
            "future_field: keep me\n",
            &format!("future_field: keep me\n{block}"),
        );
        assert_eq!(file, expected);
    }
}

#[test]
fn setting_the_same_block_changes_nothing_and_leaves_updated_alone() {
    for file in [ENGLISH, INDONESIAN, UNICODE, UNKNOWN_KEYS, COMMENTED] {
        let draft = present(file).0.to_draft();
        assert_eq!(set(file, draft), (false, file.to_owned()));
    }
}

#[test]
fn setting_one_field_rewrites_only_its_lines() {
    let mut draft = english();
    draft.summary = "Drafts: restored.".into();
    let (_, file) = set(ENGLISH, draft);
    assert_eq!(
        diff(ENGLISH, &file),
        [
            "-  summary: An unsubmitted invoice draft is restored when its editor is reopened.",
            "-updated: 2026-12-01T09:00:00Z",
            "+  summary: \"Drafts: restored.\"",
            &format!("+updated: {LATER}"),
        ]
    );

    // An emptied list takes its key with it.
    let mut draft = english();
    draft.docs = vec![];
    let (_, file) = set(ENGLISH, draft);
    assert!(!file.contains("docs"), "{file}");
}

#[test]
fn unknown_keys_comments_and_hand_written_lists_survive_a_set() {
    let mut draft = present(UNKNOWN_KEYS).0.to_draft();
    draft.summary = "Drafts come back.".into();
    let (_, file) = set(UNKNOWN_KEYS, draft.clone());
    assert_eq!(
        file,
        later(UNKNOWN_KEYS).replace("Drafts are restored. #", "Drafts come back. #")
    );

    // The flow list becomes one item a line only once its value changes.
    draft.acceptance.push("Another".into());
    let (_, file) = set(&file, draft);
    assert!(
        file.contains(
            "    acceptance:\n      - Reopening restores the draft\n      - \"Old: gone\"\n      - Another\n    future_key:\n        nested: yes\n        deeper:\n            - one\n"
        ),
        "{file}"
    );
}

/// Set only `acceptance` on the commented file: the lines of the list after,
/// and the comments that were dropped.
fn relist(items: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut draft = present(COMMENTED).0.to_draft();
    draft.acceptance = texts(items);
    let (change, file) = change(COMMENTED, draft.clone());
    assert_eq!(present(&file).0.to_draft(), draft, "{file}");
    let (head, rest) = file
        .split_once("  summary: Drafts are restored.\n")
        .unwrap();
    let (list, tail) = rest.split_once("  out_of_scope:").unwrap();
    let (head_before, rest) = COMMENTED
        .split_once("  summary: Drafts are restored.\n")
        .unwrap();
    assert_eq!(head, head_before);
    assert_eq!(tail, later(rest.split_once("  out_of_scope:").unwrap().1));
    let list = list.lines().map(|l| l.trim_start().to_owned()).collect();
    (list, change.dropped_comments)
}

#[test]
fn changing_a_list_keeps_the_lines_and_comments_of_every_item_that_stays() {
    let none: [&str; 0] = [];
    let (list, dropped) = relist(&["one", "two and a half", "new: item", "three", "last"]);
    assert_eq!(
        list,
        [
            "acceptance:",
            "# agreed with legal, do not reword",
            "- 'one' # from the contract",
            "- two and a half # Budi asked",
            "- \"new: item\"",
            "# the hard one",
            "- three",
            "- last",
            "# more to come",
        ]
    );
    assert_eq!(dropped, none);

    // A comment moves with the item below it.
    let (list, dropped) = relist(&["three", "two and a half", "one"]);
    assert_eq!(
        list,
        [
            "acceptance:",
            "# the hard one",
            "- three",
            "- two and a half # Budi asked",
            "# agreed with legal, do not reword",
            "- 'one' # from the contract",
            "# more to come",
        ]
    );
    assert_eq!(dropped, none);
}

#[test]
fn a_comment_whose_item_is_gone_keeps_its_place_or_is_named() {
    // Reworded and removed: the comment lines stay, those on the items go.
    let (list, dropped) = relist(&["One", "two and a half", "four"]);
    assert_eq!(
        list,
        [
            "acceptance:",
            "# agreed with legal, do not reword",
            "- One",
            "- two and a half # Budi asked",
            "# the hard one",
            "- four",
            "# more to come",
        ]
    );
    assert_eq!(dropped, ["# from the contract"]);

    // The key goes with its last item, the comment lines do not.
    let (list, dropped) = relist(&[]);
    assert_eq!(
        list,
        [
            "# agreed with legal, do not reword",
            "# the hard one",
            "# more to come",
        ]
    );
    assert_eq!(dropped, ["# from the contract", "# Budi asked"]);
}

#[test]
fn a_flow_list_and_a_list_as_deep_as_its_key_keep_their_comments() {
    let mut draft = present(COMMENTED).0.to_draft();
    draft.out_of_scope.push("Other devices".into());
    draft.docs = texts(&["docs/a.md", "docs/c.md"]);
    let (change, file) = change(COMMENTED, draft.clone());
    assert_eq!(present(&file).0.to_draft(), draft);
    assert!(
        file.contains(
            "  # for now\n  out_of_scope:\n    - Submitted invoices\n    - Other devices\n  \
             docs:\n  # as the keys\n  - docs/a.md\n  - docs/c.md\n  # about the code below\n"
        ),
        "{file}"
    );
    assert_eq!(change.dropped_comments, ["# the old page"]);
}

#[test]
fn comments_in_a_broken_block_are_kept_or_named_too() {
    let file = with_block(
        "ai_context:\n  summary: a # first\n  summary: b # second\n  acceptance:\n    \
         - x # on x\n    # below x\n      goes on\n  acceptance:\n    # twice\n    - y\n  \
         version:\n    # which one?\n  docs: one # not a list",
    );
    let (change, after) = change(&file, english());
    assert_eq!(present(&after).0.to_draft(), english());
    for kept in [
        "# first",
        "# below x",
        "# twice",
        "# which one?",
        "# not a list",
    ] {
        assert!(after.contains(kept), "{kept} is gone from:\n{after}");
    }
    assert_eq!(change.dropped_comments, ["# second", "# on x"]);
}

#[test]
fn an_invalid_block_that_parses_can_be_set_and_keeps_what_dit_does_not_know() {
    let file = with_block(
        "ai_context:\n  summary: [x]\n  summary: twice\n  acceptance: one\n  note: \"keep: me\"",
    );
    let (changed, file) = set(&file, english());
    assert!(changed);
    let (context, unknown) = present(&file);
    assert_eq!(context.to_draft(), english());
    assert_eq!(unknown, ["note"]);
    assert!(file.contains("  note: \"keep: me\"\n"), "{file}");
}

#[test]
fn a_set_block_reads_back_whatever_stood_there_before() {
    for block in [
        "ai_context:\n  summary: a\n  summary: b\n      # deeper",
        "ai_context:\n  summary: a\n  version: 1\n  version: 1\n      # deeper\n  note: x",
        "ai_context:\n  acceptance:\n    - a\n   # under\n  acceptance: [b]\n  # last",
        "ai_context:\n  note:\n  summary: [a]\n # shallow\n  docs:\n      # deep\n  code: x",
    ] {
        let (changed, file) = set(&with_block(block), english());
        assert!(changed);
        assert_eq!(present(&file).0.to_draft(), english(), "{file}");
    }
}

#[test]
fn clearing_removes_the_key_and_keeps_every_other_byte() {
    let mut doc = Document::parse(ENGLISH).unwrap();
    assert!(clear_ai_context(&mut doc, LATER).unwrap());
    let legacy = later(LEGACY);
    assert_eq!(doc.to_string(), legacy);
    assert!(!clear_ai_context(&mut doc, "2027-01-01T00:00:00Z").unwrap());
    assert_eq!(doc.to_string(), legacy, "nothing to clear is no change");
}

#[test]
fn a_block_nobody_here_can_read_is_not_overwritten() {
    let mut doc = Document::parse(UNKNOWN_VERSION).unwrap();
    let unsupported = AiContextWriteError::Unsupported("2".into());
    assert_eq!(
        set_ai_context(&mut doc, &checked(english()), LATER),
        Err(unsupported)
    );
    assert!(clear_ai_context(&mut doc, LATER).is_err());
    assert_eq!(doc.to_string(), UNKNOWN_VERSION);

    for block in [
        "ai_context: yes",
        "ai_context:\n    version: 1\n  summary: x",
        "ai_context:\n  version: 1\nai_context:\n  version: 1",
    ] {
        let file = with_block(block);
        let mut doc = Document::parse(&file).unwrap();
        assert_eq!(
            set_ai_context(&mut doc, &checked(english()), LATER),
            Err(AiContextWriteError::Unreadable)
        );
        assert_eq!(doc.to_string(), file);
        assert!(clear_ai_context(&mut doc, LATER).unwrap());
        assert_eq!(read(&doc.to_string()), AiContextRead::Absent, "{block}");
    }
}

#[test]
fn a_comment_on_an_empty_key_does_not_break_the_file() {
    let (_, file) = set(&with_block("ai_context: # to be written"), english());
    assert_eq!(present(&file).0.to_draft(), english());
    assert!(file.contains("# to be written\nai_context:\n"), "{file}");
}

#[test]
fn fmt_leaves_a_file_with_a_block_unchanged() {
    for file in [ENGLISH, INDONESIAN, UNICODE, UNKNOWN_KEYS, UNKNOWN_VERSION] {
        // It formats the body only, and drops the blank line before it.
        let formatted = dit_parse::fmt::fmt(file).unwrap();
        assert_eq!(formatted, file.replace("---\n\nIsi", "---\nIsi"));
        let messy = file.replace("Isi asli", "* a\n* b\n\n\n\nIsi asli");
        let formatted = dit_parse::fmt::fmt(&messy).unwrap();
        assert_eq!(
            ai_context_entry(&Document::parse(&formatted).unwrap()),
            ai_context_entry(&Document::parse(file).unwrap())
        );
    }
}

#[test]
fn every_string_survives_write_then_read_in_every_place() {
    let hard = [
        "- x",
        "-",
        "--",
        "a: b",
        "a:",
        ": a",
        "x #y",
        "# y",
        "\"q\"",
        "\"q\" and \"r\"",
        "it's",
        "'",
        "''",
        "\"",
        "'a' b'",
        "[a]",
        "[WIP] restore",
        "a [b",
        "a ] b",
        "a, 'b",
        "{a: 1}",
        "yes",
        "null",
        "~",
        "12",
        "1e3",
        "*bold*",
        "&a",
        "!tag",
        "|",
        ">",
        "%x",
        "@me",
        "`x`",
        "C:\\temp",
        "a\\",
        "say \"it's\" # [now",
        "---",
        "...",
        "ai_context:",
        "下書き: 復元",
        "é\u{301}",
        "🙂",
        "a\u{200d}b",
        "a\u{200f}b",
        "a\u{a0}b",
        "<img src=x onerror=alert(1)>",
        "acceptance:",
        "$(rm -rf /)",
    ];
    for value in hard {
        let draft = AiContextDraft {
            summary: value.into(),
            acceptance: texts(&[value, "plain", value]),
            out_of_scope: texts(&[value]),
            ..AiContextDraft::default()
        };
        let (_, file) = set(LEGACY, draft.clone());
        assert_eq!(present(&file).0.to_draft(), draft, "{file}");
        // And over a block that is already there.
        let (_, file) = set(UNKNOWN_KEYS, draft.clone());
        assert_eq!(present(&file).0.to_draft(), draft, "{file}");
        let text = ai_context_text(&checked(draft.clone()));
        assert_eq!(parse_ai_context_text(&text).unwrap(), draft, "{text}");
    }
}

// -- the text form --------------------------------------------------------------

#[test]
fn the_text_form_is_the_block_without_its_key() {
    let text = ai_context_text(&checked(indonesian()));
    assert_eq!(
        text,
        "version: 1\n\
         summary: Draf faktur yang belum dikirim dipulihkan saat editornya dibuka kembali.\n\
         acceptance:\n  \
         - Membuka kembali editor memulihkan draf terakhir yang belum dikirim.\n  \
         - \"Batas waktu: draf yang lebih tua dari tujuh hari tidak dipulihkan.\"\n\
         out_of_scope:\n  - Faktur yang sudah dikirim\n\
         docs:\n  - docs/decisions/retensi-draf-faktur.md\n"
    );
    assert_eq!(parse_ai_context_text(&text).unwrap(), indonesian());
}

#[test]
fn an_input_may_be_the_block_itself_and_may_hold_blank_lines() {
    let start = ENGLISH.find("ai_context:").unwrap();
    let end = ENGLISH.find("created:").unwrap();
    let block = &ENGLISH[start..end];
    let spaced = block.replace("  acceptance", "\n  acceptance");
    let windows = format!("\u{feff}{}", block.replace('\n', "\r\n"));
    let bare = block
        .replace("ai_context:\n", "")
        .replace("  version: 1\n", "");
    for text in [block, &spaced, &windows, &bare] {
        assert_eq!(parse_ai_context_text(text).unwrap(), english(), "{text}");
    }
}

#[test]
fn an_input_that_is_not_a_brief_is_refused_naming_what_is_wrong() {
    let long = format!("summary: x\n{}: y", "k".repeat(500));
    let huge = "# x\n".repeat(20_000);
    for (text, expected) in [
        ("just a sentence", "line 1"),
        ("summary: x\n\n\nwords here", "line 4"),
        ("ai_context:\n  summary: x\n\n  words here", "line 4"),
        ("summary: x\n---\n", "line 2"),
        ("summary: \"x\n", "summary"),
        ("sumary: x", "`sumary`"),
        ("summary: x\nscope\u{1b}[: y", "unknown key"),
        (&long, "unknown key `kkk"),
        ("version: 2\nsummary: x", "version `2`"),
        ("summary: x\nacceptance: one", "acceptance: must be a list"),
        ("summary: [WIP] x", "summary: must be one line of text"),
        ("summary: x\nsummary: y", "summary: written twice"),
        (
            "summary: x\ndocs:\n  - a\n    b",
            "docs item 1: must be one line",
        ),
        (&huge, "too large"),
    ] {
        let error = parse_ai_context_text(text).unwrap_err().to_string();
        assert!(error.contains(expected), "{expected:?} not in: {error}");
        assert!(error.len() < 400, "{error}");
        assert!(!error.contains(char::is_control), "{error:?}");
    }
}
