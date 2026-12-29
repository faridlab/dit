//! A save commits what it wrote and nothing else: whatever git's staging area
//! holds, the commit differs from the one before it only in the save's paths.

use std::path::{Path, PathBuf};

use dit_core::{AgentDocOptions, DiagnosticLevel, Dit, DitError};
use dit_model::{FieldPatch, IssueId, Numbering};
use dit_vcs::Repo;

use crate::{draft_with, workspace};

const PLAN: &str = "docs/plan.md";
const NOTES: &str = "docs/notes.md";

/// A workspace with an issue and two pages, all committed.
fn seeded(path: &Path) -> (Dit, Repo, IssueId) {
    std::fs::create_dir_all(path).unwrap();
    let mut dit = workspace(path);
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft_with("First", "Body.")).unwrap();
    tx.write_doc(PLAN, "# Plan\n\nold\n").unwrap();
    tx.write_doc(NOTES, "# Notes\n\nold\n").unwrap();
    tx.commit("seed").unwrap();
    (dit, Repo::open(path).unwrap(), id)
}

fn save(dit: &mut Dit, path: &str, text: &str) -> Result<Option<String>, DitError> {
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc(path, text)?;
    tx.commit(&format!("save {path}"))
}

/// The paths HEAD changed.
fn changed(repo: &Repo) -> Vec<String> {
    let mut paths = repo.changed_paths("HEAD~1", "HEAD").unwrap();
    paths.sort();
    paths
}

fn at_head(repo: &Repo, path: &str) -> String {
    repo.show_text(&format!("HEAD:{path}")).unwrap_or_default()
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// Move the branch with a commit made in a second worktree of it: a new text
/// for the plan, and a page of its own.
fn commit_in_a_second_worktree(repo: &Repo, tmp: &Path) {
    let other = tmp.join("second");
    let other_arg = other.display().to_string();
    repo.git(&["worktree", "add", "--force", "-q", &other_arg, "main"])
        .unwrap();
    let second = Repo::open(&other).unwrap();
    write(&other, PLAN, "# Plan\n\nnew\n");
    write(&other, "docs/theirs.md", "# Theirs\n");
    second.add(".").unwrap();
    second.commit("from the second worktree").unwrap().unwrap();
}

fn assert_theirs_survived(repo: &Repo) {
    assert_eq!(at_head(repo, PLAN), "# Plan\n\nnew");
    assert_eq!(at_head(repo, "docs/theirs.md"), "# Theirs");
}

#[test]
fn a_save_keeps_a_commit_made_in_a_second_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, repo, id) = seeded(&tmp.path().join("w"));
    commit_in_a_second_worktree(&repo, tmp.path());

    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec![NOTES]);
    assert_theirs_survived(&repo);

    let mut tx = dit.transaction("farid").unwrap();
    tx.comment(&id, "farid", None, "hello").unwrap();
    tx.commit("comment").unwrap().unwrap();
    assert_eq!(changed(&repo).len(), 1);
    assert_theirs_survived(&repo);
}

#[test]
fn a_save_keeps_a_commit_pushed_into_this_clone() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    repo.git(&["config", "receive.denyCurrentBranch", "ignore"])
        .unwrap();
    let dev = Repo::clone(&root, &tmp.path().join("dev")).unwrap();
    dev.set_identity("Dev", "dev@test.local").unwrap();
    write(dev.root(), PLAN, "# Plan\n\nnew\n");
    write(dev.root(), "docs/theirs.md", "# Theirs\n");
    dev.add(".").unwrap();
    dev.commit("pushed").unwrap().unwrap();
    dev.push("origin", "main").unwrap();

    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec![NOTES]);
    assert_theirs_survived(&repo);
}

/// git moves the branch before it puts its new index in place. Killed in
/// between and its lock removed, the files are new and the index is old.
fn kill_git_after_it_moved_the_branch(root: &Path, repo: &Repo) {
    let index = root.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    write(root, PLAN, "# Plan\n\nnew\n");
    write(root, "docs/theirs.md", "# Theirs\n");
    repo.add(".").unwrap();
    repo.commit("killed at the end").unwrap().unwrap();
    std::fs::write(&index, before).unwrap();
}

#[test]
fn a_save_keeps_the_commit_of_a_git_killed_after_it_moved_the_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    kill_git_after_it_moved_the_branch(&root, &repo);

    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec![NOTES]);
    assert_theirs_survived(&repo);

    // The file on disk is the committed one, so only the index is behind: a
    // save of that very file has nothing to undo, and neither has its removal.
    save(&mut dit, PLAN, "# Plan\n\nnewer\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec![PLAN]);
    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_doc("docs/theirs.md").unwrap();
    tx.commit("delete").unwrap().unwrap();
    assert_eq!(changed(&repo), vec!["docs/theirs.md"]);
    assert!(repo.is_clean().unwrap());
}

/// The sentence a refused save gives, after checking that it changed nothing.
fn refusal(repo: &Repo, attempt: impl FnOnce() -> Result<(), DitError>) -> String {
    let state = || {
        (
            repo.head().unwrap(),
            repo.git(&["status", "--porcelain"]).unwrap(),
            repo.git(&["diff"]).unwrap(),
        )
    };
    let before = state();
    let refused = attempt().unwrap_err();
    assert_eq!(state(), before, "a refused save changes nothing");
    let DitError::Refuse(why) = refused else {
        panic!("not a refusal: {refused}");
    };
    why
}

#[test]
fn a_file_older_than_the_last_commit_is_not_saved_over_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    commit_in_a_second_worktree(&repo, tmp.path());

    let why = refusal(&repo, || save(&mut dit, PLAN, "# Plan\n\nmine\n").map(drop));
    assert!(why.contains("nothing was saved"), "{why}");
    assert!(why.contains("git restore"), "{why}");
    assert!(why.contains(PLAN), "{why}");
    // Not on disk here, but in the last commit.
    refusal(&repo, || {
        save(&mut dit, "docs/theirs.md", "# Mine\n").map(drop)
    });
    refusal(&repo, || {
        let mut tx = dit.transaction("farid").unwrap();
        tx.delete_doc(PLAN)?;
        tx.commit("delete").map(drop)
    });
    refusal(&repo, || {
        let mut tx = dit.transaction("farid").unwrap();
        tx.move_doc(PLAN, "docs/moved.md")?;
        tx.commit("move").map(drop)
    });

    // An edit by hand on top of the old text does not hide that it is old.
    write(&root, PLAN, "# Plan\n\nold, edited\n");
    refusal(&repo, || save(&mut dit, PLAN, "# Plan\n\nmine\n").map(drop));

    // What the message says to do helps.
    repo.git(&[
        "restore",
        "--source=HEAD",
        "--staged",
        "--worktree",
        "--",
        PLAN,
    ])
    .unwrap();
    save(&mut dit, PLAN, "# Plan\n\nnew and mine\n")
        .unwrap()
        .unwrap();
    assert_eq!(changed(&repo), vec![PLAN]);
}

#[test]
fn resetting_the_index_does_not_hide_that_a_file_is_old() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    commit_in_a_second_worktree(&repo, tmp.path());
    repo.git(&["reset", "-q"]).unwrap();

    refusal(&repo, || save(&mut dit, PLAN, "# Plan\n\nmine\n").map(drop));
}

#[test]
fn a_page_the_last_commit_deleted_is_not_brought_back_by_editing_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    let other = tmp.path().join("second");
    let other_arg = other.display().to_string();
    repo.git(&["worktree", "add", "--force", "-q", &other_arg, "main"])
        .unwrap();
    let second = Repo::open(&other).unwrap();
    second.git(&["rm", "-q", PLAN]).unwrap();
    second.commit("delete the plan").unwrap().unwrap();

    refusal(&repo, || save(&mut dit, PLAN, "# Plan\n\nmine\n").map(drop));
    // The same with the index brought up to date: the file is then untracked.
    repo.git(&["reset", "-q"]).unwrap();
    refusal(&repo, || save(&mut dit, PLAN, "# Plan\n\nmine\n").map(drop));
}

#[test]
fn an_edit_by_hand_is_saved_with_the_file_it_is_in() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, id) = seeded(&root);
    let body = repo
        .ls_tree("issues")
        .unwrap()
        .into_iter()
        .map(|(path, _)| path)
        .find(|path| path.ends_with("README.md"))
        .unwrap();
    let edited = at_head(&repo, &body).replace("Body.", "Body, by hand.");
    write(&root, &body, &format!("{edited}\n"));

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            status: Some("in_progress".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("status").unwrap().unwrap();
    let text = at_head(&repo, &body);
    assert!(
        text.contains("by hand") && text.contains("in_progress"),
        "{text}"
    );
}

#[test]
fn what_a_person_staged_stays_staged_and_out_of_the_save() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, "code.rs", "fn main() {}\n");
    write(&root, PLAN, "# Plan\n\nstaged by hand\n");
    repo.add(".").unwrap();
    let staged = || {
        repo.git(&["diff", "--cached", "--name-only"])
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec![NOTES]);
    assert_eq!(staged(), vec!["code.rs", PLAN]);

    // A save that changes nothing is still not an error beside them.
    assert!(save(&mut dit, NOTES, "# Notes\n\nmine\n")
        .unwrap()
        .is_none());

    // Every other write that commits.
    dit.set_numbering(Numbering::OnMerge, "farid").unwrap();
    assert_eq!(changed(&repo), vec![".dit/config.yaml"]);
    assert!(dit.build_docs_index().unwrap());
    assert_eq!(changed(&repo), vec!["issues/README.md"]);
    dit.init_workflow(&[]).unwrap();
    assert!(changed(&repo).iter().all(|p| p.starts_with(".dit/")));
    dit.write_agent_docs(&AgentDocOptions::default()).unwrap();
    assert!(!changed(&repo).contains(&"code.rs".to_owned()));
    assert_eq!(staged(), vec!["code.rs", PLAN]);
}

#[test]
fn a_settings_change_leaves_other_edits_beside_it_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, ".dit/templates/mine.md", "half written\n");

    dit.set_numbering(Numbering::OnMerge, "farid").unwrap();
    assert_eq!(changed(&repo), vec![".dit/config.yaml"]);
}

#[test]
fn an_old_settings_file_is_not_saved_over_the_last_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    dit.set_numbering(Numbering::OnMerge, "farid").unwrap();
    let old = std::fs::read(root.join(".dit/config.yaml")).unwrap();
    dit.set_numbering(Numbering::Local, "farid").unwrap();
    std::fs::write(root.join(".dit/config.yaml"), old).unwrap();

    refusal(&repo, || dit.set_numbering(Numbering::OnMerge, "farid"));
}

#[test]
fn a_settings_change_keeps_what_another_process_changed_in_the_same_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    let text = "schema_version: 1\nrepos:\n  - name: api\n    remote: ../api\n";
    write(&root, ".dit/config.yaml", text);
    repo.add(".dit/config.yaml").unwrap();
    repo.commit("link the api").unwrap().unwrap();

    // `dit` read the settings before that commit.
    dit.set_numbering(Numbering::OnMerge, "farid").unwrap();
    let text = at_head(&repo, ".dit/config.yaml");
    assert!(
        text.contains("name: api") && text.contains("on-merge"),
        "{text}"
    );
}

#[test]
fn a_delete_and_a_move_commit_only_their_own_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, id) = seeded(&root);
    write(&root, "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();

    let mut tx = dit.transaction("farid").unwrap();
    tx.move_doc(PLAN, "docs/roadmap.md").unwrap();
    tx.commit("move").unwrap().unwrap();
    // Listed under its new name: git still sees a rename, history follows.
    assert_eq!(
        repo.name_status("HEAD~1", "HEAD", &["."]).unwrap(),
        vec![('R', "docs/roadmap.md".to_owned())]
    );

    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_issue(&id).unwrap();
    tx.commit("delete").unwrap().unwrap();
    let deleted = repo.name_status("HEAD~1", "HEAD", &["."]).unwrap();
    assert!(deleted.len() == 1 && deleted[0].0 == 'D', "{deleted:?}");

    assert_eq!(
        repo.git(&["status", "--porcelain"]).unwrap(),
        "A  code.rs",
        "only the staged file is left"
    );
}

#[test]
fn a_page_that_was_only_staged_can_be_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, "docs/draft.md", "# Draft\n");
    repo.add("docs/draft.md").unwrap();
    let head = repo.head().unwrap();

    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_doc("docs/draft.md").unwrap();
    assert_eq!(tx.commit("delete").unwrap(), None);
    assert_eq!(repo.head().unwrap(), head);
    assert!(repo.is_clean().unwrap());
}

#[test]
fn the_first_commit_holds_only_the_save() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::init(tmp.path()).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    write(tmp.path(), ".gitignore", ".dit-cache/\n");
    repo.add(".gitignore").unwrap();
    let mut dit = Dit::open(tmp.path()).unwrap();

    save(&mut dit, PLAN, "# Plan\n").unwrap().unwrap();
    let files: Vec<String> = repo
        .ls_tree(".")
        .unwrap()
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    assert_eq!(files, vec![PLAN]);
    assert_eq!(
        repo.git(&["status", "--porcelain"]).unwrap(),
        "A  .gitignore"
    );
}

#[test]
fn starting_a_workspace_in_a_project_commits_only_its_own_files() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::init(tmp.path()).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    write(tmp.path(), "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();
    repo.commit("code").unwrap().unwrap();
    write(tmp.path(), "code.rs", "fn main() { todo!() }\n");
    repo.add("code.rs").unwrap();

    Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();
    let files = changed(&repo);
    assert!(!files.contains(&"code.rs".to_owned()), "{files:?}");
    for file in [".gitignore", ".gitattributes", "README.md"] {
        assert!(files.contains(&file.to_owned()), "{files:?}");
    }
    assert!(files.contains(&".dit/config.yaml".to_owned()), "{files:?}");
    assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), "M  code.rs");
}

/// `main` and a branch `side`, each with a commit of its own.
fn diverged(root: &Path) -> (Dit, Repo) {
    let (dit, repo, _) = seeded(root);
    repo.git(&["switch", "-q", "-c", "side"]).unwrap();
    write(root, "side.txt", "side\n");
    repo.add("side.txt").unwrap();
    repo.commit("side").unwrap().unwrap();
    repo.git(&["switch", "-q", "main"]).unwrap();
    write(root, "main.txt", "main\n");
    repo.add("main.txt").unwrap();
    repo.commit("main").unwrap().unwrap();
    (dit, repo)
}

#[test]
fn a_save_is_refused_while_a_merge_waits_to_be_finished() {
    let tmp = tempfile::tempdir().unwrap();
    let root: PathBuf = tmp.path().join("w");
    let (mut dit, repo) = diverged(&root);
    repo.git(&["merge", "-q", "--no-commit", "--no-ff", "side"])
        .unwrap();

    let why = refusal(&repo, || dit.transaction("farid").map(drop));
    assert!(why.contains("merge"), "{why}");
    refusal(&repo, || dit.build_docs_index().map(drop));

    // Finished with git, the merge has both parents and saving works again.
    repo.git(&["commit", "-q", "--no-edit"]).unwrap();
    assert!(repo.resolve("HEAD^2").is_ok());
    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec![NOTES]);
}

#[test]
fn a_save_is_refused_while_a_cherry_pick_or_revert_waits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo) = diverged(&root);
    repo.git(&["revert", "--no-commit", "HEAD"]).unwrap();
    refusal(&repo, || dit.transaction("farid").map(drop));
    repo.git(&["revert", "--abort"]).unwrap();

    write(&root, "side.txt", "in the way\n");
    repo.add("side.txt").unwrap();
    repo.commit("in the way").unwrap().unwrap();
    assert!(repo.git(&["cherry-pick", "side"]).is_err(), "it collides");
    refusal(&repo, || dit.transaction("farid").map(drop));
    repo.git(&["cherry-pick", "--abort"]).unwrap();
    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
}

#[test]
fn a_hook_that_refuses_leaves_the_files_and_the_staging_area_as_they_were() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();
    let hook = root.join(".git/hooks/pre-commit");
    dit_store::atomic::write_executable(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    let before = repo.git(&["status", "--porcelain"]).unwrap();

    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc(NOTES, "# Notes\n\nmine\n").unwrap();
    tx.write_doc("docs/new.md", "# New\n").unwrap();
    tx.delete_doc(PLAN).unwrap();
    assert!(tx.commit("refused").is_err());
    assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), before);
}

#[test]
fn doctor_names_files_that_are_older_than_the_last_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    let finding = |dit: &Dit| dit.doctor().into_iter().find(|d| d.code == "old-files");
    write(&root, "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();
    assert_eq!(finding(&dit), None, "a staged change is not an old file");

    commit_in_a_second_worktree(&repo, tmp.path());
    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    let found = finding(&dit).unwrap();
    assert_eq!(found.level, DiagnosticLevel::Warn);
    assert!(found.message.contains(PLAN), "{}", found.message);
    assert!(
        found.message.contains("docs/theirs.md"),
        "{}",
        found.message
    );
    assert!(!found.message.contains("code.rs"), "{}", found.message);
}

#[cfg(unix)]
fn hook(repo: &Repo, name: &str, script: &str) {
    let file = repo.root().join(".git/hooks").join(name);
    dit_store::atomic::write_executable(&file, &format!("#!/bin/sh\n{script}\n")).unwrap();
}

fn status(repo: &Repo) -> String {
    repo.git(&["status", "--porcelain"]).unwrap()
}

#[cfg(unix)]
#[test]
fn a_file_a_hook_stages_is_committed_and_stays_committed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();
    hook(
        &repo,
        "pre-commit",
        "date +%s%N$$ > generated.txt && git add generated.txt",
    );

    for text in ["# Notes\n\none\n", "# Notes\n\ntwo\n"] {
        save(&mut dit, NOTES, text).unwrap().unwrap();
        assert_eq!(changed(&repo), vec![NOTES, "generated.txt"]);
        assert_eq!(status(&repo), "A  code.rs");
    }
    // What a person commits next keeps it.
    repo.commit("code").unwrap().unwrap();
    assert!(!at_head(&repo, "generated.txt").is_empty());
    assert!(repo.is_clean().unwrap());
}

#[cfg(unix)]
#[test]
fn a_hook_that_formats_the_saved_file_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, repo, _) = seeded(&tmp.path().join("w"));
    hook(
        &repo,
        "pre-commit",
        "echo formatted >> docs/notes.md && git add docs/notes.md",
    );
    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert!(at_head(&repo, NOTES).ends_with("formatted"));
    assert!(repo.is_clean().unwrap(), "{}", status(&repo));
}

#[cfg(unix)]
#[test]
fn a_refused_save_keeps_what_was_staged_of_the_same_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, NOTES, "# Notes\n\nstaged by hand\n");
    repo.add(NOTES).unwrap();
    hook(&repo, "pre-commit", "exit 1");
    assert!(save(&mut dit, NOTES, "# Notes\n\nmine\n").is_err());
    assert_eq!(status(&repo), format!("M  {NOTES}"));
}

#[test]
fn a_save_whose_branch_moved_meanwhile_is_refused_and_undoes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc(NOTES, "# Notes\n\nmine\n").unwrap();
    write(&root, PLAN, "# Plan\n\nnew\n");
    repo.add(PLAN).unwrap();
    let theirs = repo.commit("meanwhile").unwrap().unwrap();

    let refused = tx.commit("save").unwrap_err();
    assert!(matches!(refused, DitError::Refuse(_)), "{refused}");
    assert_eq!(repo.head().unwrap(), theirs);
    assert!(repo.is_clean().unwrap(), "{}", status(&repo));
}

#[test]
fn a_save_waits_for_nobody_who_holds_the_staging_area() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    let lock = root.join(".git/index.lock");
    std::fs::write(&lock, "somebody commits").unwrap();
    let why = refusal(&repo, || {
        save(&mut dit, NOTES, "# Notes\n\nmine\n").map(drop)
    });
    assert!(why.contains("index.lock"), "{why}");
    std::fs::remove_file(&lock).unwrap();
    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
}

/// The other process of the tests below. Does nothing in an ordinary run.
#[test]
fn save_until_killed() {
    if let Some(dir) = std::env::var_os("DIT_TEST_SAVE_UNTIL_KILLED") {
        let mut dit = Dit::open(dir.as_ref()).unwrap();
        let mut tx = dit.transaction("farid").unwrap();
        tx.write_doc(NOTES, "# Notes\n\nfrom the killed save\n")
            .unwrap();
        tx.delete_doc("docs/gone.md").unwrap();
        let _ = tx.commit("the killed save");
    }
}

/// Kill a save, and every git it runs, while it waits in the hook `name`.
/// The clone also has a staged file and an edit that are nobody's but the
/// person's.
#[cfg(unix)]
fn kill_a_save_in(name: &str, root: &Path, repo: &Repo) {
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};
    write(root, "docs/gone.md", "# Gone\n");
    repo.add("docs/gone.md").unwrap();
    repo.commit("a page to delete").unwrap().unwrap();
    write(root, "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();
    write(root, PLAN, "# Plan\n\nby hand\n");
    let reached = root.join(".git/reached");
    hook(
        repo,
        name,
        &format!("touch '{}'\nsleep 60", reached.display()),
    );
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "saves::save_until_killed"])
        .env("DIT_TEST_SAVE_UNTIL_KILLED", root)
        .stdout(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !reached.exists() {
        assert!(Instant::now() < deadline, "the hook never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
    let killed = std::process::Command::new("kill")
        .args(["-9", "--", &format!("-{}", child.id())])
        .status()
        .unwrap();
    assert!(killed.success());
    child.wait().unwrap();
    std::fs::remove_file(root.join(".git/hooks").join(name)).unwrap();
    assert!(!root.join(".git/index.lock").exists(), "git kept its lock");
}

#[cfg(unix)]
#[test]
fn a_save_killed_before_its_commit_leaves_its_files_to_a_person() {
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, mut pc) = crate::two_machines(tmp.path());
    let root = tmp.path().join("pc");
    save(&mut pc, NOTES, "# Notes\n\nold\n").unwrap().unwrap();
    pc.sync(Default::default()).unwrap();
    let mac = Repo::open(&tmp.path().join("mac")).unwrap();
    mac.git(&["pull", "-q", "origin", "main"]).unwrap();
    write(mac.root(), "theirs.md", "theirs\n");
    mac.add("theirs.md").unwrap();
    mac.commit("theirs").unwrap().unwrap();
    mac.push("origin", "main").unwrap();
    let repo = Repo::open(&root).unwrap();
    kill_a_save_in("pre-commit", &root, &repo);
    std::fs::remove_file(root.join(PLAN)).unwrap();

    // Nobody finishes it, and the next save does not take it in.
    save(&mut pc, "docs/mine.md", "# Mine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec!["docs/mine.md"]);
    assert_eq!(at_head(&repo, NOTES), "# Notes\n\nold");
    let text = std::fs::read_to_string(root.join(NOTES)).unwrap();
    assert!(text.contains("from the killed save"), "{text}");
    assert!(!root.join("docs/gone.md").exists());

    // The sync says which files it waits for.
    let waits = pc.sync(Default::default()).unwrap_err();
    let DitError::Vcs(dit_vcs::VcsError::DirtyWorktree(files)) = waits else {
        panic!("not a dirty tree: {waits}");
    };
    assert!(
        files.contains(NOTES) && files.contains("docs/gone.md"),
        "{files}"
    );
    repo.git(&["commit", "-qam", "by a person"]).unwrap();
    assert_eq!(pc.sync(Default::default()).unwrap().pulled, 1);
}

#[cfg(unix)]
#[test]
fn a_save_killed_after_its_commit_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (_dit, repo, _) = seeded(&root);
    kill_a_save_in("post-commit", &root, &repo);
    assert_eq!(changed(&repo), vec!["docs/gone.md", NOTES]);
    assert_eq!(status(&repo), format!("A  code.rs\n M {PLAN}"));
}

/// A hook that does something the first time only: a commit it makes runs it
/// again.
#[cfg(unix)]
fn hook_once(repo: &Repo, name: &str, script: &str) {
    let mark = repo.root().join(".git/ran");
    let mark = mark.display();
    hook(
        repo,
        name,
        &format!("[ -e '{mark}' ] && exit 0\ntouch '{mark}'\n{script}"),
    );
}

/// The commit with this message, once there is one.
#[cfg(unix)]
fn wait_for_commit(repo: &Repo, message: &str) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let found = repo
            .git(&["log", "--format=%H", "--grep", message])
            .unwrap();
        if !found.is_empty() {
            return found;
        }
        assert!(std::time::Instant::now() < deadline, "no `{message}`");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The paths `commit` changed, with git's letter for how.
#[cfg(unix)]
fn changes(repo: &Repo, commit: &str) -> Vec<(char, String)> {
    repo.name_status(&format!("{commit}~1"), commit, &["."])
        .unwrap()
}

/// A hook may commit in the background, long after the save. It inherits the
/// index the save used, which must then be neither gone nor out of date.
#[cfg(unix)]
#[test]
fn a_commit_a_hook_makes_in_the_background_removes_nothing() {
    for staged in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        let (mut dit, repo, _) = seeded(&root);
        if staged {
            write(&root, "code.rs", "fn main() {}\n");
            repo.add("code.rs").unwrap();
        }
        hook_once(
            &repo,
            "post-commit",
            "(sleep 2; echo log > log.txt; git add log.txt; git commit -qm background) \
             >/dev/null 2>&1 &",
        );
        save(&mut dit, NOTES, "# Notes\n\none\n").unwrap().unwrap();
        // Commits by a person and by DIT come in between.
        if staged {
            repo.commit("code").unwrap().unwrap();
        }
        save(&mut dit, PLAN, "# Plan\n\ntwo\n").unwrap().unwrap();

        let background = wait_for_commit(&repo, "background");
        assert_eq!(
            changes(&repo, &background),
            vec![('A', "log.txt".to_owned())],
            "with something staged: {staged}"
        );
        assert_eq!(at_head(&repo, NOTES), "# Notes\n\none");
        assert_eq!(at_head(&repo, PLAN), "# Plan\n\ntwo");
        assert_eq!(status(&repo), "");
    }
}

/// The same with a hook that the save waits for.
#[cfg(unix)]
#[test]
fn a_commit_a_hook_makes_on_top_of_the_save_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    write(&root, "code.rs", "fn main() {}\n");
    repo.add("code.rs").unwrap();
    hook_once(
        &repo,
        "post-commit",
        "echo log > log.txt; git add log.txt; git commit -qm on-top",
    );
    save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
    assert_eq!(changed(&repo), vec!["log.txt"]);
    assert_eq!(status(&repo), "A  code.rs");
}

/// A person's git uses git's own index, also while a hook of the save runs.
#[cfg(unix)]
#[test]
fn a_person_who_commits_during_a_hook_does_not_undo_the_save() {
    for staged in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("w");
        let (mut dit, repo, _) = seeded(&root);
        if staged {
            write(&root, "code.rs", "fn main() {}\n");
            repo.add("code.rs").unwrap();
        }
        hook_once(
            &repo,
            "post-commit",
            "unset GIT_INDEX_FILE\necho x > x.txt; git add x.txt; git commit -qm person",
        );
        save(&mut dit, NOTES, "# Notes\n\nmine\n").unwrap().unwrap();
        let person = wait_for_commit(&repo, "person");
        assert!(
            changes(&repo, &person).iter().all(|(how, _)| *how == 'A'),
            "with something staged: {staged}"
        );
        assert_eq!(at_head(&repo, NOTES), "# Notes\n\nmine");
        assert_eq!(status(&repo), "");
    }
}

/// The branch moved just before the save's commit, and again just after it:
/// the save cannot be taken back, and must not be reported as fine.
#[cfg(unix)]
#[test]
fn a_save_that_undid_a_commit_and_cannot_be_taken_back_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("w");
    let (mut dit, repo, _) = seeded(&root);
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc(NOTES, "# Notes\n\nmine\n").unwrap();
    write(&root, PLAN, "# Plan\n\nnew\n");
    repo.add(PLAN).unwrap();
    repo.commit("meanwhile").unwrap().unwrap();
    hook_once(
        &repo,
        "post-commit",
        "unset GIT_INDEX_FILE\ngit commit -q --allow-empty -m on-top",
    );
    let error = tx.commit("save").unwrap_err().to_string();
    let ours = repo.git(&["rev-parse", "HEAD~1"]).unwrap();
    assert!(error.contains(&ours), "{error}");
    // It is committed, so the file here does not go back to the text before.
    let text = std::fs::read_to_string(root.join(NOTES)).unwrap();
    assert!(text.contains("mine"), "{text}");
}
