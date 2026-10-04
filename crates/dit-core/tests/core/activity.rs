//! Activity and time travel over `field_events`.

use dit_model::FieldPatch;

use crate::{draft, workspace};

#[test]
fn the_activity_feed_and_time_travel_read_the_whole_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    let mut tx = dit.transaction("farid").unwrap();
    let first = tx.create_issue(draft("Login timeout")).unwrap();
    tx.commit("create the first issue").unwrap();
    // The board as it stood right after the first issue was created.
    let after_first = dit.activity(None, 10).unwrap()[0].seq;

    let mut tx = dit.transaction("budi").unwrap();
    let second = tx
        .create_issue(draft("Merge driver drops changes"))
        .unwrap();
    tx.commit("create the second issue").unwrap();

    let mut tx = dit.transaction("budi").unwrap();
    tx.set_fields(
        &first,
        FieldPatch {
            status: Some("done".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("finish the first issue").unwrap();

    // The feed spans issues, newest first, and pages by cursor.
    let page = dit.activity(None, 2).unwrap();
    assert_eq!(page.len(), 2);
    assert!(page[0].seq > page[1].seq, "newest first");
    let next = dit.activity(Some(page[1].seq), 50).unwrap();
    assert!(
        next.iter().all(|e| e.seq < page[1].seq),
        "the cursor never repeats a row"
    );
    let ids: std::collections::HashSet<_> = dit
        .activity(None, 100)
        .unwrap()
        .into_iter()
        .map(|e| e.issue_id)
        .collect();
    assert!(ids.contains(first.as_str()) && ids.contains(second.as_str()));

    // Now: two issues, one of them finished.
    let now = dit.activity_summary(None, 365).unwrap();
    assert_eq!(now.now.done, 1);
    assert_eq!(now.now.todo, 1);
    assert_eq!(now.seq, now.max_seq, "no cutoff means the end of history");

    // Then: only the first issue existed, and it was not done yet.
    let then = dit.activity_summary(Some(after_first), 365).unwrap();
    assert_eq!(then.at_cutoff.todo, 1);
    assert_eq!(then.at_cutoff.done, 0);
    assert_eq!(then.now.done, 1, "now is always now, whatever the cutoff");
    assert_eq!(then.since.created, 1, "the second issue was born after");
    assert_eq!(then.since.finished, 1);
    assert!(then.since.touched >= 2);

    // The histogram covers the days work actually happened on.
    assert!(!now.days.is_empty());
    assert_eq!(
        now.days.iter().map(|d| d.count).sum::<usize>(),
        dit.activity(None, 500).unwrap().len()
    );

    // A cutoff past the end is clamped rather than inventing a future.
    let clamped = dit.activity_summary(Some(9_999), 365).unwrap();
    assert_eq!(clamped.seq, clamped.max_seq);
}
