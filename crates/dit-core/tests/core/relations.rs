//! Issue relations (ADR 0033): both directions of every relation as one read,
//! the neighbourhood around an issue, and the dependency graph's paths and hubs.

use dit_core::{Dit, FieldPatch, IssueId, LinkSource, RelationKind};

use crate::{draft, issue_with, workspace, write_doc};

fn short(id: &IssueId) -> String {
    id.short_ref().as_str().to_owned()
}

fn plain(dit: &mut Dit, title: &str) -> IssueId {
    issue_with(dit, title, FieldPatch::default())
}

fn titles(briefs: &[dit_core::IssueBrief]) -> Vec<&str> {
    briefs.iter().map(|b| b.title.as_str()).collect()
}

#[test]
fn relations_name_every_kind_in_both_directions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let epic = plain(&mut dit, "Login epic");
    let blocker = plain(&mut dit, "Session API");
    let subject = issue_with(
        &mut dit,
        "Login page",
        FieldPatch {
            epic: Some(epic),
            blocked_by: Some(vec![blocker]),
            flows: Some(vec!["login".into()]),
            ..FieldPatch::default()
        },
    );
    let waiting = issue_with(
        &mut dit,
        "Login tests",
        FieldPatch {
            blocked_by: Some(vec![subject]),
            ..FieldPatch::default()
        },
    );
    let fed = issue_with(
        &mut dit,
        "Login metrics",
        FieldPatch {
            fed_by: Some(vec![subject]),
            ..FieldPatch::default()
        },
    );
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_body(
        &subject,
        &format!("Calls [[{}]] for the token.", short(&blocker)),
    )
    .unwrap();
    tx.comment(
        &waiting,
        "farid",
        None,
        &format!("Waiting on [[{}]].", short(&subject)),
    )
    .unwrap();
    tx.commit("talk about it").unwrap();
    write_doc(
        &mut dit,
        "docs/guides/login.md",
        &format!("# Login\n\nThe page is [[{}]].\n", short(&subject)),
    );

    let r = dit.relations(&subject).unwrap();
    assert_eq!(
        r.epic.as_ref().map(|e| e.title.as_str()),
        Some("Login epic")
    );
    assert_eq!(titles(&r.blocked_by), ["Session API"]);
    assert_eq!(titles(&r.blocks), ["Login tests"]);
    assert!(r.fed_by.is_empty());
    assert_eq!(titles(&r.feeds), ["Login metrics"]);
    assert_eq!(r.flows, ["login"]);

    assert_eq!(r.links_out.len(), 1);
    assert_eq!(r.links_out[0].from, LinkSource::Issue);
    assert_eq!(
        r.links_out[0].issue.as_ref().map(|i| i.id),
        Some(blocker),
        "a short-ref link resolves to its issue"
    );

    let mut into: Vec<(LinkSource, Option<IssueId>, Option<&str>)> = r
        .links_in
        .iter()
        .map(|l| (l.from, l.issue.as_ref().map(|i| i.id), l.page.as_deref()))
        .collect();
    into.sort_by_key(|(from, ..)| *from);
    assert_eq!(
        into,
        [
            (LinkSource::Comment, Some(waiting), None),
            (LinkSource::Doc, None, Some("docs/guides/login.md")),
        ]
    );

    let e = dit.relations(&epic).unwrap();
    assert_eq!(titles(&e.children), ["Login page"]);
    let f = dit.relations(&fed).unwrap();
    assert_eq!(titles(&f.fed_by), ["Login page"]);
}

#[test]
fn a_blocker_the_index_does_not_know_is_named_as_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let missing = IssueId::parse("01K3MB00000000000000000009").unwrap();
    let subject = issue_with(
        &mut dit,
        "Waits on nothing real",
        FieldPatch {
            blocked_by: Some(vec![missing]),
            ..FieldPatch::default()
        },
    );
    let r = dit.relations(&subject).unwrap();
    assert_eq!(r.blocked_by.len(), 1);
    assert!(r.blocked_by[0].gone);
    assert_eq!(r.blocked_by[0].id, missing);
}

#[test]
fn a_dependency_path_follows_blocked_by_in_either_direction() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let c = plain(&mut dit, "C");
    let b = issue_with(
        &mut dit,
        "B",
        FieldPatch {
            blocked_by: Some(vec![c]),
            ..FieldPatch::default()
        },
    );
    let a = issue_with(
        &mut dit,
        "A",
        FieldPatch {
            blocked_by: Some(vec![b]),
            ..FieldPatch::default()
        },
    );
    let lone = plain(&mut dit, "Lone");

    let forward = dit.dependency_path(&a, &c).unwrap().expect("A waits on C");
    assert_eq!(
        forward
            .iter()
            .map(|h| h.issue.title.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "C"]
    );
    assert!(forward[0].kind.is_none());
    assert!(
        forward[1..].iter().all(|h| h.waits_on),
        "A waits on B, B on C"
    );

    let back = dit
        .dependency_path(&c, &a)
        .unwrap()
        .expect("the same chain");
    assert_eq!(
        back.iter()
            .map(|h| h.issue.title.as_str())
            .collect::<Vec<_>>(),
        ["C", "B", "A"]
    );
    assert!(
        back[1..].iter().all(|h| !h.waits_on),
        "C is waited on by B, B by A"
    );

    assert!(dit.dependency_path(&a, &lone).unwrap().is_none());
    let to_self = dit.dependency_path(&a, &a).unwrap().expect("a path of one");
    assert_eq!(to_self.len(), 1);
}

#[test]
fn hubs_rank_by_the_open_work_waiting_through_blocked_by() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let root = plain(&mut dit, "Root");
    let mid = issue_with(
        &mut dit,
        "Mid",
        FieldPatch {
            blocked_by: Some(vec![root]),
            ..FieldPatch::default()
        },
    );
    issue_with(
        &mut dit,
        "Leaf",
        FieldPatch {
            blocked_by: Some(vec![mid]),
            ..FieldPatch::default()
        },
    );
    let finished = issue_with(
        &mut dit,
        "Finished",
        FieldPatch {
            blocked_by: Some(vec![root]),
            status: Some("done".into()),
            ..FieldPatch::default()
        },
    );
    issue_with(
        &mut dit,
        "Fed",
        FieldPatch {
            fed_by: Some(vec![root]),
            ..FieldPatch::default()
        },
    );

    let hubs = dit.dependency_hubs(10).unwrap();
    let ranked: Vec<(&str, usize, usize, usize)> = hubs
        .iter()
        .map(|h| (h.issue.title.as_str(), h.waiting, h.direct, h.feeds))
        .collect();
    // Root: Mid and Leaf wait on it (Finished is done, so it waits on
    // nothing); one of them directly; it feeds one issue, beside the rank.
    assert_eq!(ranked, [("Root", 2, 1, 1), ("Mid", 1, 1, 0)]);
    assert!(hubs.iter().all(|h| h.issue.id != finished));
}

#[test]
fn the_neighbourhood_grows_one_hop_at_a_time() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let far = plain(&mut dit, "Far");
    let near = issue_with(
        &mut dit,
        "Near",
        FieldPatch {
            blocked_by: Some(vec![far]),
            ..FieldPatch::default()
        },
    );
    let center = issue_with(
        &mut dit,
        "Center",
        FieldPatch {
            blocked_by: Some(vec![near]),
            ..FieldPatch::default()
        },
    );
    let mut tx = dit.transaction("farid").unwrap();
    let linker = tx.create_issue(draft("Linker")).unwrap();
    tx.set_body(&linker, &format!("See [[{}]].", short(&center)))
        .unwrap();
    tx.commit("linker").unwrap();

    let one = dit.related(&center, 1).unwrap();
    let mut names: Vec<&str> = one.nodes.iter().map(|n| n.title.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Center", "Linker", "Near"]);
    assert!(one
        .edges
        .iter()
        .any(|e| e.from == center && e.to == near && e.kind == RelationKind::BlockedBy));
    assert!(one
        .edges
        .iter()
        .any(|e| e.from == linker && e.to == center && e.kind == RelationKind::Link));

    let two = dit.related(&center, 2).unwrap();
    assert!(two.nodes.iter().any(|n| n.title == "Far"));
}

#[test]
fn a_page_s_links_follow_the_page_through_deletes_and_rebuilds() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let subject = plain(&mut dit, "Subject");
    write_doc(
        &mut dit,
        "docs/notes/a.md",
        &format!("# A\n\nAbout [[{}]].\n", short(&subject)),
    );
    let pages = |dit: &Dit| -> Vec<String> {
        dit.relations(&subject)
            .unwrap()
            .links_in
            .into_iter()
            .filter_map(|l| l.page)
            .collect()
    };
    assert_eq!(pages(&dit), ["docs/notes/a.md"]);

    dit.reindex(dit_core::ReindexMode::All).unwrap();
    assert_eq!(
        pages(&dit),
        ["docs/notes/a.md"],
        "a rebuild reads pages again"
    );

    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_doc("docs/notes/a.md").unwrap();
    tx.commit("drop the page").unwrap();
    assert!(pages(&dit).is_empty(), "a deleted page links to nothing");
}
