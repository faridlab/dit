//! Issues: create, change, comment, number, resolve and delete — and every read sees it.

use dit_core::{Dit, DitError, ReindexMode};
use dit_model::{FieldPatch, IssueKind};
use dit_vcs::Repo;

use crate::{draft, draft_with, issue_with, workspace};

#[test]
fn a_committed_create_is_visible_to_every_read() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Login timeout")).unwrap();
    let short = id.short_ref().as_str().to_owned();
    let sha = tx.commit("create 1 issue").unwrap().unwrap();
    assert_eq!(sha.len(), 40);

    // By full id and by short ref, from the index.
    assert!(dit.get(id.as_str()).unwrap().is_some());
    let by_short = dit.get(&short).unwrap().expect("short ref resolves");
    assert_eq!(by_short.issue.id, id);
    // By DQL.
    let hits = dit.query("status = todo AND label = auth", None).unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    // History includes the creation events.
    let events = dit.history(&id, Some("status")).unwrap();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].new_value.as_deref(), Some("todo"));
    // git saw exactly one commit, and the tree is clean.
    assert!(!dit.status().dirty);
}

#[test]
fn a_status_change_updates_the_index_and_appends_history() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Login timeout")).unwrap();
    tx.commit("create").unwrap();

    let mut tx = dit.transaction("budi").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            status: Some("in_progress".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("start work").unwrap();

    let issue = dit.get(id.as_str()).unwrap().unwrap();
    assert_eq!(issue.issue.status, "in_progress");
    let events = dit.history(&id, Some("status")).unwrap();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[1].old_value.as_deref(), Some("todo"));
    assert_eq!(events[1].new_value.as_deref(), Some("in_progress"));
    assert_eq!(
        events[1].author, "budi",
        "attribution follows the transaction author"
    );
}

#[test]
fn comments_are_written_committed_and_readable_from_the_index() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Login timeout")).unwrap();
    let cid = tx.comment(&id, "budi", None, "Reproduced on 3G.").unwrap();
    tx.commit("create with comment").unwrap();

    let comments = dit.comments(&id).unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].id, cid);
    assert_eq!(comments[0].author, "budi");
    assert_eq!(comments[0].body, "Reproduced on 3G.");
}

#[test]
fn creation_assigns_sequential_numbers_when_numbering_is_local() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    let mut tx = dit.transaction("farid").unwrap();
    let a = tx.create_issue(draft_with("First", "Body.")).unwrap();
    // Two issues in ONE transaction must still count up — the index does not
    // know about the first staged issue yet, so the facade carries the cursor.
    let b = tx.create_issue(draft_with("Second", "Body.")).unwrap();
    tx.commit("two issues").unwrap();

    assert_eq!(dit.get(a.as_str()).unwrap().unwrap().issue.number, Some(1));
    assert_eq!(dit.get(b.as_str()).unwrap().unwrap().issue.number, Some(2));

    // The next writer starts from the indexed max, not from 1 again.
    let mut tx = dit.transaction("farid").unwrap();
    let c = tx.create_issue(draft_with("Third", "Body.")).unwrap();
    tx.commit("third").unwrap();
    assert_eq!(dit.get(c.as_str()).unwrap().unwrap().issue.number, Some(3));

    // Numbers are queryable in DQL.
    let hits = dit.query("number = 2", None).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].issue.id, b);

    // And `#2` resolves like a short ref does.
    assert_eq!(dit.get("#2").unwrap().unwrap().issue.id, b);
    assert!(dit.get("#99").unwrap().is_none());
}

#[test]
fn on_merge_numbering_leaves_numbers_unset_until_the_bot_assigns_them() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    std::fs::create_dir_all(tmp.path().join(".dit")).unwrap();
    std::fs::write(
        tmp.path().join(".dit/config.yaml"),
        "schema_version: 1
layout: dotdir
numbering: on-merge
",
    )
    .unwrap();
    dit.reindex(ReindexMode::State).unwrap();

    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft_with("Unnumbered", "Body.")).unwrap();
    tx.commit("create").unwrap();

    assert_eq!(dit.get(id.as_str()).unwrap().unwrap().issue.number, None);
}

#[test]
fn an_empty_body_is_seeded_from_the_issue_template() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();

    // A kind with no template of its own (task) falls back to default.md.
    let mut draft = draft_with("Blank", "");
    draft.kind = IssueKind::Task;
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft).unwrap();
    tx.commit("create").unwrap();
    let path = &dit.get(id.as_str()).unwrap().unwrap().path;
    let body = std::fs::read_to_string(tmp.path().join(path)).unwrap();
    assert!(
        body.contains("## Summary")
            && body.contains("## Acceptance criteria")
            && body.contains("## Do not"),
        "the default template's sections are seeded:
{body}"
    );

    // The issue's own kind seeds the body when no template is named.
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft_with("Crash", "")).unwrap();
    tx.commit("create").unwrap();
    let path = &dit.get(id.as_str()).unwrap().unwrap().path;
    let body = std::fs::read_to_string(tmp.path().join(path)).unwrap();
    assert!(
        body.contains("## Steps to reproduce") && body.contains("## Guard"),
        "the bug template's sections are seeded:
{body}"
    );

    // A named template wins over the kind default.
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx
        .create_issue_from_template(draft_with("Crash", ""), "story")
        .unwrap();
    tx.commit("create").unwrap();
    let path = &dit.get(id.as_str()).unwrap().unwrap().path;
    let body = std::fs::read_to_string(tmp.path().join(path)).unwrap();
    assert!(body.contains("## Model"), "{body}");

    // A name that is not a template is an error, not a silent default.
    let mut tx = dit.transaction("farid").unwrap();
    let err = tx
        .create_issue_from_template(draft_with("X", ""), "nope")
        .unwrap_err();
    assert!(err.to_string().contains("nope"), "{err}");
}

/// A title that needs quoting and holds `"` or `\` used to come back from
/// the index with backslashes added, because the file spelled it with
/// escapes the reader never undoes.
#[test]
fn a_title_with_quotes_and_backslashes_reads_back_exactly() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let title = r#"Login: say "hi" in C:\temp, it's 'quoted'"#;
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft_with(title, "Body.")).unwrap();
    tx.commit("quoted title").unwrap();
    assert_eq!(dit.query("", None).unwrap()[0].issue.title, title);
    dit.reindex(ReindexMode::All).unwrap();
    assert_eq!(dit.query("", None).unwrap()[0].issue.title, title);
}

#[test]
fn a_start_date_is_stored_queried_and_read_back() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    let mut tx = dit.transaction("farid").unwrap();
    let id = tx
        .create_issue(draft("Index rebuild after force push"))
        .unwrap();
    tx.commit("create").unwrap();

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            start: Some("2026-09-20".into()),
            due: Some("2026-09-30".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("schedule it").unwrap();

    // Read path: the index carries it, not just the file.
    let stored = dit.get(id.as_str()).unwrap().unwrap();
    assert_eq!(stored.issue.start.as_deref(), Some("2026-09-20"));
    assert_eq!(stored.issue.due.as_deref(), Some("2026-09-30"));

    // Query path: the field is a real column the index can filter on. DQL
    // date comparisons take relative dates (`start <= +7d`), which the query
    // crate pins against an injected clock; here the point is only that the
    // field reached the index at all.
    assert_eq!(dit.query("start <= +3650d", None).unwrap().len(), 1);

    // History path: scheduling is a change like any other, so the Gantt's
    // drag is auditable rather than silent.
    let events = dit.history(&id, Some("start")).unwrap();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].new_value.as_deref(), Some("2026-09-20"));
    assert_eq!(events[0].author, "farid");

    // The tree is clean: one commit wrote both fields.
    assert!(!dit.status().dirty);
}

#[test]
fn recent_comments_span_issues_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    let mut tx = dit.transaction("farid").unwrap();
    let a = tx.create_issue(draft("Login timeout")).unwrap();
    let b = tx
        .create_issue(draft("Merge driver drops changes"))
        .unwrap();
    tx.commit("create 2 issues").unwrap();

    // Nothing yet: an empty feed, not an error.
    assert!(dit.recent_comments(10).unwrap().is_empty());

    let mut tx = dit.transaction("farid").unwrap();
    tx.comment(&a, "farid", None, "first on a").unwrap();
    tx.commit("comment").unwrap();
    let mut tx = dit.transaction("budi").unwrap();
    tx.comment(&b, "budi", None, "then on b").unwrap();
    tx.commit("comment").unwrap();

    let feed = dit.recent_comments(10).unwrap();
    assert_eq!(feed.len(), 2, "{feed:?}");
    // Newest first, each row naming the issue it belongs to.
    assert_eq!(feed[0].issue_id, b);
    assert_eq!(feed[0].title, "Merge driver drops changes");
    assert_eq!(feed[0].comment.author, "budi");
    assert_eq!(feed[1].issue_id, a);
    assert_eq!(feed[1].comment.body.trim(), "first on a");
    assert_eq!(dit.recent_comments(1).unwrap().len(), 1);
}

#[test]
fn clearing_a_field_removes_it_from_the_file_and_the_index() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Has a due date")).unwrap();
    tx.commit("create").unwrap();

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            due: Some("2026-09-01".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("set due").unwrap();
    let path = tmp.path().join(dit.get(id.as_str()).unwrap().unwrap().path);
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("due: 2026-09-01"));

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            clear: vec![
                dit_model::ClearableField::Due,
                dit_model::ClearableField::Priority,
            ],
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("clear due").unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("due:"), "{text}");
    assert!(!text.contains("priority:"), "{text}");
    let stored = dit.get(id.as_str()).unwrap().unwrap().issue;
    assert_eq!(stored.due, None);
    assert_eq!(stored.priority, None);
    // History records the removal as a change to nothing.
    let events = dit.history(&id, Some("due")).unwrap();
    let last = events.last().unwrap();
    assert_eq!(last.old_value.as_deref(), Some("2026-09-01"));
    assert_eq!(last.new_value, None);
}

#[test]
fn deleting_an_issue_removes_its_files_but_keeps_its_history() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let doomed = tx.create_issue(draft("Doomed")).unwrap();
    let survivor = tx.create_issue(draft("Survivor")).unwrap();
    tx.comment(&doomed, "farid", None, "last words").unwrap();
    tx.commit("create").unwrap();
    let folder = tmp
        .path()
        .join(dit.get(doomed.as_str()).unwrap().unwrap().path)
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(folder.join("comments").is_dir());
    let events_before = dit.history(&doomed, None).unwrap().len();
    assert!(events_before > 0);

    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_issue(&doomed).unwrap();
    let sha = tx.commit("delete doomed").unwrap().expect("one commit");
    let repo = Repo::open(tmp.path()).unwrap();
    assert!(repo.is_clean().unwrap(), "the deletion is committed");
    assert!(repo
        .git(&["log", "-1", "--format=%B", &sha])
        .unwrap()
        .contains("Dit-Author: farid"));

    // Files and folder gone; the other issue untouched.
    assert!(!folder.exists(), "{}", folder.display());
    assert!(dit.get(survivor.as_str()).unwrap().is_some());
    // The index dropped the row and its comments…
    assert!(dit.get(doomed.as_str()).unwrap().is_none());
    assert!(dit.comments(&doomed).unwrap().is_empty());
    assert_eq!(dit.query("", None).unwrap().len(), 1);
    assert!(dit.recent_comments(10).unwrap().is_empty());
    // …but history outlives its subject, and the deletion is itself an event.
    let events = dit.history(&doomed, Some("status")).unwrap();
    assert!(events.len() > 1, "{events:?}");
    assert_eq!(events.last().unwrap().new_value, None, "removed → nothing");

    // Deleting what is not there is NotFound; a full rebuild agrees.
    let mut tx = dit.transaction("farid").unwrap();
    assert!(matches!(
        tx.delete_issue(&doomed),
        Err(DitError::NotFound(_))
    ));
    drop(tx);
    dit.reindex(ReindexMode::All).unwrap();
    assert!(dit.get(doomed.as_str()).unwrap().is_none());
    assert_eq!(dit.query("", None).unwrap().len(), 1);
}

#[test]
fn resolve_rejects_duplicate_numbers_naming_both_candidates() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let a = issue_with(
        &mut dit,
        "First holder of 285",
        dit_core::FieldPatch {
            number: Some(285),
            ..Default::default()
        },
    );
    let b = issue_with(
        &mut dit,
        "Second holder of 285",
        dit_core::FieldPatch {
            number: Some(285),
            ..Default::default()
        },
    );
    let err = dit.resolve("#285").unwrap_err();
    match err {
        DitError::Ambiguous { listing, .. } => {
            assert!(listing.contains(a.as_str()), "{listing}");
            assert!(listing.contains(b.as_str()), "{listing}");
            assert!(listing.contains("Second holder"), "{listing}");
        }
        other => panic!("expected Ambiguous, got {other:?}"),
    }
    // The short ref stays unambiguous and resolves exactly.
    assert_eq!(dit.resolve(a.short_ref().as_str()).unwrap(), a);
    assert_eq!(dit.resolve(b.as_str()).unwrap(), b);
    assert!(matches!(dit.resolve("#99"), Err(DitError::NotFound(_))));
}

#[test]
fn status_writes_validate_membership_unless_forced() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Charset was not enough", Default::default());

    let mut tx = dit.transaction("farid").unwrap();
    let err = tx
        .set_fields(
            &id,
            dit_core::FieldPatch {
                status: Some("doing".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
    drop(tx);
    assert!(err.to_string().contains("`doing` is not one of"), "{err}");
    assert!(err.to_string().contains("backlog"), "{err}");

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields_opts(
        &id,
        dit_core::FieldPatch {
            status: Some("doing".into()),
            ..Default::default()
        },
        true,
    )
    .unwrap();
    tx.commit("forced write").unwrap();
    assert_eq!(dit.get(id.as_str()).unwrap().unwrap().issue.status, "doing");
}

/// Fixture `apostrophe_in_a_title`: an issue titled "Work plan's away lane"
/// was committed, then skipped by the indexer without a word, and no command
/// could find it. The frontmatter reader took the apostrophe for an opening
/// quote that never closed. A title is prose; people write apostrophes.
#[test]
fn an_issue_titled_with_an_apostrophe_is_indexed_and_found() {
    let dir = tempfile::tempdir().unwrap();
    let mut dit = workspace(dir.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx
        .create_issue(draft("Work plan's away lane showed no leave"))
        .unwrap();
    tx.commit("create 1 issue").unwrap();
    let report = dit.reindex(ReindexMode::All).unwrap();
    assert_eq!(report.skipped, 0, "{report:?}");
    assert_eq!(dit.resolve("#1").unwrap(), id);
    let found = dit.query("", None).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].issue.title,
        "Work plan's away lane showed no leave"
    );
}

#[test]
fn a_count_says_how_many_match_and_a_page_says_which() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    for n in 0..5 {
        tx.create_issue(draft(&format!("Issue {n}"))).unwrap();
    }
    tx.commit("five").unwrap();

    assert_eq!(dit.count("", None).unwrap(), 5);
    assert_eq!(
        dit.count("LIMIT 2", None).unwrap(),
        5,
        "a count is of matches"
    );
    assert_eq!(dit.query("LIMIT 2", None).unwrap().len(), 2);

    let first = dit.query_page("", None, 0, 2).unwrap();
    let rest = dit.query_page("", None, 2, 10).unwrap();
    assert_eq!((first.total, first.issues.len()), (5, 2));
    assert_eq!((rest.total, rest.issues.len()), (5, 3));
    let whole: Vec<_> = dit
        .query("", None)
        .unwrap()
        .into_iter()
        .map(|h| h.issue.id)
        .collect();
    let paged: Vec<_> = first
        .issues
        .iter()
        .chain(&rest.issues)
        .map(|h| h.issue.id)
        .collect();
    assert_eq!(paged, whole, "pages laid end to end are the listing");

    // A query's own LIMIT caps the set the pages are cut from.
    let capped = dit.query_page("LIMIT 3", None, 2, 10).unwrap();
    assert_eq!((capped.total, capped.issues.len()), (3, 1));
}
