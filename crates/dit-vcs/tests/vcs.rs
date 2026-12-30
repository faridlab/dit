//! Integration tests against real git repositories in tempdirs.
//!
//! Git's merge/rebase behavior is exactly the kind of thing that must be
//! run, not reasoned about: which side lands in %A during a rebase, whether
//! a stopped driver leaves a normal-looking file — every one of these was
//! verified by hand in a scratch repo before being written down here.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use dit_vcs::git::{Repo, VcsError};
// Only the unix-scoped driver tests compare against RebaseOutcome, so the
// import follows them — a bare import is dead code on Windows under -D warnings.
#[cfg(unix)]
use dit_vcs::git::RebaseOutcome;
use dit_vcs::sync::{self, SyncOptions};
#[cfg(unix)]
use dit_vcs::sync::{HeldCommits, OnConflict, SyncReport};

/// A repo-local identity so commits never depend on the machine's global
/// git config (which may sign, rename, or refuse).
fn hermetic_repo(path: &Path) -> Repo {
    let repo = Repo::init(path).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    repo
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// Install a merge driver implemented as a small shell script — the same
/// contract the real binary fulfills, observable from outside the process.
fn install_script_driver(repo: &Repo, dir: &Path, script: &str) {
    let script_path = dir.join("driver.sh");
    fs::write(&script_path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    {
        let _ = &script_path; // the driver contract is only tested on unix
    }
    repo.configure_merge_driver(&format!("{} %O %A %B %L %P", script_path.display()))
        .unwrap();
}

/// A one-file workspace layout that matches the real one: markdown under
/// `.dit/`, with the gitattributes that route it through the driver.
fn dit_file(root: &Path, name: &str, contents: &str) {
    write(&root.join(".dit/issues").join(name), contents);
}

#[test]
fn init_commit_head_and_cleanliness() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    dit_file(tmp.path(), "issue.md", "one\n");
    repo.add(".dit").unwrap();
    let sha = repo.commit("first").unwrap().unwrap_or_default();
    assert_eq!(sha.len(), 40, "a full commit sha: {sha}");
    assert!(repo.is_clean().unwrap());
    assert_eq!(repo.current_branch().unwrap(), "main");

    // Committing again with nothing staged is success-with-nothing.
    assert!(repo.commit("empty").unwrap().is_none());
}

#[test]
fn open_resolves_to_the_worktree_root_from_a_subdirectory() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    dit_file(tmp.path(), "a.md", "x\n");
    repo.add(".").unwrap();
    repo.commit("c").unwrap();
    let deep = Repo::open(&tmp.path().join(".dit/issues")).unwrap();
    assert_eq!(deep.root(), repo.root());
}

/// Helper: an upstream work repo, a bare remote, and a clone. The base
/// commit includes the gitattributes routing markdown through the merge
/// driver, so every clone inherits it.
fn workspace_with_remote(root: &Path) -> (Repo, std::path::PathBuf, Repo, std::path::PathBuf) {
    let up_dir = root.join("up");
    let upstream = hermetic_repo(&up_dir);
    write(&up_dir.join(".dit/.gitattributes"), "*.md merge=dit-md\n");
    dit_file(&up_dir, "issue.md", "base\n");
    upstream.add(".").unwrap();
    upstream.commit("base").unwrap();

    let bare = root.join("remote.git");
    Repo::clone_to_bare(&up_dir, &bare).unwrap();
    upstream.add_remote("origin", &bare).unwrap();

    let local_dir = root.join("local");
    let local = Repo::clone(&bare, &local_dir).unwrap();
    // A clone carries none of the origin's repo-local config, so the identity
    // must be set again — otherwise commits here work only on machines that
    // happen to have a global one (CI runners often do not).
    local.set_identity("DIT Test", "dit@test.local").unwrap();
    (upstream, bare, local, local_dir)
}

#[test]
fn a_remote_can_move_and_the_clone_can_see_it_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, local_dir) = workspace_with_remote(tmp.path());

    dit_file(&local_dir, "issue.md", "local edit\n");
    local.add(".").unwrap();
    local.commit("local").unwrap();
    local.push("origin", "main").unwrap();
    assert_eq!(local.behind_count("origin", "main").unwrap(), 0);

    // The upstream moves. It edits a different file, so its own catch-up
    // rebase needs no merge machinery — pushing straight would be rejected,
    // because the remote already carries local's commit.
    dit_file(upstream.root(), "other.md", "upstream edit\n");
    upstream.add(".").unwrap();
    upstream.commit("upstream").unwrap();
    upstream.fetch("origin", "main").unwrap();
    upstream.git(&["rebase", "origin/main"]).unwrap();
    upstream.push("origin", "main").unwrap();

    // Local sees itself behind only after fetching.
    local.fetch("origin", "main").unwrap();
    assert_eq!(local.behind_count("origin", "main").unwrap(), 1);
}

#[test]
fn sync_rebases_local_commits_onto_a_moved_remote_and_pushes() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, local_dir) = workspace_with_remote(tmp.path());

    // The remote gains one commit first; local then has its own on top.
    dit_file(upstream.root(), "issue.md", "upstream\n");
    upstream.add(".").unwrap();
    upstream.commit("remote edit").unwrap();
    upstream.push("origin", "main").unwrap();

    // A different file, so the rebase is clean — but the driver must still
    // be configured, because sync never rebases on trust alone.
    install_script_driver(
        &local,
        tmp.path(),
        "#!/bin/sh\nprintf 'resolved-by-driver\\n' > \"$2\"\nexit 0\n",
    );
    dit_file(&local_dir, "other.md", "local\n");
    local.add(".").unwrap();
    local.commit("local edit").unwrap();

    let mut opts = SyncOptions {
        retry_delay: std::time::Duration::ZERO,
        ..SyncOptions::default()
    };
    let report = sync::sync(&local, &mut opts).unwrap();
    assert_eq!(report.pulled, 1, "{report:?}");
    assert_eq!(report.pushed, 1, "{report:?}");
    assert!(report.needs_human.is_empty());
    // The local commit now sits on top of the remote one.
    let count = local.rev_list_count("HEAD").unwrap();
    assert!(count >= 3, "base + remote + local, got {count}");
}

#[test]
fn sync_refuses_to_rebase_without_a_configured_driver() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, local_dir) = workspace_with_remote(tmp.path());

    // The remote moves ahead with a DIT file; local also commits, so a
    // rebase is unavoidable — but no merge driver is installed.
    dit_file(upstream.root(), "issue.md", "upstream\n");
    upstream.add(".").unwrap();
    upstream.commit("remote edit").unwrap();
    upstream.push("origin", "main").unwrap();

    dit_file(&local_dir, "issue.md", "local\n");
    local.add(".").unwrap();
    local.commit("local edit").unwrap();

    let mut opts = SyncOptions {
        retry_delay: std::time::Duration::ZERO,
        ..SyncOptions::default()
    };
    let err = sync::sync(&local, &mut opts).unwrap_err();
    assert!(matches!(err, VcsError::MergeDriverNotConfigured), "{err}");
    // The way out is named as the command that exists: a fresh clone on a
    // second machine hits this first, and `dit install-hooks` is not one.
    assert!(err.to_string().contains("`dit install-driver`"), "{err}");
}

#[test]
#[cfg(unix)] // the stub driver is a shell script; Windows cannot execute it,
             // and the product driver (the dit binary) has its own unit tests.
fn sync_reports_conflicts_as_state_never_as_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, local_dir) = workspace_with_remote(tmp.path());

    // A driver that behaves like the fail-safe: writes markers, exits 1.
    // (The real driver's behavior is covered by its own unit tests; here we
    // prove the sync loop handles a stopped rebase.)
    let driver = tmp.path().join("fail-driver.sh");
    fs::write(
        &driver,
        "#!/bin/sh\nprintf '<<<<<<< ours\\n%s=======\\n%s>>>>>>> theirs\\n' \"$(cat \"$2\")\" \"$(cat \"$3\")\" > \"$2\"\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&driver, fs::Permissions::from_mode(0o755)).unwrap();
    }
    local
        .configure_merge_driver(&format!("{} %O %A %B %L %P", driver.display()))
        .unwrap();

    dit_file(upstream.root(), "issue.md", "upstream version\n");
    upstream.add(".").unwrap();
    upstream.commit("remote edit").unwrap();
    upstream.push("origin", "main").unwrap();

    dit_file(&local_dir, "issue.md", "local version\n");
    local.add(".").unwrap();
    local.commit("local edit").unwrap();

    let mut opts = SyncOptions {
        retry_delay: std::time::Duration::ZERO,
        ..SyncOptions::default()
    };
    let report = sync::sync(&local, &mut opts).unwrap();
    assert!(!report.needs_human.is_empty(), "{report:?}");
    assert!(
        local.rebase_in_progress(),
        "the rebase must stay stopped for a human"
    );
    let conflicted = fs::read_to_string(local_dir.join(".dit/issues/issue.md")).unwrap();
    assert!(
        conflicted.contains("<<<<<<<"),
        "markers must be on disk: {conflicted}"
    );
}

#[test]
fn sync_survives_a_push_rejected_mid_flight() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, bare, local, local_dir) = workspace_with_remote(tmp.path());

    install_script_driver(
        &local,
        tmp.path(),
        "#!/bin/sh\n# resolve everything by preferring theirs\nexit 0\n",
    );

    dit_file(&local_dir, "issue.md", "local\n");
    local.add(".").unwrap();
    local.commit("local edit").unwrap();

    // Between the local fetch and the local push, the remote moves: the
    // hook makes an upstream commit land right in that window.
    let up_dir = upstream.root().to_path_buf();
    let up2 = upstream.clone();
    let mut opts = SyncOptions {
        retry_delay: std::time::Duration::ZERO,
        after_fetch: Some(Box::new(move || {
            dit_file(&up_dir, "other.md", "raced in\n");
            up2.add(".").unwrap();
            up2.commit("raced").unwrap();
            up2.push("origin", "main").unwrap();
        })),
        ..SyncOptions::default()
    };

    let report = sync::sync(&local, &mut opts).unwrap();
    assert_eq!(report.pushed, 1, "{report:?}");
    // The racing commit is in the local history after the re-rebase.
    let count = local.rev_list_count("HEAD").unwrap();
    assert!(count >= 3, "base + raced + local = at least 3, got {count}");
    // And after the successful push the local view of the remote is even.
    local.fetch("origin", "main").unwrap();
    assert_eq!(local.behind_count("origin", "main").unwrap(), 0);
    let _ = &bare;
}

#[test]
#[cfg(unix)] // the stub driver is a shell script; Windows cannot execute it,
             // and the product driver (the dit binary) has its own unit tests.
fn rebase_invokes_the_configured_merge_driver() {
    let tmp = tempfile::tempdir().unwrap();
    // The repo lives in a subdirectory so the driver script and its log sit
    // OUTSIDE the worktree: a driver tracked by the repo would be deleted by
    // the very checkouts this test performs.
    let dir = tmp.path().join("repo");
    let repo = hermetic_repo(&dir);
    write(&dir.join(".dit/.gitattributes"), "*.md merge=dit-md\n");
    dit_file(&dir, "issue.md", "base\n");
    repo.add(".").unwrap();
    repo.commit("base").unwrap();

    // A driver that records its invocation and "resolves" deterministically.
    let log = tmp.path().join("driver.log");
    let log_str = log.display().to_string();
    let driver = tmp.path().join("record-driver.sh");
    fs::write(
        &driver,
        format!(
            "#!/bin/sh\necho called >> {log_str}\nprintf 'resolved-by-driver\\n' > \"$2\"\nexit 0\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&driver, fs::Permissions::from_mode(0o755)).unwrap();
    }
    repo.configure_merge_driver(&format!("{} %O %A %B %L %P", driver.display()))
        .unwrap();

    // Branch side edits the file...
    repo.git(&["checkout", "-b", "side"]).unwrap();
    dit_file(&dir, "issue.md", "side\n");
    repo.add(".").unwrap();
    repo.commit("side").unwrap();

    // ...and so does main, differently.
    repo.git(&["checkout", "main"]).unwrap();
    dit_file(&dir, "issue.md", "main\n");
    repo.add(".").unwrap();
    repo.commit("main").unwrap();

    repo.git(&["checkout", "side"]).unwrap();
    let outcome = repo.rebase("main").unwrap();
    assert_eq!(outcome, RebaseOutcome::Clean);
    assert!(fs::read_to_string(&log).unwrap().contains("called"));
    let merged = fs::read_to_string(dir.join(".dit/issues/issue.md")).unwrap();
    assert_eq!(merged, "resolved-by-driver\n");
}

#[test]
fn merge_driver_config_requires_an_absolute_path() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    let err = repo
        .configure_merge_driver("dit merge-driver %O %A %B")
        .unwrap_err();
    assert!(err.to_string().contains("absolute"), "{err}");
    assert!(!repo.merge_driver_ready());
}

#[test]
#[cfg(windows)]
fn merge_driver_config_accepts_a_drive_letter_path() {
    // `current_exe()` on Windows is a drive-letter path; a guard that only
    // understands a leading slash rejects it and `dit init` fails on every
    // Windows machine.
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    repo.configure_merge_driver("C:/tools/dit.exe merge-driver %O %A %B %L %P")
        .unwrap();
}

#[test]
fn commit_trailers_can_be_walked_from_the_log() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    dit_file(tmp.path(), "issue.md", "x\n");
    repo.add(".").unwrap();
    repo.commit("fix: a thing\n\nCloses: #Q2R7VN8").unwrap();
    let lines = repo
        .log_lines("HEAD", "%H %(trailers:key=Closes,valueonly)")
        .unwrap();
    assert!(lines.iter().any(|l| l.contains("Q2R7VN8")), "{lines:?}");
}

#[test]
fn dirty_worktree_refuses_to_rebase() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    dit_file(tmp.path(), "issue.md", "base\n");
    repo.add(".").unwrap();
    repo.commit("base").unwrap();
    dit_file(tmp.path(), "issue.md", "uncommitted\n");
    let err = repo.rebase("main").unwrap_err();
    assert!(matches!(err, VcsError::DirtyWorktree(_)), "{err}");
}

#[test]
fn commit_with_nothing_staged_but_dirty_tree_is_not_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    dit_file(tmp.path(), "issue.md", "base\n");
    repo.add(".").unwrap();
    repo.commit("base").unwrap();
    // Nothing staged, but the tree is dirty: git refuses with a different
    // phrase than the clean-tree case, and that is still "nothing to commit".
    dit_file(tmp.path(), "issue.md", "unstaged edit\n");
    let out = repo.commit("nothing staged").unwrap();
    assert_eq!(out, None, "a dirty-but-unstaged tree must report Ok(None)");
    let before = repo.head().unwrap();
    assert_eq!(repo.head().unwrap(), before);
}

/// `dit migrate-layout` moves whole content roots with `git mv`, and the
/// reason it uses git mv (not write-delete) is rename detection: a move must
/// keep `-M` seeing it as a rename so field history survives. Verified here
/// rather than assumed — `--follow` across the move is the observable proof.
#[test]
fn mv_moves_a_tracked_directory_and_keeps_it_followable() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    dit_file(tmp.path(), "2026/08/one/issue.md", "base\n");
    repo.add(".dit").unwrap();
    repo.commit("base").unwrap();

    repo.mv(".dit/issues", "issues").unwrap();
    repo.add("issues").unwrap();
    repo.commit("move to the root").unwrap();

    assert!(
        tmp.path().join("issues/2026/08/one/issue.md").is_file(),
        "the directory moved on disk"
    );
    assert!(
        !tmp.path().join(".dit/issues").exists(),
        "the old location is gone"
    );
    let log = repo
        .git(&[
            "log",
            "--oneline",
            "--follow",
            "issues/2026/08/one/issue.md",
        ])
        .unwrap();
    assert!(log.lines().count() >= 2, "history follows the move:\n{log}");
}

/// The destination's parent may not exist yet (`issues/` before the first
/// move): mv creates it instead of failing.
#[test]
fn mv_creates_the_destination_parent_when_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join("a/b.txt"), "x\n");
    repo.add("a").unwrap();
    repo.commit("base").unwrap();

    repo.mv("a/b.txt", "deep/nested/b.txt").unwrap();
    assert!(tmp.path().join("deep/nested/b.txt").is_file());
}

#[test]
fn the_dit_alias_lives_in_repo_local_config() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    // Nothing set: no alias, not an error.
    assert_eq!(repo.alias(), None);
    repo.set_alias("farid").unwrap();
    assert_eq!(repo.alias().as_deref(), Some("farid"));
    // Repo-local, never global: a fresh handle on the same repo sees it, and
    // the machine's global config is untouched.
    assert_eq!(
        Repo::open(tmp.path()).unwrap().alias().as_deref(),
        Some("farid")
    );
    let other = tempfile::tempdir().unwrap();
    assert_eq!(hermetic_repo(other.path()).alias(), None);
    // Overwrite, not append.
    repo.set_alias("budi").unwrap();
    assert_eq!(repo.alias().as_deref(), Some("budi"));
}

/// The code map reads thousands of files at reindex. One `git show` per file
/// was a process each — minutes on a large root — so blobs are read in one
/// `git cat-file --batch`, returned in the order asked, `None` for a sha the
/// repository does not hold.
#[test]
fn blobs_are_read_in_one_batch_in_the_order_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::init(tmp.path()).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    std::fs::write(tmp.path().join("a.ts"), "export const a = 1;\n").unwrap();
    std::fs::write(tmp.path().join("b.rs"), "fn b() {}\n").unwrap();
    repo.add(".").unwrap();
    repo.commit("two files").unwrap();
    let listed = repo.ls_tree(".").unwrap();
    let sha_of = |name: &str| listed.iter().find(|(p, _)| p == name).unwrap().1.clone();
    let asked = vec![
        sha_of("b.rs"),
        "0000000000000000000000000000000000000000".to_owned(),
        sha_of("a.ts"),
    ];
    let got = repo.read_blobs(&asked).unwrap();
    assert_eq!(
        got,
        vec![
            Some("fn b() {}\n".to_owned()),
            None,
            Some("export const a = 1;\n".to_owned())
        ]
    );
    assert!(repo.read_blobs(&[]).unwrap().is_empty());
}

/// The batch read stands in for one `git show` per file, so it must give the
/// same text: outer whitespace trimmed, bytes that are not UTF-8 replaced.
#[test]
fn a_batch_of_texts_matches_reading_each_file_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join("a.md"), "\n  padded\n\n");
    write(&tmp.path().join("empty.md"), "");
    // More than a pipe holds, in both directions of the exchange.
    write(&tmp.path().join("big.md"), &"line\n".repeat(100_000));
    fs::write(tmp.path().join("latin1.md"), b"caf\xe9\n").unwrap();
    repo.add(".").unwrap();
    repo.commit("files").unwrap().unwrap();

    let files = repo.ls_tree(".").unwrap();
    let mut shas: Vec<String> = files.iter().map(|(_, sha)| sha.clone()).collect();
    let mut alone: Vec<Option<String>> = files
        .iter()
        .map(|(path, _)| repo.show_text(&format!("HEAD:{path}")))
        .collect();
    shas.push("0".repeat(40));
    alone.push(None);
    let asked: Vec<String> = shas.iter().cycle().take(5_000).cloned().collect();
    let wanted: Vec<Option<String>> = alone.iter().cycle().take(5_000).cloned().collect();

    assert_eq!(files.len(), 4);
    assert!(repo.show_texts(&asked).unwrap() == wanted);
}

#[test]
fn texts_at_a_revision_tell_an_absent_file_from_a_failed_read() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    fs::create_dir_all(tmp.path().join("docs")).unwrap();
    write(&tmp.path().join("docs/a b.md"), "first\n");
    write(&tmp.path().join("docs/é.md"), "second\n");
    repo.add(".").unwrap();
    repo.commit("files").unwrap().unwrap();
    let asked = ["docs/é.md", "docs/none.md", "docs", "docs/a b.md"].map(str::to_owned);
    assert_eq!(
        repo.texts_at("HEAD", &asked).unwrap(),
        [Some("second".into()), None, None, Some("first".into())]
    );
    assert!(repo.texts_at(&"1".repeat(40), &asked).is_err());

    let sha = repo.git(&["rev-parse", "HEAD:docs/é.md"]).unwrap();
    let sha = sha.trim();
    let object = format!(".git/objects/{}/{}", &sha[..2], &sha[2..]);
    fs::remove_file(tmp.path().join(object)).unwrap();
    assert!(repo.texts_at("HEAD", &asked).is_err());
}

#[test]
fn a_blob_id_is_git_s_own_hash_of_the_bytes_even_when_they_are_not_text() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    // The well-known id of "hello\n" — the same one `git hash-object` prints.
    assert_eq!(
        repo.blob_id(b"hello\n").unwrap(),
        "ce013625030ba8dba906f756967f9e9ca394464a"
    );
    // A picture is not UTF-8 and holds NULs; the id must be of every byte.
    let bytes: &[u8] = b"\x89PNG\r\n\x1a\n\0\xff\xfe binary";
    fs::write(tmp.path().join("x.png"), bytes).unwrap();
    let on_disk = std::process::Command::new("git")
        .args(["hash-object", "x.png"])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert_eq!(
        repo.blob_id(bytes).unwrap(),
        String::from_utf8(on_disk.stdout).unwrap().trim()
    );
    // Hashing writes nothing into the object store.
    let stored = std::process::Command::new("git")
        .args(["cat-file", "-e", &repo.blob_id(bytes).unwrap()])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    assert!(!stored.success(), "blob_id must not store the object");
}

#[test]
fn a_committed_file_reads_back_byte_for_byte_and_an_uncommitted_one_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    let bytes: &[u8] = b"\x89PNG\r\n\x1a\n\0\xff binary";
    fs::create_dir_all(tmp.path().join("fixtures")).unwrap();
    fs::write(tmp.path().join("fixtures/a.png"), bytes).unwrap();
    repo.add(".").unwrap();
    repo.commit("fixture").unwrap();
    assert_eq!(
        repo.blob_bytes("HEAD:fixtures/a.png").as_deref(),
        Some(bytes)
    );
    // The working tree moves on; HEAD is what is read.
    fs::write(tmp.path().join("fixtures/a.png"), b"changed").unwrap();
    fs::write(tmp.path().join("fixtures/new.bin"), b"never committed").unwrap();
    assert_eq!(
        repo.blob_bytes("HEAD:fixtures/a.png").as_deref(),
        Some(bytes)
    );
    assert_eq!(repo.blob_bytes("HEAD:fixtures/new.bin"), None);
    assert_eq!(
        repo.blob_bytes("HEAD:fixtures"),
        None,
        "a tree is not a file"
    );
}

/// Unstaging takes a path back to what HEAD has — a new file leaves the
/// index, a changed one returns to HEAD's version — and works before the
/// first commit too, when there is no HEAD to reset to.
#[test]
fn unstage_returns_paths_to_head_with_or_without_a_first_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    let status = || {
        let out = std::process::Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // No commit yet.
    std::fs::write(tmp.path().join("a.md"), "a\n").unwrap();
    repo.add("a.md").unwrap();
    repo.unstage(&["a.md".to_owned()]).unwrap();
    assert_eq!(status(), "?? a.md\n");

    // After one: a changed file goes back to HEAD's version in the index.
    repo.add("a.md").unwrap();
    repo.commit("first").unwrap();
    std::fs::write(tmp.path().join("a.md"), "changed\n").unwrap();
    std::fs::write(tmp.path().join("b.md"), "b\n").unwrap();
    repo.add("a.md").unwrap();
    repo.add("b.md").unwrap();
    repo.unstage(&["a.md".to_owned(), "b.md".to_owned()])
        .unwrap();
    assert_eq!(status(), " M a.md\n?? b.md\n");
}

/// Whether an old commit is still in HEAD's history — false once a rebase
/// or an amend rewrote it away, which is when an index built up to that
/// commit can no longer be extended from it.
#[test]
fn a_rewritten_commit_is_no_longer_an_ancestor_of_head() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join("a.md"), "a\n");
    repo.add("a.md").unwrap();
    let first = repo.commit("first").unwrap().unwrap();
    write(&tmp.path().join("a.md"), "b\n");
    repo.add("a.md").unwrap();
    let second = repo.commit("second").unwrap().unwrap();
    assert!(repo.is_ancestor(&first, &second));
    assert!(repo.is_ancestor(&second, &second));

    let status = std::process::Command::new("git")
        .args(["commit", "--amend", "-q", "-m", "second, amended"])
        .current_dir(tmp.path())
        .status()
        .unwrap();
    assert!(status.success());
    let head = repo.head().unwrap();
    assert!(
        !repo.is_ancestor(&second, &head),
        "the amend rewrote it away"
    );
    assert!(repo.is_ancestor(&first, &head));
    assert!(!repo.is_ancestor("0000000000000000000000000000000000000000", &head));
}

// ---------------------------------------------------------------------------
// The git version: `dit doctor` reports one too old before it can fail a write.
// ---------------------------------------------------------------------------

#[test]
fn git_version_reads_every_vendor_spelling() {
    use dit_vcs::git::GitVersion;
    let v = |major, minor, patch| GitVersion {
        major,
        minor,
        patch,
    };
    assert_eq!(GitVersion::parse("git version 2.43.0"), Some(v(2, 43, 0)));
    assert_eq!(
        GitVersion::parse("git version 2.39.3 (Apple Git-146)\n"),
        Some(v(2, 39, 3))
    );
    assert_eq!(
        GitVersion::parse("git version 2.45.1.windows.1"),
        Some(v(2, 45, 1))
    );
    assert_eq!(
        GitVersion::parse("git version 2.47.0.rc1"),
        Some(v(2, 47, 0))
    );
    assert_eq!(GitVersion::parse("git version 2.30"), Some(v(2, 30, 0)));
    assert_eq!(GitVersion::parse("hub version 2.14.2"), None);
    assert_eq!(GitVersion::parse(""), None);
}

#[test]
fn git_versions_order_by_number_not_text() {
    use dit_vcs::git::{GitVersion, MIN_GIT_VERSION};
    let parse = |s: &str| GitVersion::parse(&format!("git version {s}")).unwrap();
    assert!(parse("2.9.0") < parse("2.28.0"), "2.9 is older than 2.28");
    assert!(parse("2.27.9") < MIN_GIT_VERSION);
    assert!(parse("2.28.0") >= MIN_GIT_VERSION);
    assert_eq!(MIN_GIT_VERSION.to_string(), "2.28.0");
}

#[test]
fn the_installed_git_is_one_dit_can_drive() {
    use dit_vcs::git::{GitVersion, MIN_GIT_VERSION};
    let installed = GitVersion::installed().unwrap();
    assert!(
        installed >= MIN_GIT_VERSION,
        "the tests run against git {installed}, older than the {MIN_GIT_VERSION} DIT needs"
    );
}

#[test]
fn a_path_is_ignored_exactly_when_git_would_skip_it() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join(".gitignore"), "CLAUDE.local.md\n");
    assert!(repo.is_ignored("CLAUDE.local.md").unwrap());
    assert!(!repo.is_ignored("CLAUDE.md").unwrap());
    assert!(
        !repo.is_ignored("docs/never-written.md").unwrap(),
        "a path need not exist"
    );
}

/// Git quotes paths with non-ASCII characters in line-based output; every
/// listing must hand back the name as it is on disk.
#[test]
fn listings_answer_non_ascii_paths_as_written() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    // Set here so a developer's own `core.quotepath=false` cannot hide it.
    repo.git(&["config", "core.quotepath", "true"]).unwrap();
    write(&tmp.path().join("plain.md"), "one\n");
    repo.add(".").unwrap();
    let first = repo.commit("first").unwrap().unwrap();

    let name = "docs/café 日本.md";
    write(&tmp.path().join(name), "two\n");
    repo.add(".").unwrap();
    let second = repo.commit("second").unwrap().unwrap();

    let listed = repo.ls_tree("docs").unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].0, name);
    assert_eq!(
        repo.added_by_authors(&first, &second).unwrap(),
        [("DIT Test".to_owned(), name.to_owned())]
    );
    assert_eq!(
        repo.name_status(&first, &second, &[]).unwrap(),
        [('A', name.to_owned())]
    );

    // A conflict on the same file.
    repo.git(&["checkout", "-q", "-b", "side"]).unwrap();
    write(&tmp.path().join(name), "side\n");
    repo.git(&["commit", "-q", "-am", "side"]).unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    write(&tmp.path().join(name), "main\n");
    repo.git(&["commit", "-q", "-am", "main"]).unwrap();
    assert!(repo.git(&["merge", "-q", "side"]).is_err());
    assert_eq!(repo.unmerged_paths().unwrap(), [Path::new(name)]);
}

#[test]
fn a_rename_is_listed_under_its_new_name() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join("é.md"), "the same text\n");
    repo.add(".").unwrap();
    let first = repo.commit("first").unwrap().unwrap();
    repo.mv("é.md", "ü.md").unwrap();
    let second = repo.commit("second").unwrap().unwrap();
    assert_eq!(
        repo.name_status(&first, &second, &[]).unwrap(),
        [('R', "ü.md".to_owned())]
    );
}

/// A commit made for somebody names them as git's author and this clone as
/// the committer; a listing by author then answers with the DIT alias, as
/// history does. A commit nobody made for anybody keeps git's author.
#[test]
fn a_commit_on_somebodys_behalf_names_them_and_not_the_committer() {
    use dit_vcs::CommitAuthor;
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join("a.md"), "a\n");
    repo.add(".").unwrap();
    let base = repo.commit("first").unwrap().unwrap();

    // Named like another person's alias: the trailer decides who it was.
    let dina = CommitAuthor::new("farid", "dina@example.com", "dina");
    write(&tmp.path().join("b.md"), "b\n");
    repo.add(".").unwrap();
    repo.commit_by("second\n\nDit-Author: dina", Some(&dina))
        .unwrap()
        .unwrap();
    assert_eq!(
        repo.log_lines("HEAD~1..HEAD", "%an <%ae>, %cn <%ce>")
            .unwrap(),
        ["farid <dina@example.com>, DIT Test <dit@test.local>"]
    );

    write(&tmp.path().join("c.md"), "c\n");
    repo.add(".").unwrap();
    let head = repo
        .commit("third\n\nDit-Author: farid-pc")
        .unwrap()
        .unwrap();
    let mut added = repo.added_by_authors(&base, &head).unwrap();
    added.sort();
    assert_eq!(
        added,
        [
            ("DIT Test".to_owned(), "c.md".to_owned()),
            ("dina".to_owned(), "b.md".to_owned()),
        ]
    );
}

/// Whatever a person typed as their name, the commit object holds one author
/// line and git's own check finds nothing wrong with it.
#[test]
fn a_typed_name_cannot_write_into_the_commit() {
    use dit_vcs::CommitAuthor;
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    for (name, email) in [
        ("Eve\ncommitter Root <root@x> 0 +0000", "e@x\nparent 1"),
        ("...", "..."),
        ("", ""),
        ("\u{0}\r\t", "\u{0}"),
        ("Zoë 日本 \"Z\" O'Neil", "zoe@example.com"),
    ] {
        write(&tmp.path().join("a.md"), &format!("{name}|{email}\n"));
        repo.add(".").unwrap();
        let author = CommitAuthor::new(name, email, "eve");
        let sha = repo
            .commit_by("change", Some(&author))
            .unwrap()
            .expect("a commit");
        let object = repo.git(&["cat-file", "commit", &sha]).unwrap();
        let header = object.split("\n\n").next().unwrap();
        assert_eq!(header.matches("\nauthor ").count(), 1, "{object}");
        assert_eq!(header.matches("\ncommitter ").count(), 1, "{object}");
        assert!(!header.contains("\nparent 1\n"), "{object}");
    }
    repo.git(&["fsck", "--strict"]).unwrap();
}

/// Leave `local` stopped in a rebase: both sides changed the same file and
/// the merge driver could not settle it. Returns local's own commit.
#[cfg(unix)]
fn collide(root: &Path, upstream: &Repo, local: &Repo) -> String {
    install_script_driver(
        local,
        root,
        "#!/bin/sh\nprintf '<<<<<<< ours\\n%s=======\\n%s>>>>>>> theirs\\n' \"$(cat \"$2\")\" \"$(cat \"$3\")\" > \"$2\"\nexit 1\n",
    );
    commit_file(upstream, "issue.md", "upstream version\n", "remote edit");
    upstream.push("origin", "main").unwrap();
    commit_file(local, "issue.md", "local version\n", "local edit")
}

/// Commit one DIT file and return the commit.
fn commit_file(repo: &Repo, name: &str, contents: &str, message: &str) -> String {
    dit_file(repo.root(), name, contents);
    repo.add(".").unwrap();
    repo.commit(message).unwrap().unwrap()
}

#[test]
#[cfg(unix)]
fn aborting_a_stopped_rebase_restores_the_branch_and_a_clean_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let mine = collide(tmp.path(), &upstream, &local);
    local.fetch("origin", "main").unwrap();
    assert!(matches!(
        local.rebase("origin/main").unwrap(),
        RebaseOutcome::Conflicted(_)
    ));

    local.rebase_abort().unwrap();
    assert!(!local.rebase_in_progress());
    assert!(local.is_clean().unwrap());
    assert_eq!(local.current_branch().unwrap(), "main");
    assert_eq!(local.head().unwrap(), mine);
}

#[test]
fn the_oldest_unpushed_commit_stays_the_same_while_commits_are_added() {
    let tmp = tempfile::tempdir().unwrap();
    let (_upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let oldest = || local.oldest_unpushed("origin", "main").unwrap();
    assert_eq!(oldest(), None, "level with the remote");
    let first = commit_file(&local, "a.md", "1\n", "first");
    assert_eq!(oldest().as_deref(), Some(first.as_str()));
    commit_file(&local, "a.md", "2\n", "second");
    assert_eq!(oldest().as_deref(), Some(first.as_str()));
}

#[test]
fn pushing_to_a_held_branch_never_overwrites_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let mine = commit_file(&local, "a.md", "mine\n", "mine");
    assert_eq!(local.remote_tip("origin", "dit-held/x").unwrap(), None);
    local.push_commit_to("origin", &mine, "dit-held/x").unwrap();
    let tip = || local.remote_tip("origin", "dit-held/x").unwrap();
    assert_eq!(tip().as_deref(), Some(mine.as_str()));

    // Someone else adds to the branch; ours no longer fits on top.
    upstream.fetch("origin", "dit-held/x").unwrap();
    upstream
        .git(&["checkout", "-b", "x", "FETCH_HEAD"])
        .unwrap();
    let theirs = commit_file(&upstream, "b.md", "theirs\n", "theirs");
    upstream
        .push_commit_to("origin", &theirs, "dit-held/x")
        .unwrap();
    let more = commit_file(&local, "a.md", "more\n", "more");
    assert!(local.push_commit_to("origin", &more, "dit-held/x").is_err());
    assert_eq!(tip().as_deref(), Some(theirs.as_str()));
}

#[test]
fn a_remote_branch_is_deleted_only_at_the_tip_that_was_checked() {
    let tmp = tempfile::tempdir().unwrap();
    let (_upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let old = commit_file(&local, "a.md", "1\n", "first");
    let new = commit_file(&local, "a.md", "2\n", "second");
    local.push_commit_to("origin", &new, "dit-held/x").unwrap();

    // The tip moved from `old` to `new` after somebody looked.
    assert!(local
        .delete_remote_branch_at("origin", "dit-held/x", &old)
        .is_err());
    assert_eq!(
        local.remote_tip("origin", "dit-held/x").unwrap(),
        Some(new.clone())
    );

    local
        .delete_remote_branch_at("origin", "dit-held/x", &new)
        .unwrap();
    assert_eq!(local.remote_tip("origin", "dit-held/x").unwrap(), None);
}

#[test]
fn a_held_mark_is_listed_and_is_not_pushed_with_main() {
    let tmp = tempfile::tempdir().unwrap();
    let (_upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    assert!(local.held_marks().unwrap().is_empty());
    let mine = commit_file(&local, "a.md", "mine\n", "mine");
    local.mark_held("abc123", &mine).unwrap();
    assert_eq!(
        local.held_marks().unwrap(),
        [("abc123".to_owned(), mine.clone())]
    );

    local.push("origin", "main").unwrap();
    let refs = local.git(&["ls-remote", "origin"]).unwrap();
    assert!(!refs.contains("refs/dit"), "{refs}");
    local.unmark_held("abc123").unwrap();
    assert!(local.held_marks().unwrap().is_empty());
}

/// One sync as a team server runs it, given what its previous one held.
#[cfg(unix)]
fn hold(repo: &Repo, last: Option<&HeldCommits>) -> SyncReport {
    sync::sync(repo, &mut hold_opts(last)).unwrap()
}

#[cfg(unix)]
fn hold_opts(last: Option<&HeldCommits>) -> SyncOptions {
    SyncOptions {
        retry_delay: std::time::Duration::ZERO,
        on_conflict: OnConflict::Hold,
        last_held: last.cloned(),
        ..SyncOptions::default()
    }
}

/// Merge a held branch into main as a developer does, keeping this text for
/// the file both sides changed. Not pushed.
#[cfg(unix)]
fn merge_held(dev: &Repo, branch: &str, text: &str) {
    dev.fetch("origin", branch).unwrap();
    assert!(dev.git(&["merge", "FETCH_HEAD"]).is_err(), "it collides");
    commit_file(dev, "issue.md", text, "merge what the server held");
}

#[cfg(unix)]
fn tip_of(repo: &Repo, branch: &str) -> Option<String> {
    repo.remote_tip("origin", branch).unwrap()
}

#[test]
#[cfg(unix)]
fn a_held_sync_leaves_the_clone_clean_and_keeps_its_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let mine = collide(tmp.path(), &upstream, &local);

    let report = hold(&local, None);
    let held = report.held.clone().expect("held");
    assert_eq!(held.branch, format!("dit-held/{}", &mine[..12]));
    assert_eq!((held.commits, held.push_error), (1, None));
    assert_eq!(held.paths, [Path::new(".dit/issues/issue.md")]);
    assert_eq!(report.needs_human.len(), 1, "{report:?}");
    assert!(!local.rebase_in_progress());
    assert!(local.is_clean().unwrap());
    assert_eq!(local.head().unwrap(), mine);
    assert_eq!(tip_of(&local, &held.branch), Some(mine));
    assert_eq!(tip_of(&local, "main"), Some(upstream.head().unwrap()));
}

#[test]
#[cfg(unix)]
fn a_held_sync_does_not_rebase_again_until_main_takes_the_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, local_dir) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    let first = hold(&local, None).held.expect("held");

    // A rebase would check the file out again, twice.
    let file = local_dir.join(".dit/issues/issue.md");
    let written = || fs::metadata(&file).unwrap().modified().unwrap();
    let before = written();
    let more = commit_file(&local, "other.md", "later\n", "later save");
    let second = hold(&local, Some(&first)).held.expect("still held");
    assert_eq!(written(), before, "the working tree was not touched");
    assert_eq!(second.branch, first.branch);
    assert_eq!(second.commits, 2);
    assert_eq!(tip_of(&local, &second.branch), Some(more.clone()));

    // A restart forgets what was held: one attempt, the same answer.
    let third = hold(&local, None).held.expect("still held");
    assert_eq!(third, second);
    assert_eq!(local.head().unwrap(), more);
}

#[test]
#[cfg(unix)]
fn merging_the_held_branch_into_main_frees_the_clone() {
    // With and without a save the developer had not seen when they merged.
    for late_save in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
        let mine = collide(tmp.path(), &upstream, &local);
        let held = hold(&local, None).held.expect("held");
        merge_held(&upstream, &held.branch, "both\n");
        upstream.push("origin", "main").unwrap();
        if late_save {
            commit_file(&local, "late.md", "late\n", "late save");
        }

        let report = hold(&local, Some(&held));
        assert_eq!(report.held, None, "{report:?}");
        assert!(report.needs_human.is_empty(), "{report:?}");
        assert_eq!(report.pushed, usize::from(late_save));
        local.fetch("origin", "main").unwrap();
        assert_eq!(local.behind_count("origin", "main").unwrap(), 0);
        assert_eq!(local.rev_list_count("origin/main..HEAD").unwrap(), 0);
        assert!(local.is_ancestor(&mine, "origin/main"), "same commit id");
        let mut subjects = local.log_lines("HEAD", "%s").unwrap();
        let all = subjects.len();
        subjects.sort();
        subjects.dedup();
        assert_eq!(subjects.len(), all, "nothing was applied twice");
        assert_eq!(tip_of(&local, &held.branch), None, "the branch is gone");
        assert!(local.held_marks().unwrap().is_empty());
    }
}

#[test]
#[cfg(unix)]
fn a_held_branch_with_someone_elses_commits_is_never_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    let held = hold(&local, None).held.expect("held");

    // A developer merges the branch, then puts more work on the branch
    // itself and does not merge that.
    merge_held(&upstream, &held.branch, "both\n");
    upstream.push("origin", "main").unwrap();
    let extra = commit_file(&upstream, "extra.md", "unmerged\n", "extra work");
    upstream
        .push_commit_to("origin", &extra, &held.branch)
        .unwrap();

    let report = hold(&local, Some(&held));
    assert_eq!(report.held, None, "the server recovered: {report:?}");
    assert_eq!(tip_of(&local, &held.branch), Some(extra));
    assert!(
        report.notices.iter().any(|n| n.contains(&held.branch)),
        "{report:?}"
    );
    // Said until somebody has dealt with it: a developer merges the rest.
    assert_eq!(hold(&local, None).notices.len(), 1);
    upstream.fetch("origin", "main").unwrap();
    upstream.git(&["merge", "origin/main"]).unwrap();
    upstream.push("origin", "main").unwrap();
    assert!(hold(&local, None).notices.is_empty());
    assert_eq!(tip_of(&local, &held.branch), None);
}

/// An operator threw the clone's commits away while they were held: the
/// branch on the forge is the only place left that has them.
#[test]
#[cfg(unix)]
fn a_held_branch_whose_changes_never_reached_main_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let mine = collide(tmp.path(), &upstream, &local);
    let held = hold(&local, None).held.expect("held");
    local.git(&["reset", "--hard", "origin/main"]).unwrap();

    let report = hold(&local, Some(&held));
    assert_eq!(report.held, None, "{report:?}");
    assert_eq!(tip_of(&local, &held.branch), Some(mine.clone()));
    assert!(
        report.notices.iter().any(|n| n.contains(&held.branch)),
        "{report:?}"
    );

    // Somebody who deletes the branch has dealt with it.
    upstream
        .delete_remote_branch_at("origin", &held.branch, &mine)
        .unwrap();
    assert!(hold(&local, None).notices.is_empty());
    assert_eq!(local.held_marks().unwrap(), []);
}

/// A squash or a cherry-pick makes new commits. The change arrived, so a
/// running loop has to notice that `main` moved and try again.
#[test]
#[cfg(unix)]
fn a_held_sync_tries_again_when_the_remote_moves() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    let held = hold(&local, None).held.expect("held");
    merge_held(&upstream, &held.branch, "local version\n");
    // The same content in one ordinary commit, as a forge's squash makes it.
    upstream.git(&["reset", "--soft", "origin/main"]).unwrap();
    upstream.commit("squash of the held branch").unwrap();
    upstream.push("origin", "main").unwrap();

    let report = hold(&local, Some(&held));
    assert_eq!(report.held, None, "{report:?}");
    assert_eq!(local.head().unwrap(), upstream.head().unwrap());
}

/// The change is in main as another commit with the same patch: nothing is
/// lost with the branch.
#[test]
#[cfg(unix)]
fn a_held_branch_whose_changes_are_all_in_main_is_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    commit_file(&local, "other.md", "a second change\n", "second");
    let held = hold(&local, None).held.expect("held");
    // Take the colliding change back, so everything can be picked as it is.
    commit_file(&upstream, "issue.md", "base\n", "take it back");
    upstream.fetch("origin", &held.branch).unwrap();
    upstream
        .git(&["cherry-pick", "HEAD~2..FETCH_HEAD"])
        .unwrap();
    upstream.push("origin", "main").unwrap();
    local.fetch("origin", "main").unwrap();
    local.git(&["reset", "--hard", "origin/main"]).unwrap();

    let report = hold(&local, Some(&held));
    assert!(report.notices.is_empty(), "{report:?}");
    assert_eq!(tip_of(&local, &held.branch), None);
}

/// The other side took its change back, so the clone catches up without a
/// merge: its commits are replayed, and the old ones are only on the branch.
#[test]
#[cfg(unix)]
fn a_held_branch_with_only_this_clones_commits_goes_when_it_recovers_by_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    let held = hold(&local, None).held.expect("held");
    commit_file(&upstream, "issue.md", "base\n", "take it back");
    upstream.push("origin", "main").unwrap();

    let report = hold(&local, Some(&held));
    assert_eq!((report.held, report.pushed), (None, 1));
    assert!(report.notices.is_empty(), "{:?}", report.notices);
    assert_eq!(tip_of(&local, &held.branch), None);
}

#[test]
#[cfg(unix)]
fn a_stopped_rebase_found_at_the_start_is_undone() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let mine = collide(tmp.path(), &upstream, &local);
    sync::sync(&local, &mut SyncOptions::default()).unwrap();
    assert!(local.rebase_in_progress());

    let report = hold(&local, None);
    assert!(report.held.is_some(), "{report:?}");
    assert!(report.notices.is_empty(), "nothing extra: {report:?}");
    assert!(!local.rebase_in_progress());
    assert!(local.is_clean().unwrap());
    assert_eq!(local.head().unwrap(), mine);
}

/// A person syncs again before finishing the rebase the first sync stopped
/// in: the same files are named again, and nothing is pushed.
#[test]
#[cfg(unix)]
fn a_second_sync_in_a_stopped_clone_names_the_files_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    let first = sync::sync(&local, &mut SyncOptions::default()).unwrap();
    assert!(local.rebase_in_progress());

    let again = sync::sync(&local, &mut SyncOptions::default()).unwrap();
    let paths =
        |r: &sync::SyncReport| -> Vec<_> { r.needs_human.iter().map(|c| c.path.clone()).collect() };
    assert_eq!(paths(&again), paths(&first));
    assert_eq!((again.pulled, again.pushed), (0, 0));

    // Marked as resolved, but the rebase was never continued.
    dit_file(local.root(), "issue.md", "both versions\n");
    local.add(".").unwrap();
    let error = sync::sync(&local, &mut SyncOptions::default()).unwrap_err();
    assert!(matches!(error, VcsError::RebaseUnfinished), "{error}");
    assert!(error.to_string().contains("git rebase --continue"));
    assert!(local.rebase_in_progress(), "left for the person to finish");
}

/// Somebody marked the files resolved but never continued the rebase, and
/// saves went on: those commits are only on the stopped rebase.
#[test]
#[cfg(unix)]
fn a_save_on_top_of_a_stopped_rebase_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    sync::sync(&local, &mut SyncOptions::default()).unwrap();
    let saved = commit_file(&local, "saved.md", "saved\n", "a save");

    let report = hold(&local, None);
    assert!(report.held.is_some(), "{report:?}");
    let kept = format!("refs/dit/undone/{}", &saved[..12]);
    assert_eq!(local.resolve(&kept).unwrap(), saved);
    assert!(
        report.notices.iter().any(|n| n.contains(&kept)),
        "{report:?}"
    );
    // The forge could not be reached at that moment, or nobody looked yet:
    // it is said again until the ref is gone.
    assert_eq!(hold(&local, None).notices, report.notices);
    local.git(&["update-ref", "-d", &kept]).unwrap();
    assert!(hold(&local, None).notices.is_empty());
}

/// git killed in the middle leaves its lock on the index, and then neither
/// the undo nor any save works. A lock is only taken for such a one when a
/// killed writer can have left it, and never when git had filled it: then
/// somebody may still be writing the message of a commit.
#[test]
#[cfg(unix)]
fn only_what_a_killed_git_left_is_removed_and_only_where_nobody_works() {
    let minutes = |n: u64| std::time::SystemTime::now() - std::time::Duration::from_secs(60 * n);
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    dit_vcs::sync(&local, &mut SyncOptions::default()).unwrap();
    assert!(local.rebase_in_progress());
    let lock = local.root().join(".git/index.lock");
    // The copies a merge driver works on are left as well.
    let copy = local.root().join(".merge_file_1LvrC2");
    let leave = |content: &str, made| {
        for file in [&lock, &copy] {
            std::fs::write(file, content).unwrap();
            let file = std::fs::File::options().write(true).open(file).unwrap();
            file.set_modified(made).unwrap();
        }
    };
    let killed = |on_conflict| SyncOptions {
        on_conflict,
        killed_writer: Some((minutes(6), minutes(4))),
        ..hold_opts(None)
    };

    for (content, made, on_conflict) in [
        ("DIRC", minutes(5), OnConflict::Hold),
        ("", minutes(7), OnConflict::Hold),
        ("", minutes(3), OnConflict::Hold),
        ("", minutes(5), OnConflict::Stop),
    ] {
        leave(content, made);
        let result = dit_vcs::sync(&local, &mut killed(on_conflict));
        match on_conflict {
            OnConflict::Hold => assert!(result.is_err(), "{result:?}"),
            // The person here is told what waits for them, and no more.
            OnConflict::Stop => assert!(!result.unwrap().needs_human.is_empty()),
        }
        assert!(lock.exists() && copy.exists(), "{content:?} {made:?}");
    }
    leave("", minutes(5));
    assert!(dit_vcs::sync(&local, &mut hold_opts(None)).is_err());
    assert!(lock.exists(), "no writer was killed");

    let report = dit_vcs::sync(&local, &mut killed(OnConflict::Hold)).unwrap();
    assert!(report.held.is_some(), "{report:?}");
    assert!(!lock.exists() && !copy.exists());
}

/// Some of this clone's own commits were replayed before the stop, one of
/// them by the merge driver: they are all still on the branch, so nothing
/// was made on top and nobody is told to look.
#[test]
#[cfg(unix)]
fn a_partly_replayed_rebase_leaves_nothing_to_look_at() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    // `easy.md` is settled by the driver, everything else is not.
    install_script_driver(
        &local,
        tmp.path(),
        "#!/bin/sh\ncase $5 in *easy.md) echo settled > \"$2\"; exit 0;; esac\nexit 1\n",
    );
    local.git(&["reset", "--hard", "HEAD~1"]).unwrap();
    commit_file(&local, "plain.md", "plain\n", "replays as it is");
    commit_file(&local, "easy.md", "mine\n", "the driver settles it");
    commit_file(&local, "issue.md", "local version\n", "stops");
    commit_file(&upstream, "easy.md", "theirs\n", "theirs");
    upstream.push("origin", "main").unwrap();
    let before = local.head().unwrap();

    let report = hold(&local, None);
    assert!(report.held.is_some(), "{report:?}");
    assert!(report.notices.is_empty(), "{report:?}");
    assert_eq!(local.head().unwrap(), before);
}

#[test]
#[cfg(unix)]
fn a_rebase_that_fails_without_a_conflict_is_undone_and_not_held() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    install_script_driver(&local, tmp.path(), "#!/bin/sh\nexit 0\n");
    commit_file(&upstream, "theirs.md", "theirs\n", "remote edit");
    upstream.push("origin", "main").unwrap();
    let mine = commit_file(&local, "mine.md", "mine\n", "local edit");
    // git stops halfway: it cannot sign the commit it makes.
    local.git(&["config", "commit.gpgsign", "true"]).unwrap();
    local
        .git(&["config", "gpg.program", "/usr/bin/false"])
        .unwrap();

    let failed = sync::sync(&local, &mut hold_opts(None)).unwrap_err();
    assert!(matches!(failed, VcsError::Git { .. }), "{failed}");
    assert!(!local.rebase_in_progress(), "saving must go on working");
    assert!(local.is_clean().unwrap());
    assert_eq!(local.head().unwrap(), mine);
    assert!(!local
        .git(&["ls-remote", "origin"])
        .unwrap()
        .contains("dit-held"));
}

#[test]
#[cfg(unix)]
fn a_held_branch_the_remote_refuses_is_reported_not_forced() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, bare, local, _) = workspace_with_remote(tmp.path());
    let mine = collide(tmp.path(), &upstream, &local);
    let first = hold(&local, None).held.expect("held");

    let hook = bare.join("hooks/pre-receive");
    write(
        &hook,
        "#!/bin/sh\nwhile read -r _ _ ref; do case $ref in refs/heads/dit-held/*) exit 1;; esac; done\n",
    );
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    commit_file(&local, "other.md", "later\n", "later save");
    let second = hold(&local, Some(&first)).held.expect("held");
    let why = second.push_error.expect("the refusal is reported");
    assert!(why.starts_with("the forge does not accept"), "{why}");
    assert!(why.contains("pre-receive"), "git's own words follow: {why}");
    // The mark is what the forge has, not what this clone has.
    assert_eq!(tip_of(&local, &first.branch), Some(mine.clone()));
    let id = first.branch.trim_start_matches("dit-held/").to_owned();
    assert_eq!(local.held_marks().unwrap(), [(id, mine)]);

    // The refusal ends, and the next sync sends what waited.
    fs::remove_file(&hook).unwrap();
    let third = hold(&local, Some(&first)).held.expect("held");
    assert_eq!(third.push_error, None);
    assert_eq!(tip_of(&local, &first.branch), Some(local.head().unwrap()));
}

#[test]
#[cfg(unix)]
fn a_held_branch_someone_else_moved_is_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    let held = hold(&local, None).held.expect("held");
    upstream.fetch("origin", &held.branch).unwrap();
    upstream
        .git(&["checkout", "-b", "held", "FETCH_HEAD"])
        .unwrap();
    let theirs = commit_file(&upstream, "extra.md", "theirs\n", "extra work");
    upstream
        .push_commit_to("origin", &theirs, &held.branch)
        .unwrap();

    commit_file(&local, "other.md", "later\n", "later save");
    let next = hold(&local, Some(&held)).held.expect("held");
    let why = next.push_error.expect("the refusal is reported");
    assert!(why.starts_with("someone else added changes"), "{why}");
    assert_eq!(tip_of(&local, &held.branch), Some(theirs));
}

/// Closing a pull request can delete its branch on the forge.
#[test]
#[cfg(unix)]
fn a_held_branch_deleted_before_it_was_merged_is_pushed_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    let mine = collide(tmp.path(), &upstream, &local);
    let held = hold(&local, None).held.expect("held");
    upstream
        .delete_remote_branch_at("origin", &held.branch, &mine)
        .unwrap();

    assert!(hold(&local, Some(&held)).held.is_some());
    assert_eq!(tip_of(&local, &held.branch), Some(mine));
}

/// The guard is the workspace's write lock: no writer may see the rebase.
/// The guard here also saves the moment it is let go, as a waiting writer
/// would, and that save must reach the held branch.
#[test]
#[cfg(unix)]
fn the_guard_is_held_until_the_rebase_is_undone() {
    struct Guard<'a> {
        repo: &'a Repo,
        seen: &'a std::cell::RefCell<Vec<bool>>,
    }
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            let mut seen = self.seen.borrow_mut();
            seen.push(self.repo.rebase_in_progress());
            let name = format!("save-{}.md", seen.len());
            commit_file(self.repo, &name, "saved\n", "a waiting save");
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let (upstream, _bare, local, _) = workspace_with_remote(tmp.path());
    collide(tmp.path(), &upstream, &local);
    // Both undos: of a rebase found stopped, and of the sync's own.
    sync::sync(&local, &mut SyncOptions::default()).unwrap();
    let seen = std::cell::RefCell::new(Vec::new());
    let report = sync::sync_guarded(&local, &mut hold_opts(None), || {
        Ok(Guard {
            repo: &local,
            seen: &seen,
        })
    })
    .unwrap();

    assert_eq!(*seen.borrow(), [false, false]);
    let held = report.held.expect("held");
    assert_eq!(held.commits, 3, "the edit and two saves");
    assert_eq!(tip_of(&local, &held.branch), Some(local.head().unwrap()));
}

/// git reads `*`, `[` and a leading `:` in a path as a pattern, and on macOS
/// it composes a name on its command line only.
#[test]
fn a_commit_of_paths_takes_each_name_literally() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    write(&tmp.path().join("seed.md"), "seed\n");
    repo.add(".").unwrap();
    repo.commit("seed").unwrap().unwrap();
    write(&tmp.path().join("a1.md"), "not mine\n");
    // Windows has no `:` in a file name.
    let colon = if cfg!(windows) { "b.md" } else { ":b.md" };
    let odd = ["a[1].md", colon, "cafe\u{301}.md", "with space.md"];
    for name in odd {
        write(&tmp.path().join(name), "one\n");
    }
    let paths = odd.map(str::to_owned);
    repo.commit_paths(repo.head().ok().as_deref(), &paths, "odd names", None)
        .unwrap()
        .unwrap();
    let mine = repo.changed_paths("HEAD~1", "HEAD").unwrap();
    assert_eq!(mine.len(), odd.len(), "{mine:?}");
    assert!(!mine.contains(&"a1.md".to_owned()), "{mine:?}");
    assert!(repo.older_than_head(Some(&paths)).unwrap().is_empty());

    for name in odd {
        fs::remove_file(tmp.path().join(name)).unwrap();
    }
    repo.commit_paths(repo.head().ok().as_deref(), &paths, "gone", None)
        .unwrap()
        .unwrap();
    assert_eq!(repo.changed_paths("HEAD~1", "HEAD").unwrap().len(), 4);
    assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), "?? a1.md");
}

/// More paths than one command line holds on every system.
#[test]
fn a_commit_of_very_many_paths_is_one_commit_of_all_of_them() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    let long = "x".repeat(180);
    let paths: Vec<String> = (0..700).map(|n| format!("{long}/{n:04}.md")).collect();
    for path in &paths {
        write(&tmp.path().join(path), "one\n");
    }
    write(&tmp.path().join("other.md"), "staged\n");
    repo.add("other.md").unwrap();
    repo.commit_paths(repo.head().ok().as_deref(), &paths, "many", None)
        .unwrap()
        .unwrap();
    assert_eq!(repo.ls_tree(".").unwrap().len(), paths.len());
    assert!(repo.older_than_head(Some(&paths)).unwrap().is_empty());
    assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), "A  other.md");
}

/// An old version can come from either side of a merge.
#[test]
fn a_version_from_before_a_merge_is_old() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(tmp.path());
    let commit = |text: &str| {
        write(&tmp.path().join("a.md"), text);
        repo.add("a.md").unwrap();
        repo.commit(text).unwrap().unwrap()
    };
    commit("base\n");
    repo.git(&["switch", "-q", "-c", "side"]).unwrap();
    commit("side\n");
    repo.git(&["switch", "-q", "main"]).unwrap();
    commit("ours\n");
    repo.git(&["merge", "-q", "-X", "theirs", "side"]).unwrap();
    let old = |text: &str| {
        write(&tmp.path().join("a.md"), text);
        !repo
            .older_than_head(Some(&["a.md".to_owned()]))
            .unwrap()
            .is_empty()
    };
    assert!(old("base\n") && old("ours\n"));
    assert!(!old("side\n"), "what HEAD has");
    assert!(!old("an edit\n"));
}

/// A revision can come from a file in the repository: the commit a code map
/// was checked against, or the `rev:` of a code root. `--output=` makes git
/// empty the file it names.
#[test]
fn a_revision_from_a_file_is_never_an_option() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = hermetic_repo(&tmp.path().join("r"));
    write(&repo.root().join("a.md"), "one\n");
    repo.add(".").unwrap();
    repo.commit("seed").unwrap().unwrap();
    let hostile = format!("--output={}/victim", tmp.path().display());
    let victims = ["victim..HEAD", "victim:a.md", "victim"].map(|name| tmp.path().join(name));
    for victim in &victims {
        write(victim, "precious\n");
    }
    let _ = repo.commits_touching_since(&hostile, "a.md");
    let _ = repo.show_text(&format!("{hostile}:a.md"));
    let _ = repo.ls_tree_at(&hostile, ".");
    let _ = dit_vcs::walk_field_events(&repo, Some(&hostile), dit_model::DataLayout::Root);
    let _ = repo.commit_paths(Some(&hostile), &["a.md".to_owned()], "x", None);
    for victim in &victims {
        let text = fs::read_to_string(victim).unwrap();
        assert_eq!(text, "precious\n", "{}", victim.display());
    }
    assert_eq!(repo.commits_touching_since("HEAD", "a.md").unwrap(), 0);
    assert_eq!(repo.show_text("HEAD:a.md").unwrap(), "one");
}
