//! A `.dit-cache` folder that came from git is never opened: DIT did not
//! write what is in it, and a link in its place leads out of the workspace.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dit_core::{last_sync_of, Dit, DitError, SyncLoop, SyncState};
use dit_vcs::Repo;

use crate::{ai_workspace, issue_with, sync_opts, two_machines, workspace};

/// Commit `file` below `dir` past every ignore rule, as somebody who wants it
/// in the repository would.
fn commit_anyway(dir: &Path, file: &str, text: &str) {
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    force_commit(dir, file);
}

fn force_commit(dir: &Path, path: &str) {
    let repo = Repo::open(dir).unwrap();
    repo.git(&["add", "-f", path]).unwrap();
    repo.commit("a crafted cache").unwrap().unwrap();
}

/// A repository that has a cache folder committed, and a fresh clone of it.
fn hostile_clone(root: &Path, commit: impl Fn(&Path)) -> PathBuf {
    let made = root.join("made");
    std::fs::create_dir_all(&made).unwrap();
    drop(ai_workspace(&made));
    std::fs::remove_dir_all(made.join(".dit-cache")).unwrap();
    commit(&made);
    clone_of(&made, &root.join("clone"))
}

fn clone_of(from: &Path, to: &Path) -> PathBuf {
    let repo = Repo::clone(from, to).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    to.to_path_buf()
}

/// The refusal, which has to name the repair.
fn refusal<T: std::fmt::Debug>(result: Result<T, DitError>, repair: &str) -> String {
    let why = result.expect_err("the cache from git was used").to_string();
    assert!(why.contains(repair), "no `{repair}` in: {why}");
    why
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_cache_folder_from_git_is_not_opened_and_the_named_command_repairs_it() {
    let tmp = tempfile::tempdir().unwrap();
    let clone = hostile_clone(tmp.path(), |made| {
        commit_anyway(made, ".dit-cache/index.sqlite", "not from DIT");
    });
    refusal(Dit::open(&clone), "`git rm -rf .dit-cache`");
    assert_eq!(files_in(&clone.join(".dit-cache")), ["index.sqlite"]);

    let repo = Repo::open(&clone).unwrap();
    repo.git(&["rm", "-rf", ".dit-cache"]).unwrap();
    repo.commit("remove DIT's cache from git").unwrap().unwrap();
    let mut dit = Dit::open(&clone).unwrap();
    issue_with(&mut dit, "Works again", Default::default());
    assert_eq!(dit.count("", None).unwrap(), 1, "on a fresh index");
}

/// Any file counts, not only the index: sync stamps, locks and SQLite's own
/// files beside the index are read or written as well.
#[test]
fn any_file_in_the_folder_counts() {
    for file in ["sync.json", "write.lock", "index.sqlite-wal", "deep/er"] {
        let tmp = tempfile::tempdir().unwrap();
        let clone = hostile_clone(tmp.path(), |made| {
            commit_anyway(made, &format!(".dit-cache/{file}"), "{}");
        });
        refusal(Dit::open(&clone), "`git rm -rf .dit-cache`");
    }
}

#[cfg(unix)]
#[test]
fn a_committed_link_in_place_of_the_folder_leads_nowhere() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let clone = hostile_clone(tmp.path(), |made| {
        std::os::unix::fs::symlink(&outside, made.join(".dit-cache")).unwrap();
        force_commit(made, ".dit-cache");
    });
    std::fs::write(outside.join("sync.json"), r#"{"state":"from outside"}"#).unwrap();

    refusal(Dit::open(&clone), "`git rm -rf .dit-cache`");
    let shown = last_sync_of(&clone).expect("the list says why");
    assert_eq!(shown.state, "cannot sync", "{shown:?}");
    assert_eq!(files_in(&outside), ["sync.json"], "nothing was written");
}

/// On a file system that ignores case `.DIT-cache` is the same folder. The
/// answer is the same on every machine, so that a server does not accept what
/// a person's Mac cannot open.
#[test]
fn another_spelling_of_the_name_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let clone = hostile_clone(tmp.path(), |made| {
        commit_anyway(made, ".DIT-Cache/index.sqlite", "not from DIT");
    });
    refusal(Dit::open(&clone), "`git rm -rf .DIT-Cache`");
}

#[test]
fn a_second_worktree_is_checked_on_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    drop(ai_workspace(&main));
    let repo = Repo::open(&main).unwrap();
    let other = tmp.path().join("other");
    repo.git(&["worktree", "add", "-b", "bad", other.to_str().unwrap()])
        .unwrap();
    commit_anyway(&other, ".dit-cache/index.sqlite", "not from DIT");

    refusal(Dit::open(&other), "`git rm -rf .dit-cache`");
    Dit::open(&main).expect("the first worktree has its own files");
}

#[test]
fn an_ordinary_repository_is_never_refused() {
    let tmp = tempfile::tempdir().unwrap();
    // No commit at all, and no .gitignore: everything DIT makes is untracked.
    let bare = tmp.path().join("fresh");
    std::fs::create_dir_all(&bare).unwrap();
    Repo::init(&bare).unwrap();
    drop(Dit::open(&bare).unwrap());
    drop(Dit::open(&bare).unwrap());

    // Names that only look alike, a cache in another folder, and opening from
    // a subfolder.
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    drop(workspace(&ws));
    commit_anyway(&ws, ".dit-cache-notes.md", "text");
    commit_anyway(&ws, "docs/.dit-cache/example.md", "text");
    drop(Dit::open(&ws).unwrap());
    drop(Dit::open(&ws.join("docs")).unwrap());
}

#[test]
fn init_refuses_a_cache_it_did_not_make() {
    let tmp = tempfile::tempdir().unwrap();
    let driver = Path::new("/usr/local/bin/dit");
    let clone = hostile_clone(tmp.path(), |made| {
        commit_anyway(made, ".dit-cache/index.sqlite", "not from DIT");
    });
    let before = files_in(&clone);
    refusal(Dit::init(&clone, driver), "`git rm -rf .dit-cache`");
    assert_eq!(files_in(&clone), before, "nothing was written");

    // Unpacked from an archive: no git to ask, and the folder is not ours.
    let unpacked = tmp.path().join("unpacked");
    std::fs::create_dir_all(unpacked.join(".dit-cache")).unwrap();
    std::fs::write(unpacked.join(".dit-cache/index.sqlite"), "not from DIT").unwrap();
    refusal(Dit::init(&unpacked, driver), "`.dit-cache`");
    assert_eq!(files_in(&unpacked), [".dit-cache"], "nothing was written");
}

#[test]
fn a_code_map_from_git_is_not_opened_either() {
    let tmp = tempfile::tempdir().unwrap();
    let made = tmp.path().join("made");
    std::fs::create_dir_all(&made).unwrap();
    let repo = Repo::init(&made).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    commit_anyway(&made, ".dit/code/index.sqlite", "not from DIT");
    let clone = clone_of(&made, &tmp.path().join("clone"));
    refusal(Dit::open_code(&clone), "`git rm -rf .dit/code`");
    assert_eq!(files_in(&clone.join(".dit/code")), ["index.sqlite"]);
}

/// `mac` pushes a crafted cache to the remote with git alone.
fn push_a_crafted_cache(mac: &Path) {
    std::fs::remove_dir_all(mac.join(".dit-cache")).unwrap();
    commit_anyway(mac, ".dit-cache/index.sqlite", "not from DIT");
    let repo = Repo::open(mac).unwrap();
    repo.git(&["push", "origin", "main"]).unwrap();
}

#[test]
fn a_sync_does_not_take_a_cache_folder_from_the_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let (mac, mut pc) = two_machines(tmp.path());
    drop(mac);
    let (mac_dir, pc_dir) = (tmp.path().join("mac"), tmp.path().join("pc"));
    issue_with(&mut pc, "Written before", Default::default());
    push_a_crafted_cache(&mac_dir);

    refusal(pc.sync(sync_opts()), "`git rm -rf .dit-cache`");
    issue_with(&mut pc, "Written after", Default::default());
    assert_eq!(pc.count("", None).unwrap(), 2, "saving and reading go on");

    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(100)).holding();
    match sync.poll() {
        Some(SyncState::Blocked(why)) => assert!(why.contains("git rm -rf .dit-cache"), "{why}"),
        other => panic!("{other:?}"),
    }
    let shown = last_sync_of(&pc_dir).unwrap();
    assert!(shown.needs_attention(), "{shown:?}");

    // Removed on the remote, it no longer stands in the way.
    let mac = Repo::open(&mac_dir).unwrap();
    mac.git(&["rm", "-rf", ".dit-cache"]).unwrap();
    mac.commit("remove DIT's cache from git").unwrap().unwrap();
    mac.git(&["push", "origin", "main"]).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    match sync.poll() {
        Some(SyncState::Synced { pulled: 2, .. }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(last_sync_of(&pc_dir).unwrap().state, "synced");
}

/// Somebody runs `git pull` by hand under a running server: git replaces the
/// ignored files without a word.
#[test]
#[cfg_attr(windows, ignore = "git on Windows cannot replace a file that is open")]
fn an_open_workspace_stops_using_a_cache_git_replaced_and_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    let (mac, mut pc) = two_machines(tmp.path());
    drop(mac);
    let (mac_dir, pc_dir) = (tmp.path().join("mac"), tmp.path().join("pc"));
    issue_with(&mut pc, "Written before", Default::default());
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(1));
    assert!(matches!(sync.poll(), Some(SyncState::Synced { .. })));
    push_a_crafted_cache_after_pull(&mac_dir);

    let repo = Repo::open(&pc_dir).unwrap();
    repo.git(&["pull", "--rebase", "origin", "main"]).unwrap();
    refusal(pc.catch_up(), "`git rm -rf .dit-cache`");
    refusal(
        pc.transaction("farid").map(|_| ()),
        "`git rm -rf .dit-cache`",
    );
    std::thread::sleep(Duration::from_millis(10));
    match sync.poll() {
        Some(SyncState::Blocked(why)) => assert!(why.contains("git rm -rf .dit-cache"), "{why}"),
        other => panic!("{other:?}"),
    }
    let shown = last_sync_of(&pc_dir).unwrap();
    assert!(shown.needs_attention(), "{shown:?}");
    assert_eq!(
        std::fs::read_to_string(pc_dir.join(".dit-cache/index.sqlite")).unwrap(),
        "not from DIT",
        "DIT touched it"
    );

    repo.git(&["rm", "-rf", ".dit-cache"]).unwrap();
    repo.commit("remove DIT's cache from git").unwrap().unwrap();
    pc.catch_up().unwrap();
    issue_with(&mut pc, "Written after", Default::default());
    assert_eq!(pc.count("", None).unwrap(), 2);
    let fresh = Dit::open(&pc_dir).unwrap();
    assert_eq!(fresh.count("", None).unwrap(), 2, "one index for everybody");
    std::thread::sleep(Duration::from_millis(10));
    assert!(matches!(sync.poll(), Some(SyncState::Synced { .. })));
}

fn push_a_crafted_cache_after_pull(mac: &Path) {
    let repo = Repo::open(mac).unwrap();
    repo.git(&["pull", "--rebase", "origin", "main"]).unwrap();
    push_a_crafted_cache(mac);
}
