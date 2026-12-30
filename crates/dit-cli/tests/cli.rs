//! End-to-end CLI tests: every one runs the real `dit` binary against a
//! real temporary workspace, the same path a user's shell takes. The
//! alternative — calling library functions — would test the facade again,
//! which `dit-core`'s own tests already do; what only this file can catch
//! is the argument parsing, exit codes and stdout that make a CLI usable.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Output};

/// Run the real binary in `cwd`, with DIT_ME stripped so tests never inherit
/// the calling shell's alias.
fn dit(cwd: &Path, args: &[&str]) -> Output {
    command(cwd).args(args).output().unwrap()
}

/// The binary in `cwd`, isolated from the person running the tests: no
/// alias, no workspace named by the shell, and a config directory of its
/// own — `dit init` registers what it creates, and that list must never be
/// the real `~/.config/dit`. One config per `cwd`, so the commands of one
/// test share a list and different tests do not.
fn command(cwd: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dit"));
    cmd.current_dir(cwd)
        .env_remove("DIT_ME")
        .env_remove("DIT_WORKSPACE")
        .env("XDG_CONFIG_HOME", config_home(cwd));
    cmd
}

fn config_home(cwd: &Path) -> std::path::PathBuf {
    static BASE: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let base = BASE.get_or_init(|| tempfile::tempdir().unwrap());
    let key: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    base.path().join(key)
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// The short ref out of `issue new` output, which prints `#N <short> <title>`
/// once the workspace numbers issues (ADR 0007) and `<short> <title>` when
/// it does not.
fn short_of(o: &Output) -> String {
    let text = stdout(o);
    let mut words = text.split_whitespace();
    let first = words.next().unwrap().to_owned();
    if first.starts_with('#') {
        words.next().unwrap().to_owned()
    } else {
        first
    }
}

#[test]
fn init_new_list_and_show_form_the_basic_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let init = dit(tmp.path(), &["init"]);
    assert!(init.status.success(), "{}", stderr(&init));
    assert!(
        tmp.path().join("README.md").exists(),
        "init writes a README"
    );
    // Init says where the files went — the layout must never be a surprise.
    assert!(stdout(&init).contains("layout: root"), "{}", stdout(&init));

    let new = dit(
        tmp.path(),
        &[
            "--me", "farid", "issue", "new", "Login", "timeout", "--kind", "bug", "--status",
            "todo", "-P", "p1", "-l", "auth",
        ],
    );
    assert!(new.status.success(), "{}", stderr(&new));
    assert!(
        stdout(&new).starts_with("#1 "),
        "the first issue is #1: {}",
        stdout(&new)
    );
    let short = short_of(&new);
    assert_eq!(short.len(), 7, "the created issue's short ref is printed");

    let list = dit(tmp.path(), &["list", "status", "=", "todo"]);
    assert!(stdout(&list).contains("Login timeout"));
    assert!(stdout(&list).contains("#1"), "{}", stdout(&list));

    // #N is a first-class reference, not just display sugar.
    let by_number = dit(tmp.path(), &["issue", "show", "#1"]);
    assert!(by_number.status.success(), "{}", stderr(&by_number));
    assert!(stdout(&by_number).contains("status: todo"));
    assert!(stdout(&by_number).contains("priority: p1"));
    assert!(
        stdout(&by_number).contains(&format!("ref: {short}")),
        "show names the permanent ref behind the number: {}",
        stdout(&by_number)
    );

    // Every write was committed: the tree the user sees is clean.
    assert!(stdout(&dit(tmp.path(), &["status"])).contains("(clean)"));
}

#[test]
fn set_comment_and_history_are_all_visible_afterwards() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let new = dit(tmp.path(), &["--me", "farid", "issue", "new", "Crash"]);
    let short = short_of(&new);

    let set = dit(
        tmp.path(),
        &[
            "--me",
            "budi",
            "issue",
            "set",
            &short,
            "status=in_progress",
            "labels=auth,login",
        ],
    );
    assert!(set.status.success(), "{}", stderr(&set));
    assert!(dit(
        tmp.path(),
        &[
            "--me",
            "budi",
            "issue",
            "comment",
            &short,
            "Reproduced on 3G."
        ]
    )
    .status
    .success());

    let show = stdout(&dit(tmp.path(), &["issue", "show", &short]));
    assert!(show.contains("status: in_progress"), "{show}");
    assert!(show.contains("auth, login"), "{show}");
    assert!(show.contains("Reproduced on 3G."), "{show}");
    assert!(
        show.contains("status: todo -> in_progress  (budi)"),
        "history names the actor: {show}"
    );
}

#[test]
fn doctor_passes_on_a_fresh_init() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let doctor = dit(tmp.path(), &["doctor"]);
    assert!(
        doctor.status.success(),
        "{}{}",
        stdout(&doctor),
        stderr(&doctor)
    );
    assert!(
        stdout(&doctor).contains("[ ok  ] merge-driver"),
        "{}",
        stdout(&doctor)
    );
    assert!(
        stdout(&doctor).contains("[ ok  ] cache-ignored"),
        "{}",
        stdout(&doctor)
    );
}

#[test]
fn an_unknown_reference_is_an_error_not_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let show = dit(tmp.path(), &["issue", "show", "nope"]);
    assert_eq!(show.status.code(), Some(2));
    assert!(stderr(&show).contains("no issue matches"));
}

#[test]
fn a_bad_field_name_names_the_offender() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let set = dit(tmp.path(), &["issue", "set", "01K3MA1", "colr=red"]);
    assert_eq!(set.status.code(), Some(2));
    assert!(
        stderr(&set).contains("unknown field `colr`"),
        "{}",
        stderr(&set)
    );
}

#[test]
fn the_merge_driver_leaves_conflict_markers_not_a_silent_winner() {
    let tmp = tempfile::tempdir().unwrap();
    // Both sides rewrote the same body line differently — the one conflict
    // no policy can pick a winner for, so the driver must fall back to
    // markers. (A same-field frontmatter clash alone is auto-resolved by
    // commit order, which is the point of the driver.)
    let base = tmp.path().join("base.md");
    let ours = tmp.path().join("ours.md");
    let theirs = tmp.path().join("theirs.md");
    std::fs::write(&base, "---\nstatus: todo\n---\nfirst\nsecond\nthird\n").unwrap();
    std::fs::write(&ours, "---\nstatus: todo\n---\nfirst\nours-line\nthird\n").unwrap();
    std::fs::write(
        &theirs,
        "---\nstatus: todo\n---\nfirst\ntheirs-line\nthird\n",
    )
    .unwrap();

    let run = dit(
        tmp.path(),
        &[
            "merge-driver",
            base.to_str().unwrap(),
            ours.to_str().unwrap(),
            theirs.to_str().unwrap(),
            "7",
            ".dit/issues/2026/08/x/issue.md",
        ],
    );
    assert_eq!(run.status.code(), Some(1), "a conflict exits 1");
    let merged = std::fs::read_to_string(&ours).unwrap();
    assert!(merged.contains("<<<<<<<"), "markers are written: {merged}");
    assert!(merged.contains("ours-line"), "ours is inside the markers");
    assert!(
        merged.contains("theirs-line"),
        "theirs is inside the markers"
    );
}

#[test]
fn reindex_rebuilds_after_the_cache_is_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let new = dit(tmp.path(), &["--me", "farid", "issue", "new", "Gone"]);
    let short = short_of(&new);

    std::fs::remove_file(tmp.path().join(".dit-cache/index.sqlite")).unwrap();
    // Opening self-heals a missing cache before the first read (the upgrade
    // path), so the show already answers; the explicit reindex below stays
    // covered for its own sake.
    assert!(dit(tmp.path(), &["issue", "show", &short]).status.success());

    let reindex = dit(tmp.path(), &["reindex"]);
    assert!(reindex.status.success(), "{}", stderr(&reindex));
    assert!(
        stdout(&reindex).contains("1 issues"),
        "{}",
        stdout(&reindex)
    );
    assert!(dit(tmp.path(), &["issue", "show", &short]).status.success());
}

/// Start `dit ui` in `cwd` on a free port and wait until it answers an
/// unauthenticated request with 401 — the same gate the browser hits. The
/// opener is skipped automatically because the test's stdout is a pipe.
fn start_ui(cwd: &Path) -> (std::process::Child, u16) {
    start_ui_with(cwd, &[])
}

fn start_ui_with(cwd: &Path, extra: &[&str]) -> (std::process::Child, u16) {
    // Reserve a free port, then hand it to the server.
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let mut child = command(cwd)
        .args(["ui", "--port", &port.to_string()])
        .args(extra)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if http_get(port, "/api/workspaces", None).starts_with("HTTP/1.1 401") {
            return (child, port);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("`dit ui` never answered on port {port}");
}

fn http_get(port: u16, path: &str, token: Option<&str>) -> String {
    use std::io::{Read, Write};
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Connection: close\r\n\r\n");
    let mut buf = String::new();
    if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
        if stream.write_all(request.as_bytes()).is_ok() {
            let _ = stream.read_to_string(&mut buf);
        }
    }
    buf
}

/// Outside any workspace, `dit ui` still serves (ADR 0028): the list is
/// empty and the page offers to create the first workspace.
#[test]
fn ui_outside_a_workspace_serves_an_empty_list() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut child, port) = start_ui(tmp.path());
    let token = std::fs::read_to_string(config_home(tmp.path()).join("dit/server-token")).unwrap();
    let list = http_get(port, "/api/workspaces", Some(token.trim()));
    let _ = child.kill();
    let _ = child.wait();
    assert!(list.starts_with("HTTP/1.1 200"), "{list}");
    assert!(list.contains("\"workspaces\":[]"), "{list}");
}

/// `dit ui --all` serves every workspace wherever it runs (ADR 0029): the
/// menu bar app starts it from a home folder that may well be a git
/// repository, which plain `dit ui` would open as that repository's code map.
#[test]
fn ui_all_serves_every_workspace_even_inside_a_plain_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let code = tmp.path().join("dotfiles");
    std::fs::create_dir_all(&code).unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&code)
        .status()
        .unwrap()
        .success());
    let at = tmp.path().join("DIT");
    let made = dit(
        &code,
        &["workspace", "new", "acme", "--at", at.to_str().unwrap()],
    );
    assert!(made.status.success(), "{}", stderr(&made));
    let token_file = config_home(&code).join("dit/server-token");

    // Plain `dit ui` here is the repository's code map: no workspace list.
    let (mut child, port) = start_ui_code_map(&code);
    let token = std::fs::read_to_string(code.join(".dit/code/server-token")).unwrap_or_default();
    let list = http_get(port, "/api/workspaces", Some(token.trim()));
    let _ = child.kill();
    let _ = child.wait();
    assert!(list.starts_with("HTTP/1.1 404"), "{list}");

    let (mut child, port) = start_ui_with(&code, &["--all"]);
    let token = std::fs::read_to_string(&token_file).unwrap();
    let list = http_get(port, "/api/workspaces", Some(token.trim()));
    let status = http_get(port, "/w/acme/api/status", Some(token.trim()));
    let _ = child.kill();
    let _ = child.wait();
    assert!(list.contains("\"name\":\"acme\""), "{list}");
    assert!(status.starts_with("HTTP/1.1 200"), "{status}");
}

/// The menu bar app runs `dit ui --all --stop-with-parent`: if the app is
/// killed, the server must not live on, orphaned, holding the port.
#[test]
#[cfg(unix)]
fn a_server_started_with_stop_with_parent_stops_when_its_parent_dies() {
    let tmp = tempfile::tempdir().unwrap();
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    // A parent that starts the server and lives until the test closes its
    // stdin — then dies, at a moment the test chooses rather than a guess.
    let mut parent = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!(
            "\"$0\" ui --all --stop-with-parent --port {port} >/dev/null 2>&1 & read _"
        ))
        .arg(env!("CARGO_BIN_EXE_dit"))
        .current_dir(tmp.path())
        .env("XDG_CONFIG_HOME", config_home(tmp.path()))
        .env_remove("DIT_WORKSPACE")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut up = false;
    for _ in 0..200 {
        if http_get(port, "/api/workspaces", None).starts_with("HTTP/1.1 401") {
            up = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(up, "the server started");
    drop(parent.stdin.take());
    parent.wait().unwrap();
    // Within a few seconds of the parent's death, the port is free.
    let mut gone = false;
    for _ in 0..80 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(gone, "the server outlived its parent on port {port}");
}

/// Start plain `dit ui` in a repository that is not a workspace, and wait
/// for its code map to answer.
fn start_ui_code_map(cwd: &Path) -> (std::process::Child, u16) {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let mut child = command(cwd)
        .args(["ui", "--port", &port.to_string()])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if http_get(port, "/api/status", None).starts_with("HTTP/1.1 401") {
            return (child, port);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("`dit ui` never answered on port {port}");
}

/// `dit ui` inside a workspace registers it and serves it at `/w/<name>/`,
/// behind the token.
#[test]
fn ui_serves_the_workspace_over_http() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let (mut child, port) = start_ui(tmp.path());
    let token = std::fs::read_to_string(config_home(tmp.path()).join("dit/server-token")).unwrap();
    let current = stdout(&dit(tmp.path(), &["workspace", "current"]));
    let name = current
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned();
    let unauthenticated = http_get(port, &format!("/w/{name}/api/status"), None);
    let status = http_get(port, &format!("/w/{name}/api/status"), Some(token.trim()));
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        unauthenticated.starts_with("HTTP/1.1 401"),
        "{unauthenticated}"
    );
    assert!(status.starts_with("HTTP/1.1 200"), "{name}: {status}");
}

#[test]
fn init_can_tuck_everything_under_dot_for_guest_repos() {
    let tmp = tempfile::tempdir().unwrap();
    let init = dit(tmp.path(), &["init", "--layout", "dotdir"]);
    assert!(init.status.success(), "{}", stderr(&init));
    assert!(
        stdout(&init).contains("layout: dotdir"),
        "{}",
        stdout(&init)
    );
    assert!(
        tmp.path().join(".dit/issues").is_dir(),
        "content lives under .dit/"
    );
    assert!(
        !tmp.path().join("issues").exists(),
        "no issues/ colonizes the guest tree root"
    );

    let new = dit(tmp.path(), &["issue", "new", "Hidden"]);
    assert!(new.status.success(), "{}", stderr(&new));
    let show = dit(tmp.path(), &["issue", "show", "#1"]);
    assert!(show.status.success(), "{}", stderr(&show));
}

#[test]
fn a_template_seeds_the_body_and_the_names_are_listable() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);

    let list = dit(tmp.path(), &["templates", "list"]);
    assert!(list.status.success(), "{}", stderr(&list));
    let names = stdout(&list);
    for expected in ["default", "bug", "story", "spike", "question"] {
        assert!(names.contains(expected), "templates list: {names}");
    }

    // A question is born into the answerer's lane, so `dit ready` never
    // offers it to an agent as work (proposal Part 2, N4.3).
    let question = dit(
        tmp.path(),
        &[
            "--me",
            "farid",
            "issue",
            "new",
            "Tidy the units first?",
            "--template",
            "question",
            "--lane",
            "david",
        ],
    );
    assert!(question.status.success(), "{}", stderr(&question));
    let shown = dit(tmp.path(), &["issue", "show", &short_of(&question)]);
    assert!(stdout(&shown).contains("## Ask"), "{}", stdout(&shown));
    assert!(
        stdout(&shown).contains("## Recommendation"),
        "{}",
        stdout(&shown)
    );

    let new = dit(
        tmp.path(),
        &["issue", "new", "Crash", "on", "save", "--template", "bug"],
    );
    assert!(new.status.success(), "{}", stderr(&new));
    let show = dit(tmp.path(), &["issue", "show", &short_of(&new)]);
    assert!(
        stdout(&show).contains("Steps to reproduce"),
        "the bug template's sections seed the body: {}",
        stdout(&show)
    );

    let missing = dit(tmp.path(), &["issue", "new", "X", "--template", "nope"]);
    assert_eq!(
        missing.status.code(),
        Some(2),
        "a missing template is a you-asked-for-something-absent exit"
    );
}

#[test]
fn docs_build_writes_the_index_readme_exactly_like_the_adr_says() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    dit(tmp.path(), &["--me", "farid", "issue", "new", "First"]);
    dit(tmp.path(), &["--me", "farid", "issue", "new", "Second"]);

    let build = dit(tmp.path(), &["docs", "build", "--index"]);
    assert!(build.status.success(), "{}", stderr(&build));
    let readme = std::fs::read_to_string(tmp.path().join("issues/README.md")).unwrap();
    assert!(
        readme.starts_with("<!-- generated by dit"),
        "the marker leads: {readme}"
    );
    assert!(readme.contains("#1"), "{readme}");
    assert!(readme.contains("[First]("), "{readme}");

    // A second build is a no-op, not a churn commit.
    let again = dit(tmp.path(), &["docs", "build", "--index"]);
    assert!(
        stdout(&again).contains("already current"),
        "{}",
        stdout(&again)
    );
    assert!(stdout(&dit(tmp.path(), &["status"])).contains("(clean)"));

    let no_flag = dit(tmp.path(), &["docs", "build"]);
    assert_eq!(no_flag.status.code(), Some(2));
}

#[test]
fn migrate_layout_moves_a_dotdir_workspace_and_keeps_everything_readable() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init", "--layout", "dotdir"]);
    let new = dit(tmp.path(), &["--me", "farid", "issue", "new", "Carried"]);
    let short = short_of(&new);
    assert!(dit(
        tmp.path(),
        &["--me", "budi", "issue", "comment", "#1", "Still here."],
    )
    .status
    .success());

    let migrate = dit(tmp.path(), &["migrate-layout", "root"]);
    assert!(migrate.status.success(), "{}", stderr(&migrate));
    assert!(
        stdout(&migrate).contains("dotdir -> root"),
        "{}",
        stdout(&migrate)
    );
    assert!(
        tmp.path().join("issues").is_dir(),
        "content moved to the tree root"
    );

    // The issue, its comment and its history survive the move.
    let show = dit(tmp.path(), &["issue", "show", &short]);
    assert!(show.status.success(), "{}", stderr(&show));
    assert!(stdout(&show).contains("Still here."), "{}", stdout(&show));
    assert!(
        stdout(&show).contains("ref:"),
        "the numbered handle still resolves to the same issue"
    );
    assert!(stdout(&dit(tmp.path(), &["status"])).contains("(clean)"));

    // And the workspace keeps working in its new shape: the next issue is
    // created under the visible root, and the old home is gone.
    assert!(dit(tmp.path(), &["issue", "new", "After"]).status.success());
    let after = dit(tmp.path(), &["issue", "show", "#2"]);
    assert!(after.status.success(), "{}", stderr(&after));
    assert!(
        !tmp.path().join(".dit/issues").exists(),
        "the dotdir content root is gone, not left behind as a fork"
    );
}

#[test]
fn renumber_backfills_legacy_issues_without_moving_existing_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    assert!(dit(tmp.path(), &["--me", "farid", "issue", "new", "Kept"])
        .status
        .success());

    // Two "legacy" issues: the workspace spent time on `on-merge`, where
    // issues wait for the bot. Flip the policy by editing config, the way a
    // user without the settings panel would.
    let config = tmp.path().join(".dit/config.yaml");
    let git = |msg: &str| {
        let _ = Command::new("git")
            .args(["add", ".dit"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", msg])
            .current_dir(tmp.path())
            .output()
            .unwrap()
    };
    std::fs::write(
        &config,
        "schema_version: 1\nlayout: root\nnumbering: on-merge\n",
    )
    .unwrap();
    assert!(git("switch to on-merge").status.success());
    assert!(dit(tmp.path(), &["issue", "new", "Legacy older"])
        .status
        .success());
    assert!(dit(tmp.path(), &["issue", "new", "Legacy newer"])
        .status
        .success());
    std::fs::write(
        &config,
        "schema_version: 1\nlayout: root\nnumbering: local\n",
    )
    .unwrap();
    assert!(git("switch back to local").status.success());

    // Doctor points at the way out first.
    assert!(
        stdout(&dit(tmp.path(), &["doctor"])).contains("dit renumber"),
        "the warn names the command"
    );

    let r = dit(tmp.path(), &["renumber"]);
    assert!(r.status.success(), "{}", stderr(&r));
    assert!(
        stdout(&r).contains("assigned 2 number(s)"),
        "{}",
        stdout(&r)
    );

    // #1 keeps pointing where it always did; the legacy pair lands after it
    // in creation order.
    assert!(stdout(&dit(tmp.path(), &["issue", "show", "#1"])).contains("Kept"));
    assert!(stdout(&dit(tmp.path(), &["issue", "show", "#2"])).contains("Legacy older"),);
    assert!(stdout(&dit(tmp.path(), &["issue", "show", "#3"])).contains("Legacy newer"),);

    // Idempotent, and the whole backfill is one clean commit.
    assert!(
        stdout(&dit(tmp.path(), &["renumber"])).contains("nothing to do"),
        "a second run has nothing to do"
    );
    assert!(stdout(&dit(tmp.path(), &["status"])).contains("(clean)"));
}

/// `dit ai init` outside a workspace is refused, names the command that makes
/// one, and leaves nothing behind — not a guide, not a `.dit-cache/`.
#[test]
fn ai_init_outside_a_workspace_is_refused_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .output()
            .unwrap()
    };
    git(&["init", "-q"]);
    std::fs::write(tmp.path().join("CLAUDE.md"), "# rules\n").unwrap();

    let out = dit(tmp.path(), &["ai", "init"]);
    assert!(!out.status.success());
    let said = format!("{}{}", stdout(&out), stderr(&out));
    assert!(said.contains("dit init"), "{said}");
    assert!(said.contains("--ai"), "{said}");
    assert!(said.contains("dit -W <workspace> ai init"), "{said}");
    assert!(!tmp.path().join("docs/dit-for-agents.md").exists());
    assert!(!tmp.path().join("CLAUDE.local.md").exists());
    assert!(
        !tmp.path().join(".dit-cache").exists(),
        "no cache left behind"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap(),
        "# rules\n"
    );
}

/// `dit init --ai` makes the workspace and installs the agent guide in one
/// step: the workspace first, so the guide describes something that exists.
#[test]
fn init_with_ai_creates_the_workspace_and_installs_the_guide() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("CLAUDE.md"), "# rules\n").unwrap();
    let out = dit(tmp.path(), &["init", "--ai"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(tmp.path().join(".dit/config.yaml").exists());
    assert!(tmp.path().join("docs/dit-for-agents.md").exists());
    let claude = std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap();
    assert!(claude.starts_with("# rules\n"), "{claude}");
    assert!(
        claude.contains("Never edit an issue file by hand"),
        "{claude}"
    );
}

#[test]
fn ai_spec_prints_a_topic_and_names_the_topics_it_does_not_know() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let morse = dit(tmp.path(), &["ai", "spec", "morse"]);
    assert!(morse.status.success(), "{}", stderr(&morse));
    assert!(stdout(&morse).contains("dit-morse"), "{}", stdout(&morse));

    let bad = dit(tmp.path(), &["ai", "spec", "nonsense"]);
    assert!(!bad.status.success());
    let said = format!("{}{}", stdout(&bad), stderr(&bad));
    assert!(
        said.contains("issues") && said.contains("flow") && said.contains("morse"),
        "{said}"
    );
}

/// Document templates from the terminal (ADR 0031): list the kinds, make a
/// page placed by its stage, and never overwrite one.
#[test]
fn docs_new_makes_a_page_from_a_template_at_its_stage_folder() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let list = dit(tmp.path(), &["docs", "templates"]);
    assert!(list.status.success(), "{}", stderr(&list));
    for id in [
        "brd",
        "prd",
        "fsd",
        "business-flow",
        "data-model",
        "release-notes",
    ] {
        assert!(
            stdout(&list).contains(id),
            "{id} missing:\n{}",
            stdout(&list)
        );
    }

    let made = dit(tmp.path(), &["docs", "new", "prd", "Checkout", "v2"]);
    assert!(made.status.success(), "{}", stderr(&made));
    assert_eq!(stdout(&made).trim(), "docs/business/checkout-v2.md");
    let page = std::fs::read_to_string(tmp.path().join("docs/business/checkout-v2.md")).unwrap();
    assert!(page.contains("# Checkout v2"), "{page}");

    let again = dit(tmp.path(), &["docs", "new", "prd", "Checkout", "v2"]);
    assert!(!again.status.success());
    assert!(
        stderr(&again).contains("already exists"),
        "{}",
        stderr(&again)
    );
    let unknown = dit(tmp.path(), &["docs", "new", "memo", "Anything"]);
    assert_eq!(unknown.status.code(), Some(2), "{}", stderr(&unknown));
}

#[test]
fn relations_path_and_hubs_answer_from_the_command_line() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let new = |title: &str| {
        let o = dit(
            tmp.path(),
            &["--me", "farid", "issue", "new", title, "--status", "todo"],
        );
        assert!(o.status.success(), "{}", stderr(&o));
        short_of(&o)
    };
    let api = new("Session API");
    let page = new("Login page");
    let tests = new("Login tests");
    for (who, on) in [(&page, &api), (&tests, &page)] {
        let o = dit(
            tmp.path(),
            &[
                "--me",
                "farid",
                "issue",
                "set",
                who,
                &format!("blocked_by={on}"),
            ],
        );
        assert!(o.status.success(), "{}", stderr(&o));
    }

    let show = stdout(&dit(tmp.path(), &["issue", "show", &page]));
    assert!(show.contains("-- relations --"), "{show}");
    assert!(
        show.contains("blocked by") && show.contains("Session API"),
        "{show}"
    );
    assert!(
        show.contains("blocks") && show.contains("Login tests"),
        "{show}"
    );

    let related = stdout(&dit(tmp.path(), &["issue", "related", &page]));
    assert!(related.contains("is blocked by"), "{related}");
    assert!(related.contains("3 issue(s)"), "{related}");

    let path = stdout(&dit(tmp.path(), &["issue", "path", &tests, &api]));
    let lines: Vec<&str> = path.lines().collect();
    assert_eq!(lines.len(), 3, "{path}");
    assert!(lines[1].contains("waits on (blocked_by)") && lines[1].contains("Login page"));
    assert!(lines[2].contains("Session API"), "{path}");

    let hubs = stdout(&dit(tmp.path(), &["issue", "hubs"]));
    let first = hubs.lines().nth(1).unwrap_or_default();
    assert!(
        first.contains("Session API"),
        "the API blocks the most: {hubs}"
    );
    assert!(
        first.trim_start().starts_with('2'),
        "two issues wait on it: {hubs}"
    );
}

#[test]
fn a_listing_that_shows_fewer_than_match_says_how_many_match() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    for title in ["First", "Second", "Third"] {
        assert!(dit(tmp.path(), &["--me", "farid", "issue", "new", title])
            .status
            .success());
    }
    let all = stdout(&dit(tmp.path(), &["list"]));
    assert!(all.trim_end().ends_with("3 issues"), "{all}");

    let some = stdout(&dit(
        tmp.path(),
        &["list", "ORDER", "BY", "created", "LIMIT", "2"],
    ));
    assert!(some.contains("2 of 3 issues"), "{some}");
    assert!(
        !some.contains("a listing shows"),
        "an asked-for LIMIT needs no hint: {some}"
    );
}

#[test]
fn ai_init_in_a_code_repository_points_it_at_the_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("tracker");
    std::fs::create_dir_all(&ws).unwrap();
    let init = dit(&ws, &["init"]);
    assert!(init.status.success(), "{}", stderr(&init));
    let code = tmp.path().join("code");
    std::fs::create_dir_all(&code).unwrap();
    assert!(Command::new("git")
        .arg("init")
        .arg("-q")
        .current_dir(&code)
        .status()
        .unwrap()
        .success());
    // The code repository shares the workspace's list of workspaces.
    let in_code = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_dit"))
            .current_dir(&code)
            .env_remove("DIT_ME")
            .env_remove("DIT_WORKSPACE")
            .env("XDG_CONFIG_HOME", config_home(&ws))
            .args(args)
            .output()
            .unwrap()
    };

    let first = in_code(&["-W", "tracker", "ai", "init"]);
    assert!(first.status.success(), "{}", stderr(&first));
    assert!(
        stdout(&first).contains("workspace `tracker` in CLAUDE.local.md"),
        "{}",
        stdout(&first)
    );
    assert!(
        stdout(&first).contains("not gitignored"),
        "{}",
        stdout(&first)
    );
    let text = std::fs::read_to_string(code.join("CLAUDE.local.md")).unwrap();
    assert!(text.contains("dit -W tracker ai spec"), "{text}");
    assert!(
        !code.join("CLAUDE.md").exists(),
        "the team's file is never written"
    );

    // Without -W, the default workspace — the only one here.
    let again = in_code(&["ai", "init"]);
    assert!(
        stdout(&again).contains("nothing to do"),
        "{}",
        stdout(&again)
    );

    let flags = in_code(&["ai", "init", "--all"]);
    assert!(!flags.status.success());
    assert!(
        stderr(&flags).contains("CLAUDE.local.md"),
        "{}",
        stderr(&flags)
    );
}

#[test]
fn wait_returns_at_once_when_something_is_ready_and_names_it() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let new = dit(tmp.path(), &["--me", "farid", "issue", "new", "Login page"]);
    assert!(new.status.success(), "{}", stderr(&new));

    let out = dit(
        tmp.path(),
        &["--me", "farid", "wait", "ready", "--timeout", "10"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("ready:"), "{}", stdout(&out));
    assert!(stdout(&out).contains("Login page"), "{}", stdout(&out));
}

#[test]
fn wait_on_an_issue_wakes_when_another_session_finishes_it() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    assert!(dit(
        tmp.path(),
        &["--me", "farid", "issue", "new", "API endpoint"]
    )
    .status
    .success());

    // The waiting session, as an agent would run it in the background.
    let waiter = command(tmp.path())
        .args(["--me", "farid-pc", "wait", "#1", "--timeout", "30"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    for status in ["in_progress", "done"] {
        let set = dit(
            tmp.path(),
            &[
                "--me",
                "farid-mac",
                "issue",
                "set",
                "#1",
                &format!("status={status}"),
            ],
        );
        assert!(set.status.success(), "{}", stderr(&set));
    }

    let out = waiter.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("API endpoint — done by farid-mac"), "{text}");
    assert!(text.contains("is done"), "{text}");
}

#[test]
fn wait_exit_codes_tell_refused_from_timed_out() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    assert!(dit(
        tmp.path(),
        &["--me", "farid", "issue", "new", "API endpoint"]
    )
    .status
    .success());

    let refused = dit(tmp.path(), &["wait", "#1", "--status", "shipped-to-mars"]);
    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));

    let unknown = dit(tmp.path(), &["wait", "#99"]);
    assert_eq!(unknown.status.code(), Some(2), "{}", stderr(&unknown));

    let timed_out = dit(
        tmp.path(),
        &["wait", "ready", "--lane", "nobody", "--timeout", "1"],
    );
    assert_eq!(timed_out.status.code(), Some(4), "{}", stderr(&timed_out));
    assert!(
        stdout(&timed_out).contains("timed out"),
        "{}",
        stdout(&timed_out)
    );
}

#[test]
fn workspace_sync_is_switched_per_machine_and_shows_in_the_list() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let list = dit(tmp.path(), &["workspace", "list"]);
    let name = stdout(&list).split_whitespace().nth(1).unwrap().to_owned();
    assert!(!stdout(&list).contains("syncs every"), "{}", stdout(&list));

    let on = dit(
        tmp.path(),
        &["workspace", "sync", &name, "on", "--every", "20"],
    );
    assert!(on.status.success(), "{}", stderr(&on));
    let list = dit(tmp.path(), &["workspace", "list"]);
    assert!(
        stdout(&list).contains("(syncs every 20s)"),
        "{}",
        stdout(&list)
    );

    let off = dit(tmp.path(), &["workspace", "sync", &name, "off"]);
    assert!(off.status.success(), "{}", stderr(&off));
    let list = dit(tmp.path(), &["workspace", "list"]);
    assert!(!stdout(&list).contains("syncs every"), "{}", stdout(&list));

    let ghost = dit(tmp.path(), &["workspace", "sync", "ghost", "on"]);
    assert_eq!(ghost.status.code(), Some(2), "{}", stderr(&ghost));
}

#[test]
fn sync_watch_pulls_what_another_machine_pushed_until_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    let git = |cwd: &Path, args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let mac = tmp.path().join("mac");
    std::fs::create_dir_all(&mac).unwrap();
    assert!(dit(&mac, &["init"]).status.success());
    git(tmp.path(), &["clone", "-q", "--bare", "mac", "remote.git"]);
    git(&mac, &["remote", "add", "origin", "../remote.git"]);
    git(tmp.path(), &["clone", "-q", "remote.git", "pc"]);
    let pc = tmp.path().join("pc");
    git(&pc, &["config", "user.name", "DIT Test"]);
    git(&pc, &["config", "user.email", "dit@test.local"]);
    assert!(dit(&pc, &["install-driver"]).status.success());

    let watcher = command(&pc)
        .args(["sync", "--watch", "--every", "1"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        dit(&mac, &["--me", "farid-mac", "issue", "new", "API endpoint"])
            .status
            .success()
    );
    assert!(dit(&mac, &["sync"]).status.success());
    let pushed = git(&mac, &["rev-parse", "HEAD"]);

    // HEAD moves mid-sync, at the rebase; the stamp is written once the
    // sync — reindex and all — is over.
    let stamp = pc.join(".dit-cache/sync.json");
    let pulled = || {
        std::fs::read_to_string(&stamp)
            .unwrap_or_default()
            .contains("pulled 1")
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !pulled() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut watcher = watcher;
    watcher.kill().unwrap();
    let out = watcher.wait_with_output().unwrap();
    assert_eq!(git(&pc, &["rev-parse", "HEAD"]), pushed, "{}", stderr(&out));
    assert!(
        stdout(&out).contains("synced: pulled 1"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn serve_refuses_a_public_url_that_would_carry_passwords_in_the_clear() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("srv");
    let out = dit(
        tmp.path(),
        &[
            "serve",
            "--public-url",
            "http://dit.example.com",
            "--root",
            root.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success());
    assert!(stderr(&out).contains("https"), "{}", stderr(&out));
}

/// A free local port, released for the server to take.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// One raw HTTP/1.1 GET against a local port; the status line.
fn status_line(port: u16, path: &str, host: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.lines().next().unwrap_or_default().to_owned()
}

#[test]
fn serve_init_prints_a_setup_link_and_answers_only_signed_in_people() {
    use std::io::BufRead;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("srv");
    let port = free_port();
    let public = format!("http://localhost:{port}");
    let mut server = command(tmp.path())
        .args([
            "serve",
            "--public-url",
            &public,
            "--root",
            root.to_str().unwrap(),
            "--port",
            &port.to_string(),
            "--init",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(server.stdout.take().unwrap()).lines();
    let setup = lines.next().unwrap().unwrap();
    let listening = lines.next().unwrap().unwrap();

    assert!(setup.contains(&format!("{public}/#/setup/")), "{setup}");
    let token = setup.rsplit('/').next().unwrap();
    assert_eq!(token.len(), 64, "{setup}");
    assert!(listening.contains("published at"), "{listening}");
    let host = format!("localhost:{port}");
    assert!(status_line(port, "/api/auth/me", &host).contains("401"));
    assert!(
        status_line(port, "/api/auth/me", &format!("127.0.0.1:{port}")).contains("403"),
        "only the public host is answered"
    );
    server.kill().unwrap();
    let _ = server.wait();
}

/// ADR 0037: `dit doctor` on the server checks the accounts file's
/// permissions. A file others can read stops every sign-in.
#[cfg(unix)]
#[test]
fn doctor_reports_an_accounts_file_other_users_can_read() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let quiet = dit(tmp.path(), &["doctor"]);
    assert!(quiet.status.success(), "{}", stdout(&quiet));
    assert!(!stdout(&quiet).contains("team-accounts"));

    let file = config_home(tmp.path()).join("dit/team/accounts.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"accounts": []}"#).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = dit(tmp.path(), &["doctor"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(
        stdout(&out).contains("[ERROR] team-accounts:"),
        "{}",
        stdout(&out)
    );

    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let out = dit(tmp.path(), &["doctor"]);
    assert!(out.status.success(), "{}", stdout(&out));
}

/// The only admin forgot the password: nobody on the server can make a link,
/// so its operator does, in the terminal — while the service keeps running.
#[test]
fn serve_reset_password_prints_a_link_the_running_server_accepts_and_exits() {
    use dit_core::team::{NewAccount, Resets, Role, Team};
    let tmp = tempfile::tempdir().unwrap();
    let config = config_home(tmp.path()).join("dit");
    Team::load(&config)
        .unwrap()
        .add(
            NewAccount {
                alias: "farid".into(),
                name: "Farid".into(),
                email: "farid@example.com".into(),
                role: Role::Admin,
            },
            "a forgotten password",
        )
        .unwrap();
    let ask = |alias: &str| {
        dit(
            tmp.path(),
            &[
                "serve",
                "--public-url",
                "https://dit.example.com/",
                "--reset-password",
                alias,
            ],
        )
    };
    let out = ask("farid");
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    let token = text
        .split("https://dit.example.com/#/reset/")
        .nth(1)
        .unwrap()
        .trim();
    assert_eq!(token.len(), 64, "{text}");
    // The file the running server reads on each request knows the link.
    let resets = Resets::load(&config).unwrap();
    assert_eq!(resets.peek(token, dit_core::team::now()), Some("farid"));

    let nobody = ask("ghost");
    assert_eq!(nobody.status.code(), Some(2), "{}", stderr(&nobody));
    assert!(stderr(&nobody).contains("ghost"), "{}", stderr(&nobody));
}

/// The service's journal is where an operator looks when a sync is held up,
/// and it holds only what the server prints.
#[test]
fn serve_prints_why_a_workspace_does_not_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let plan = tmp.path().join("srv/plan");
    std::fs::create_dir_all(&plan).unwrap();
    let made = Command::new("git").arg("init").arg(&plan).output();
    assert!(made.unwrap().status.success());
    // This one shares the config folder of `tmp`, where the server runs.
    let here = |args: &[&str]| {
        let out = command(tmp.path()).current_dir(&plan).args(args).output();
        assert!(out.as_ref().unwrap().status.success(), "{args:?}: {out:?}");
    };
    here(&["init"]);
    here(&["workspace", "add", ".", "--name", "plan"]);
    here(&["workspace", "sync", "plan", "on", "--every", "1"]);

    let port = free_port();
    let mut server = command(tmp.path())
        .args(["serve", "--public-url"])
        .arg(format!("http://localhost:{port}"))
        .arg("--root")
        .arg(tmp.path().join("srv"))
        .args(["--port", &port.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let printed = std::io::BufRead::lines(std::io::BufReader::new(server.stderr.take().unwrap()));
    let (line, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || printed.map_while(Result::ok).try_for_each(|l| line.send(l)));
    let mut seen = Vec::new();
    let wait = std::time::Duration::from_secs(10);
    while !seen.iter().any(|l: &String| l.contains("no remote")) {
        match lines.recv_timeout(wait) {
            Ok(l) => seen.push(l),
            Err(_) => break,
        }
    }
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(
        seen.iter()
            .any(|l| l.contains("plan") && l.contains("no remote")),
        "{seen:?}"
    );
}

/// Held changes and changes set aside earlier can last for days. The journal
/// has both once, not at every sync.
#[test]
fn serve_prints_what_waits_for_a_person_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (forge, dev) = (tmp.path().join("forge.git"), tmp.path().join("dev"));
    let plan = tmp.path().join("srv/plan");
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").current_dir(dir).args(args).output();
        let out = out.unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let here = |dir: &Path, args: &[&str]| {
        let out = command(tmp.path()).current_dir(dir).args(args).output();
        assert!(out.as_ref().unwrap().status.success(), "{args:?}: {out:?}");
    };
    let write = |dir: &Path, text: &str| {
        std::fs::write(dir.join("plan.txt"), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", text]);
    };
    let me = |dir: &Path| {
        git(dir, &["config", "user.name", "test"]);
        git(dir, &["config", "user.email", "test@test.local"]);
    };
    std::fs::create_dir_all(&dev).unwrap();
    std::fs::create_dir_all(tmp.path().join("srv")).unwrap();
    let forge = forge.to_str().unwrap();
    git(&dev, &["init", "-q", "--bare", "-b", "main", forge]);
    git(&dev, &["init", "-q", "-b", "main"]);
    me(&dev);
    here(&dev, &["init"]);
    write(&dev, "base");
    git(&dev, &["remote", "add", "origin", forge]);
    git(&dev, &["push", "-q", "origin", "main"]);
    git(tmp.path(), &["clone", "-q", forge, plan.to_str().unwrap()]);
    me(&plan);
    here(&plan, &["install-driver"]);
    // Something an earlier sync set aside, and a collision.
    write(&plan, "set aside");
    let aside = git(&plan, &["rev-parse", "HEAD"]);
    git(&plan, &["update-ref", "refs/dit/undone/earlier", &aside]);
    git(&plan, &["reset", "-q", "--hard", "HEAD~1"]);
    write(&plan, "on the server");
    write(&dev, "on the forge");
    git(&dev, &["push", "-q", "origin", "main"]);
    here(&plan, &["workspace", "add", ".", "--name", "plan"]);
    here(&plan, &["workspace", "sync", "plan", "on", "--every", "1"]);

    let port = free_port();
    let mut server = command(tmp.path())
        .args(["serve", "--public-url"])
        .arg(format!("http://localhost:{port}"))
        .arg("--root")
        .arg(tmp.path().join("srv"))
        .args(["--port", &port.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Several syncs, a second apart.
    std::thread::sleep(std::time::Duration::from_secs(6));
    server.kill().unwrap();
    let out = server.wait_with_output().unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    for what in ["as branch dit-held/", "refs/dit/undone/earlier"] {
        assert_eq!(log.matches(what).count(), 1, "{what} in: {log}");
    }
}

/// Two people change one AI context, one on the team server and one at the
/// forge: the server puts its own aside whole and goes on saving, and what a
/// developer settles comes back whole.
#[test]
fn a_server_holds_an_ai_context_that_collides_and_takes_back_the_settled_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (forge, dev) = (tmp.path().join("forge.git"), tmp.path().join("dev"));
    let plan = tmp.path().join("srv/plan");
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").current_dir(dir).args(args).output();
        let out = out.unwrap();
        let text = String::from_utf8(out.stdout).unwrap().trim().to_owned();
        (out.status.success(), text)
    };
    let here = |dir: &Path, args: &[&str]| {
        let out = command(tmp.path()).current_dir(dir).args(args).output();
        let out = out.unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        stdout(&out)
    };
    let me = |dir: &Path| {
        git(dir, &["config", "user.name", "test"]);
        git(dir, &["config", "user.email", "test@test.local"]);
    };
    let brief = |dir: &Path, summary: &str, criterion: &str| {
        let file = tmp.path().join("brief.yml");
        let text = format!("version: 1\nsummary: {summary}\nacceptance:\n  - {criterion}\n");
        std::fs::write(&file, &text).unwrap();
        let file = file.to_str().unwrap();
        here(dir, &["issue", "context", "set", "#1", "--file", file]);
        text
    };
    let show = |dir: &Path| here(dir, &["issue", "context", "show", "#1"]);
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "never: {what}");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };

    std::fs::create_dir_all(&dev).unwrap();
    std::fs::create_dir_all(tmp.path().join("srv")).unwrap();
    let forge_at = forge.to_str().unwrap();
    assert!(git(&dev, &["init", "-q", "--bare", "-b", "main", forge_at]).0);
    assert!(git(&dev, &["init", "-q", "-b", "main"]).0);
    me(&dev);
    here(&dev, &["init"]);
    here(&dev, &["issue", "new", "Ship it"]);
    brief(&dev, "Base", "one");
    git(&dev, &["add", "."]);
    git(&dev, &["commit", "-q", "-m", "base"]);
    git(&dev, &["remote", "add", "origin", forge_at]);
    assert!(git(&dev, &["push", "-q", "origin", "main"]).0);
    let clone = ["clone", "-q", forge_at, plan.to_str().unwrap()];
    assert!(git(tmp.path(), &clone).0);
    me(&plan);
    here(&plan, &["install-driver"]);
    let servers = brief(&plan, "Drafts expire after seven days", "seven");
    brief(&dev, "Drafts never expire", "never");
    assert!(git(&dev, &["push", "-q", "origin", "main"]).0);
    here(&plan, &["workspace", "add", ".", "--name", "plan"]);
    here(&plan, &["workspace", "sync", "plan", "on", "--every", "1"]);

    let port = free_port();
    let mut server = command(tmp.path())
        .args(["serve", "--public-url"])
        .arg(format!("http://localhost:{port}"))
        .arg("--root")
        .arg(tmp.path().join("srv"))
        .args(["--port", &port.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Stop the server also when an assertion below fails.
    let walked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let held = || {
            let list = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
            let branches = git(&forge, &list).1;
            let held = branches.lines().find(|b| b.starts_with("dit-held/"));
            held.map(str::to_owned)
        };
        until("a held branch", &|| held().is_some());
        let branch = held().unwrap();
        assert_eq!(show(&plan), servers, "the server keeps its own, whole");
        here(&plan, &["issue", "new", "Saved while held"]);
        let local = git(&plan, &["rev-parse", "HEAD"]).1;
        until("the new save on the held branch", &|| {
            git(&forge, &["rev-parse", &branch]).1 == local
        });

        // A developer merges it: a conflict over the whole brief.
        assert!(git(&dev, &["fetch", "-q", "origin", &branch]).0);
        assert!(!git(&dev, &["merge", "FETCH_HEAD"]).0, "it collides");
        let file = git(&dev, &["diff", "--name-only", "--diff-filter=U"]).1;
        let conflicted = std::fs::read_to_string(dev.join(&file)).unwrap();
        for whole in ["Drafts expire after seven days", "Drafts never expire"] {
            assert_eq!(conflicted.matches(whole).count(), 1, "{conflicted}");
        }
        git(&dev, &["checkout", "-q", "--theirs", "."]);
        git(&dev, &["commit", "-qam", "settle the brief"]);
        assert!(git(&dev, &["push", "-q", "origin", "main"]).0);
        let settled = git(&dev, &["rev-parse", "HEAD"]).1;
        until("the server caught up", &|| {
            git(&plan, &["rev-parse", "HEAD"]).1 == settled && held().is_none()
        });
        assert_eq!(show(&plan), servers);
        assert_eq!(here(&dev, &["issue", "context", "show", "#1"]), servers);
        assert!(here(&plan, &["issue", "show", "#2"]).contains("Saved while held"));
    }));
    server.kill().unwrap();
    server.wait().unwrap();
    if let Err(why) = walked {
        std::panic::resume_unwind(why);
    }
}

/// Somebody guessing passwords shows in the journal. What was typed as the
/// alias is named only when a person has it: people type passwords there.
#[test]
fn serve_prints_failed_sign_ins_without_what_a_stranger_typed() {
    use dit_core::team::{NewAccount, Role, Team};
    use std::io::{Read, Write};
    let tmp = tempfile::tempdir().unwrap();
    Team::load(&config_home(tmp.path()).join("dit"))
        .unwrap()
        .add(
            NewAccount {
                alias: "farid".into(),
                name: "Farid".into(),
                email: "farid@example.com".into(),
                role: Role::Admin,
            },
            "the right password",
        )
        .unwrap();
    let port = free_port();
    let mut server = command(tmp.path())
        .args(["serve", "--public-url"])
        .arg(format!("http://localhost:{port}"))
        .arg("--root")
        .arg(tmp.path().join("srv"))
        .args(["--port", &port.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let sign_in = |alias: &str| {
        let body = format!(r#"{{"alias":"{alias}","password":"wrong-guess"}}"#);
        let request = format!(
            "POST /api/auth/login HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://localhost:{port}\r\n\
             X-Forwarded-For: 203.0.113.7\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        );
        let mut answer = String::new();
        for _ in 0..100 {
            if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
                stream.write_all(request.as_bytes()).unwrap();
                let _ = stream.read_to_string(&mut answer);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        answer
    };
    let answers = [sign_in("farid"), sign_in("my-secret-typed-here")];
    server.kill().unwrap();
    let mut printed = String::new();
    let mut err = server.stderr.take().unwrap();
    err.read_to_string(&mut printed).unwrap();
    server.wait().unwrap();
    for answer in &answers {
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
    }
    assert!(
        printed.contains("failed sign-in for `farid` from 203.0.113.7"),
        "{printed}"
    );
    assert!(printed.contains("a name nobody has"), "{printed}");
    for secret in ["my-secret", "wrong-guess"] {
        assert!(!printed.contains(secret), "{printed}");
    }
}

#[test]
fn serve_without_people_or_init_says_nobody_can_sign_in() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("srv");
    let port = free_port();
    let mut server = command(tmp.path())
        .args([
            "serve",
            "--public-url",
            &format!("http://localhost:{port}"),
            "--root",
            root.to_str().unwrap(),
            "--port",
            &port.to_string(),
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The warning is printed before the server announces itself; wait for
    // the announcement rather than for a guess at how long start-up takes.
    let mut lines = std::io::BufRead::lines(std::io::BufReader::new(server.stdout.take().unwrap()));
    let listening = lines.next().unwrap().unwrap();
    assert!(listening.contains("published at"), "{listening}");
    server.kill().unwrap();
    let out = server.wait_with_output().unwrap();
    assert!(
        stderr(&out).contains("nobody can sign in yet"),
        "{}",
        stderr(&out)
    );
}

/// Found in use: an agent in a code repository ran a dit command without
/// `-W`, and dit took that repository for a workspace — it left a
/// `.dit-cache/` behind, and `dit issue new` would have committed an issue
/// into the code. A repository that is not a DIT workspace is never treated
/// as one: every workspace command refuses, names `-W`, and writes nothing.
#[test]
fn a_repository_that_is_not_a_workspace_is_never_written_to() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Dev"]);
    git(&["config", "user.email", "dev@x.io"]);
    std::fs::write(repo.join("app.ts"), "export const x = 1;\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "code"]);
    let head = git(&["rev-parse", "HEAD"]);

    for args in [
        vec!["status"],
        vec!["list"],
        vec!["board"],
        vec!["ready"],
        vec!["inbox"],
        vec!["doctor"],
        vec!["sync"],
        vec!["reindex"],
        vec!["flow", "list"],
        vec!["ai", "spec"],
        vec!["issue", "show", "#1"],
        vec!["issue", "new", "Wrong repository"],
        vec!["wait", "ready", "--timeout", "1"],
        vec!["morse", "check"],
        vec!["claim", "#1"],
        vec!["templates", "list"],
        vec!["renumber"],
    ] {
        let out = dit(repo, &args);
        assert!(
            !out.status.success(),
            "dit {args:?} succeeded outside a workspace"
        );
        assert!(
            stderr(&out).contains("-W"),
            "dit {args:?}: {}",
            stderr(&out)
        );
        assert!(
            !repo.join(".dit-cache").exists(),
            "dit {args:?} left .dit-cache behind"
        );
        assert!(!repo.join(".dit").exists(), "dit {args:?} wrote .dit/");
    }
    assert_eq!(
        git(&["rev-parse", "HEAD"]),
        head,
        "a command committed into the code"
    );
    assert!(
        git(&["status", "--porcelain"]).is_empty(),
        "the working tree changed"
    );
}

#[test]
fn a_workspace_is_found_from_any_folder_inside_it() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(dit(tmp.path(), &["init"]).status.success());
    let deep = tmp.path().join("docs/notes");
    std::fs::create_dir_all(&deep).unwrap();
    let out = dit(
        &deep,
        &["--me", "farid", "issue", "new", "From a subfolder"],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&dit(&deep, &["list"])).contains("From a subfolder"));
}

/// An agent fills a template non-interactively: it reads the skeleton with
/// `templates show`, fills it, and posts it through `--body-file` — no
/// editor, no refusal of text beside a template. The untouched skeleton is
/// still refused, the file form like the editor form; and `--body-file`
/// with `--body` (or with positional text) never both.
#[test]
fn a_templated_comment_can_be_filled_non_interactively() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let new = dit(tmp.path(), &["--me", "agent", "issue", "new", "Ship it"]);
    let short = short_of(&new);

    // The skeleton is readable — the read side of `templates edit`.
    let show = dit(tmp.path(), &["templates", "show", "story"]);
    assert!(show.status.success(), "{}", stderr(&show));
    let skeleton = stdout(&show);
    assert!(!skeleton.trim().is_empty(), "a template has a body");

    // Posting the untouched skeleton is refused, however it arrives.
    std::fs::write(tmp.path().join("report.md"), &skeleton).unwrap();
    let untouched = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "issue",
            "comment",
            &short,
            "--template",
            "story",
            "--body-file",
            "report.md",
        ],
    );
    assert!(!untouched.status.success(), "the skeleton is not a report");
    assert!(
        stderr(&untouched).contains("untouched"),
        "{}",
        stderr(&untouched)
    );

    // A filled template posts, from a file or straight from stdin.
    std::fs::write(
        tmp.path().join("report.md"),
        format!("{skeleton}\nBuilt the thing, tests green.\n"),
    )
    .unwrap();
    let posted = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "issue",
            "comment",
            &short,
            "--template",
            "story",
            "--body-file",
            "report.md",
        ],
    );
    assert!(posted.status.success(), "{}", stderr(&posted));
    assert!(stdout(&dit(tmp.path(), &["issue", "show", &short])).contains("Built the thing"));

    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = command(tmp.path());
    cmd.args([
        "--me",
        "agent",
        "issue",
        "comment",
        &short,
        "--body-file",
        "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Piped from stdin.\n")
        .unwrap();
    let piped = child.wait_with_output().unwrap();
    assert!(
        piped.status.success(),
        "{}",
        String::from_utf8_lossy(&piped.stderr)
    );
    assert!(
        stdout(&dit(tmp.path(), &["issue", "show", &short])).contains("Piped from stdin."),
        "the piped body is the comment"
    );

    // Two body sources never combine: positional text and `--body-file`.
    let both = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "issue",
            "comment",
            &short,
            "Some text",
            "--body-file",
            "report.md",
        ],
    );
    assert!(!both.status.success());
    assert!(stderr(&both).contains("not both"), "{}", stderr(&both));
}

/// `issue new --body-file`: the body an agent writes lands whole, and never
/// beside `--body`.
#[test]
fn an_issue_body_can_come_from_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    std::fs::write(
        tmp.path().join("brief.md"),
        "## Ask\n\nIs the migration reversible?\n",
    )
    .unwrap();
    let created = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "issue",
            "new",
            "Ask about the migration",
            "--body-file",
            "brief.md",
        ],
    );
    assert!(created.status.success(), "{}", stderr(&created));
    let short = short_of(&created);
    assert!(stdout(&dit(tmp.path(), &["issue", "show", &short])).contains("reversible?"));

    let both = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "issue",
            "new",
            "Another",
            "--body",
            "x",
            "--body-file",
            "brief.md",
        ],
    );
    assert!(!both.status.success());
    assert!(stderr(&both).contains("not both"), "{}", stderr(&both));
}

/// `dit docs digest` end to end: the page is written with the source's
/// hash, and `dit doctor` names it when the source has moved since.
#[test]
fn a_digest_page_flags_its_moved_source_in_doctor() {
    use std::io::Write;
    use std::process::Stdio;
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    std::fs::write(tmp.path().join("design.html"), "<html>first</html>").unwrap();

    let mut cmd = command(tmp.path());
    cmd.args([
        "--me",
        "agent",
        "docs",
        "digest",
        "design.html",
        "--as",
        "checkout-redesign",
        "--body-file",
        "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"## What it says\nCheckout is three screens.\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let page = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    assert_eq!(
        page,
        "docs/digests/checkout-redesign.md",
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.path().join(&page).exists());
    let text = std::fs::read_to_string(tmp.path().join(&page)).unwrap();
    assert!(text.contains("```dit-digest"), "{text}");
    assert!(text.contains("three screens"), "{text}");

    // The source has not moved: doctor says nothing about digests.
    let clean = dit(tmp.path(), &["doctor"]);
    assert!(clean.status.success(), "{}", stderr(&clean));
    assert!(!stdout(&clean).contains("digest"), "{}", stdout(&clean));

    // The source moves: doctor names the page.
    std::fs::write(tmp.path().join("design.html"), "<html>reworked</html>").unwrap();
    let stale = dit(tmp.path(), &["doctor"]);
    assert!(
        stdout(&stale).contains("changed since"),
        "{}",
        stdout(&stale)
    );
    assert!(
        stdout(&stale).contains("checkout-redesign"),
        "{}",
        stdout(&stale)
    );
}

/// `dit arrivals --since <commit>` and `dit ai brief --full` (proposal Part
/// 2, N4.9): what other actors did since a commit, one stateless read that
/// ends with the commit to pass back — and the writer's own work is never
/// their own news.
#[test]
fn arrivals_and_brief_are_stateless_reads() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let made = dit(tmp.path(), &["--me", "farid", "issue", "new", "Ship it"]);
    assert!(made.status.success(), "{}", stderr(&made));

    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(tmp.path())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();

    dit(
        tmp.path(),
        &["--me", "david", "issue", "comment", "#1", "Looks good."],
    );
    dit(
        tmp.path(),
        &[
            "--me",
            "farid",
            "issue",
            "comment",
            "#1",
            "Thanks, mine follows.",
        ],
    );

    let arrivals = dit(tmp.path(), &["--me", "farid", "arrivals", "--since", &head]);
    assert!(arrivals.status.success(), "{}", stderr(&arrivals));
    let text = stdout(&arrivals);
    assert!(text.contains("Looks good"), "{text}");
    assert!(
        !text.contains("mine follows"),
        "own writes are not own news: {text}"
    );
    assert!(text.contains("read up to "), "{text}");
    assert!(
        text.contains("--since"),
        "the footer teaches the handoff: {text}"
    );

    let brief = dit(
        tmp.path(),
        &["--me", "farid", "ai", "brief", "--since", &head],
    );
    assert!(brief.status.success(), "{}", stderr(&brief));
    let one_line = stdout(&brief);
    assert!(one_line.contains("1 arrival since"), "{one_line}");
    assert!(one_line.contains("no agent guide yet"), "{one_line}");

    let full = dit(
        tmp.path(),
        &["--me", "farid", "ai", "brief", "--since", &head, "--full"],
    );
    assert!(stdout(&full).contains("Looks good"), "{}", stdout(&full));
}

/// A note pinned to a branch (proposal Part 2, N4.5): fresh while the branch
/// exists, named by `dit doctor` once it merges or dies, and refused at birth
/// when what it pins does not exist.
#[test]
fn a_note_pinned_to_a_branch_flags_when_it_merges() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .output()
            .unwrap()
    };
    git(&["branch", "feature/units"]);

    let body = tmp.path().join("fact.md");
    std::fs::write(&body, "## Fact\nUnits convert through the shared table.\n\n## Why\nTwo bugs came from local conversions.\n").unwrap();
    let made = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "docs",
            "note",
            "Units convert once",
            "--pin",
            "branch feature/units",
            "--body-file",
            "fact.md",
        ],
    );
    assert!(made.status.success(), "{}", stderr(&made));
    assert_eq!(stdout(&made).trim(), "docs/notes/units-convert-once.md");
    let text =
        std::fs::read_to_string(tmp.path().join("docs/notes/units-convert-once.md")).unwrap();
    assert!(text.contains("```dit-note"), "{text}");
    assert!(text.contains("shared table"), "{text}");

    let clean = dit(tmp.path(), &["doctor"]);
    assert!(clean.status.success(), "{}", stderr(&clean));
    assert!(
        !stdout(&clean).contains("pins branch"),
        "{}",
        stdout(&clean)
    );

    git(&["branch", "-D", "feature/units"]);
    let stale = dit(tmp.path(), &["doctor"]);
    assert!(
        stdout(&stale).contains("merged or deleted"),
        "{}",
        stdout(&stale)
    );

    let refused = dit(
        tmp.path(),
        &[
            "--me",
            "agent",
            "docs",
            "note",
            "Gone",
            "--pin",
            "branch nope",
        ],
    );
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("no branch"),
        "{}",
        stderr(&refused)
    );
}

/// The session reads (proposal Part 2): `dit ai news` prints the agent
/// lines, and `dit ai brief --remember` keeps this machine's end commit —
/// the second run starts where the first ended.
#[test]
fn news_prints_and_the_brief_remembers_where_it_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);

    let news = dit(tmp.path(), &["ai", "news", "--since", "0.20.2"]);
    assert!(news.status.success(), "{}", stderr(&news));
    assert!(stdout(&news).contains("Python"), "{}", stdout(&news));

    let first = dit(tmp.path(), &["--me", "farid", "ai", "brief", "--remember"]);
    assert!(first.status.success(), "{}", stderr(&first));
    assert!(tmp.path().join(".dit-cache/brief.last").exists());

    // Nothing arrived in between: the remembered read says so.
    let second = dit(tmp.path(), &["--me", "farid", "ai", "brief", "--remember"]);
    assert!(second.status.success(), "{}", stderr(&second));
    assert!(
        stdout(&second).contains("no arrivals since"),
        "{}",
        stdout(&second)
    );
}

/// What two branches numbering offline leave behind: `#1` held twice.
fn give_the_second_issue_number_one(path: &Path) {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let file = path.join(git(&["grep", "-l", "-e", "^number: 2$", "--", "issues"]));
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("number: 2", "number: 1")).unwrap();
    git(&["commit", "-am", "share a number"]);
}

#[test]
fn renumber_duplicates_shows_the_plan_first_then_applies_it() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    for title in ["Holder", "Second holder"] {
        assert!(dit(tmp.path(), &["--me", "farid", "issue", "new", title])
            .status
            .success());
    }
    give_the_second_issue_number_one(tmp.path());

    let plan = dit(tmp.path(), &["renumber", "--duplicates", "--dry-run"]);
    assert!(plan.status.success(), "{}", stderr(&plan));
    assert!(stdout(&plan).contains("#1 -> #2"), "{}", stdout(&plan));
    assert!(stdout(&plan).contains("nothing was written"));
    assert!(stdout(&dit(tmp.path(), &["doctor"])).contains("renumber --duplicates"));

    let done = dit(tmp.path(), &["renumber", "--duplicates"]);
    assert!(done.status.success(), "{}", stderr(&done));
    assert!(stdout(&done).contains("got a new number"));
    assert!(stdout(&dit(tmp.path(), &["doctor"])).contains("issue numbers are unique"));

    assert!(
        !dit(tmp.path(), &["renumber", "--dry-run"]).status.success(),
        "--dry-run belongs to --duplicates"
    );
}

/// A workspace with one issue, `#1`, and one comment on it.
fn issue_with_a_comment(path: &Path) {
    assert!(dit(path, &["init"]).status.success());
    for args in [["issue", "new", "Ship it"], ["issue", "comment", "#1"]] {
        let mut run = command(path);
        run.args(["--me", "farid"]).args(args);
        if args[1] == "comment" {
            run.arg("Seven days, not on submit");
        }
        let out = run.output().unwrap();
        assert!(out.status.success(), "{}", stderr(&out));
    }
}

fn context_json(path: &Path, more: &[&str]) -> serde_json::Value {
    let mut args = vec!["ai", "page", "#1", "--format", "json"];
    args.extend(more);
    let out = dit(path, &args);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "one line for a program: {text}");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_context_page_prints_text_by_default_and_json_on_request() {
    let tmp = tempfile::tempdir().unwrap();
    issue_with_a_comment(tmp.path());

    let text = stdout(&dit(tmp.path(), &["ai", "page", "#1"]));
    assert!(text.starts_with("#1 Ship it"), "{text}");

    let page = context_json(tmp.path(), &[]);
    assert_eq!(page["schema"], "dit.issue-context");
    assert_eq!(page["version"], 1);
    assert_eq!(page["index"]["state"], "current");
    let name = page["workspace"]["name"].as_str().unwrap();
    let list = stdout(&dit(tmp.path(), &["workspace", "list"]));
    assert!(list.contains(name), "{name} is not in {list}");
    let path = page["issue"]["permalink"]["path"].as_str().unwrap();
    assert!(path.starts_with(&format!("/w/{name}/#/issue/")), "{path}");
}

#[test]
fn both_formats_answer_at_the_default_and_the_minimum_budget() {
    let tmp = tempfile::tempdir().unwrap();
    issue_with_a_comment(tmp.path());
    for more in [&[][..], &["--budget", "0"]] {
        let mut args = vec!["ai", "page", "#1", "--format", "text"];
        args.extend(more);
        let out = dit(tmp.path(), &args);
        assert!(out.status.success(), "{}", stderr(&out));
    }
    let full = context_json(tmp.path(), &[]);
    let least = context_json(tmp.path(), &["--budget", "0"]);
    assert_eq!(full["issue"]["id"], least["issue"]["id"]);
    assert_eq!(full["sections"]["comments"]["availability"], "complete");
    for (name, section) in least["sections"].as_object().unwrap() {
        if section["total"].as_u64().is_some_and(|total| total > 0) {
            assert_eq!(section["availability"], "omitted", "{name}");
        }
    }
    assert_eq!(least["sections"]["comments"]["total"], 1);
}

#[test]
fn a_budget_outside_the_range_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    issue_with_a_comment(tmp.path());
    for budget in ["20001", "-1", "18446744073709551615"] {
        let budget = format!("--budget={budget}");
        let out = dit(tmp.path(), &["ai", "page", "#1", &budget]);
        assert!(!out.status.success(), "{budget}");
        assert!(stderr(&out).contains("invalid value"), "{}", stderr(&out));
    }
}

#[test]
fn an_ambiguous_number_is_refused_naming_both() {
    let tmp = tempfile::tempdir().unwrap();
    issue_with_a_comment(tmp.path());
    let second = dit(tmp.path(), &["--me", "farid", "issue", "new", "Second"]);
    give_the_second_issue_number_one(tmp.path());

    let out = dit(tmp.path(), &["ai", "page", "#1", "--format", "json"]);
    assert!(!out.status.success());
    assert_eq!(stdout(&out), "");
    let refused = stderr(&out);
    assert!(refused.contains(&short_of(&second)), "{refused}");
    assert!(
        refused.contains("Ship it") && refused.contains("Second"),
        "{refused}"
    );
}

/// The page tells its reader which command shows the rest. That command has
/// to work as printed: from any folder, through a shell.
#[cfg(unix)]
#[test]
fn a_generated_follow_up_runs_in_a_shell() {
    let tmp = tempfile::tempdir().unwrap();
    issue_with_a_comment(tmp.path());
    let page = context_json(tmp.path(), &["--budget", "0"]);
    let shell = page["sections"]["comments"]["more"][0]["shell"]
        .as_str()
        .unwrap();

    let elsewhere = tempfile::tempdir().unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_dit")).parent().unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new("sh")
        .args(["-c", shell])
        .current_dir(elsewhere.path())
        .env_remove("DIT_ME")
        .env_remove("DIT_WORKSPACE")
        .env("XDG_CONFIG_HOME", config_home(tmp.path()))
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{shell}: {}", stderr(&out));
    assert!(
        stdout(&out).contains("Seven days, not on submit"),
        "{shell}: {}",
        stdout(&out)
    );
}

/// Ask for proof in the workspace's workflow (ADR 0024).
fn require_proof(path: &Path) {
    let schema = path.join(".dit/schema/workflow.yaml");
    dit(path, &["workflow", "init"]);
    let text = std::fs::read_to_string(&schema).unwrap();
    let asked = text.replace("  readiness:\n", "  readiness:\n    proof: required\n");
    assert_ne!(asked, text, "{text}");
    std::fs::write(schema, asked).unwrap();
}

#[test]
fn ready_until_names_what_is_held_for_proof() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    dit(path, &["init"]);
    require_proof(path);
    let blocker = short_of(&dit(path, &["--me", "farid", "issue", "new", "In review"]));
    let waiter = short_of(&dit(path, &["--me", "farid", "issue", "new", "Waiting"]));
    let blocked_by = format!("blocked_by={blocker}");
    for (issue, fields) in [
        (&blocker, &["status=review"][..]),
        (
            &waiter,
            &[&blocked_by, "needs_scenarios=register", "env=staging"],
        ),
    ] {
        let mut args = vec!["--me", "farid", "issue", "set", issue];
        args.extend(fields);
        let out = dit(path, &args);
        assert!(out.status.success(), "{}", stderr(&out));
    }

    let out = stdout(&dit(path, &["ready", "--until", "review"]));
    let (ready, held) = out.split_once("held until proven").unwrap_or((&out, ""));
    assert!(ready.contains("nothing ready"), "{out}");
    assert!(held.contains("Waiting"), "{out}");
    assert!(held.contains("not proven on staging"), "{out}");
}

/// Titles, lanes and environments are text anyone can write. In a terminal
/// one must not write over another line, clear the screen, or end the command
/// it is printed in.
#[test]
fn authored_text_cannot_forge_a_line_of_the_ready_list() {
    const ESC: char = '\u{1b}';
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    dit(path, &["init"]);
    require_proof(path);
    for (n, more) in [
        (1, ""),
        (
            2,
            "needs_scenarios: [\"reg\u{1b}ister\"]\nenv: \"staging; rm x\"\n",
        ),
    ] {
        let folder = path.join(format!("issues/2026/01/issue-{n}"));
        std::fs::create_dir_all(&folder).unwrap();
        let text = format!(
            "---\nid: 01K3M5QQQQ{n:07}000000000\nnumber: {n}\n\
             title: \"Real{ESC}[2J\r#99        backend   Forged\"\ntype: task\nstatus: todo\n\
             lane: \"back{ESC}end\"\n{more}created: 2026-01-01T00:00:00Z\n\
             updated: 2026-01-01T00:00:00Z\n---\n"
        );
        std::fs::write(folder.join("README.md"), text).unwrap();
    }
    for args in [
        &["add", "."][..],
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@x",
            "commit",
            "-qm",
            "x",
        ],
    ] {
        let git = Command::new("git").args(args).current_dir(path).output();
        assert!(git.unwrap().status.success());
    }

    let out = stdout(&dit(path, &["ready"]));
    assert_eq!(out.matches("Real").count(), 2, "{out:?}");
    assert!(!out.contains([ESC, '\r']), "{out:?}");
    assert!(out.contains("needs reg ister"), "{out:?}");
    assert!(out.contains("--env 'staging; rm x'"), "{out:?}");
}

/// The same for every other list that shows what other people wrote.
#[test]
fn authored_text_cannot_forge_a_line_of_the_other_lists() {
    const ESC: char = '\u{1b}';
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    dit(path, &["init"]);
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@x"])
            .args(args)
            .current_dir(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
        stdout(&out).trim().to_owned()
    };
    let before = git(&["rev-parse", "HEAD"]);
    let new = dit(
        path,
        &["--me", "david", "issue", "new", "Real", "--status", "todo"],
    );
    assert!(new.status.success(), "{}", stderr(&new));
    let file = path.join(git(&["grep", "-l", "Real", "--", "issues"]));
    let title = format!("title: \"Real{ESC}[2J\r#99 Forged\"\nlane: \"back{ESC}end\"");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("title: Real\n"), "{text}");
    std::fs::write(&file, text.replace("title: Real", &title)).unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "x"]);
    let asked = format!("Which{ESC}]0;x\u{7} one? @farid");
    let comment = dit(path, &["--me", "david", "issue", "comment", "#1", &asked]);
    assert!(comment.status.success(), "{}", stderr(&comment));

    for args in [
        &["list"][..],
        &["board"],
        &["issue", "show", "#1"],
        &["inbox"],
        &["wait", "ready", "--timeout", "5"],
        &["wait", "inbox", "--timeout", "5"],
        &["wait", "#1", "--status", "todo", "--timeout", "5"],
        &["arrivals", "--since", &before],
    ] {
        let args = [&["--me", "farid"], args].concat();
        let out = stdout(&dit(path, &args));
        assert!(out.contains("Real"), "{args:?}: {out:?}");
        assert!(!out.contains([ESC, '\r', '\u{7}']), "{args:?}: {out:?}");
    }
}

/// `dit … | head` closes the pipe while dit still writes. That is the
/// reader's choice, not a crash.
#[test]
fn a_reader_that_stops_early_is_not_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    dit(tmp.path(), &["init"]);
    let run = |stdout_closed: bool| {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut cmd = command(tmp.path());
        // Doctor writes many lines to standard output; an unknown issue
        // writes one to standard error.
        if stdout_closed {
            cmd.arg("doctor").stdout(writer);
            cmd.stderr(std::process::Stdio::piped());
        } else {
            cmd.args(["issue", "show", "#404"]).stderr(writer);
        }
        cmd.spawn().unwrap().wait_with_output().unwrap()
    };
    let out = run(true);
    assert_eq!(stderr(&out), "");
    assert_eq!(out.status.code(), Some(141), "as a shell reports SIGPIPE");
    assert_eq!(run(false).status.code(), Some(2), "the usual exit code");
}

#[test]
fn ready_prints_json_on_request() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    issue_with_a_comment(path);
    dit(
        path,
        &["--me", "farid", "issue", "set", "#1", "status=todo"],
    );
    let text = stdout(&dit(path, &["ready"]));
    assert_eq!(text, "#1         (unlaned) Ship it\n");
    assert_eq!(stdout(&dit(path, &["ready", "--format", "text"])), text);

    let args = ["--me", "fe-1", "ready", "--format", "json"];
    let out = stdout(&dit(path, &args));
    assert_eq!(out.lines().count(), 1, "one line for a program: {out}");
    let list: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(list["schema"], "dit.ready");
    assert_eq!(list["actor"], "fe-1");
    assert_eq!(list["index"]["state"], "current");
    let name = list["workspace"]["name"].as_str().unwrap();
    let item = &list["ready"]["items"][0];
    assert_eq!(item["number"], 1);

    // The command it names claims the issue for that actor, from anywhere.
    let argv: Vec<&str> = item["claim_command"]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    assert_eq!(argv[..3], ["dit", "-W", name]);
    let elsewhere = tempfile::tempdir().unwrap();
    let claimed = command(elsewhere.path())
        .args(&argv[1..])
        .env("XDG_CONFIG_HOME", config_home(path))
        .output()
        .unwrap();
    assert!(claimed.status.success(), "{}", stderr(&claimed));
    let taken = stdout(&dit(path, &["--me", "be-1", "ready", "--format", "json"]));
    let taken: serde_json::Value = serde_json::from_str(&taken).unwrap();
    assert_eq!(taken["ready"]["items"][0]["claim"]["by"], "fe-1");
    assert_eq!(taken["ready"]["items"][0]["pickable"], false);
}

#[test]
fn ready_takes_a_limit_for_json_only() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    dit(path, &["init"]);
    for title in ["First", "Second"] {
        let id = short_of(&dit(path, &["--me", "farid", "issue", "new", title]));
        dit(path, &["--me", "farid", "issue", "set", &id, "status=todo"]);
    }
    let json = |more: &[&str]| -> serde_json::Value {
        let out = dit(path, &[&["ready", "--format", "json"], more].concat());
        assert!(out.status.success(), "{}", stderr(&out));
        serde_json::from_str(&stdout(&out)).unwrap()
    };
    let cut = json(&["--limit", "1"]);
    assert_eq!(cut["ready"]["shown"], 1);
    assert_eq!(cut["ready"]["omitted"]["limit"], 1);

    // The command it names is one this program accepts, and reads the rest.
    let more = cut["ready"]["more"][0]["argv"].as_array().unwrap();
    let argv: Vec<&str> = more.iter().skip(1).map(|a| a.as_str().unwrap()).collect();
    let rest: serde_json::Value = serde_json::from_str(&stdout(&dit(path, &argv))).unwrap();
    assert_eq!(rest["ready"]["availability"], "complete");
    assert_eq!(rest["ready"]["shown"], 2);

    for limit in ["--limit=0", "--limit=501", "--limit=-1"] {
        let out = dit(path, &["ready", "--format", "json", limit]);
        assert!(!out.status.success(), "{limit}");
        assert!(stderr(&out).contains("invalid value"), "{}", stderr(&out));
    }
    let text = dit(path, &["ready", "--limit", "5"]);
    assert!(!text.status.success());
    assert_eq!(stdout(&text), "");
    assert!(stderr(&text).contains("--format json"), "{}", stderr(&text));
}

/// "nothing ready" is not the truth when an issue file could not be read.
#[test]
fn ready_says_on_stderr_what_it_could_not_read() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    dit(path, &["init"]);
    assert_eq!(stderr(&dit(path, &["ready"])), "");
    let folder = path.join("issues/2026/01/issue-1");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("README.md"), "---\nid: [unclosed\n---\n").unwrap();
    for args in [
        "add .",
        "-c user.name=T -c user.email=t@x commit -qm broken",
    ] {
        let git = Command::new("git")
            .args(args.split(' '))
            .current_dir(path)
            .output();
        assert!(git.unwrap().status.success());
    }

    let out = dit(path, &["ready"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "nothing ready\n");
    assert_eq!(
        stderr(&out),
        "dit: 1 issue file cannot be read, so this list may miss work — `dit reindex` names it\n"
    );
}

/// JSON in which every string holds more JSON, `layers` deep, under the key serde_json keeps for
/// itself. Each layer alone stays under the parser's nesting limit of 128; a parser that follows
/// the key goes `layers` times as deep.
fn json_in_strings(layers: usize) -> String {
    let (open, close) = ("[".repeat(120), "]".repeat(120));
    let mut nested = "1".to_owned();
    for _ in 0..layers {
        let text = format!("{open}{nested}{close}")
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    nested
}

/// A repository's `tsconfig.json` can come from anyone who may push. A crafted one overflowed the
/// stack, which ends the whole process. It has to be the real binary that reads it: the web server
/// linked into it turns on the serde_json feature the crash needs, and `dit-core` tested alone
/// builds without that feature.
#[test]
fn a_crafted_tsconfig_does_not_crash_the_code_map() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    dit(path, &["init"]);
    std::fs::create_dir_all(path.join("src")).unwrap();
    std::fs::write(
        path.join("src/thing.ts"),
        "export function useThing() { return 1; }\n",
    )
    .unwrap();
    std::fs::write(path.join("tsconfig.json"), json_in_strings(400)).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"src/**\"] }\n",
    )
    .unwrap();
    for args in [
        "add .",
        "-c user.name=T -c user.email=t@x commit -qm crafted",
    ] {
        let git = Command::new("git")
            .args(args.split(' '))
            .current_dir(path)
            .output();
        assert!(git.unwrap().status.success());
    }

    let out = dit(path, &["code", "explain", "useThing"]);
    assert!(out.status.success(), "{:?}\n{}", out.status, stderr(&out));
    assert!(stdout(&out).contains("src/thing.ts"), "{}", stdout(&out));
}

/// Git in a workspace: whether it succeeded, and all it said.
fn git_in(path: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=DIT Test",
            "-c",
            "user.email=dit@test.local",
        ])
        .args(args)
        .current_dir(path)
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&said).trim().to_owned(),
    )
}

/// A real `git merge` through the installed driver: two branches changed the
/// same AI context.
#[test]
fn a_merge_of_two_ai_contexts_stops_and_either_side_can_be_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    issue_with_a_comment(path);
    let git = |args: &[&str]| {
        let (ok, said) = git_in(path, args);
        assert!(ok, "git {args:?}: {said}");
        said
    };
    let file = path.join(git(&["grep", "-l", "-e", "^number: 1$", "--", "issues"]));
    let plain = std::fs::read_to_string(&file).unwrap();
    let with = |summary: &str| {
        plain.replace(
            "\nstatus:",
            &format!("\nai_context:\n  version: 1\n  summary: {summary}\n  acceptance:\n    - one\nstatus:"),
        )
    };
    let commit = |text: &str| {
        std::fs::write(&file, text).unwrap();
        git(&["commit", "-qam", "edit"]);
    };
    commit(&with("Base"));
    let main = git(&["branch", "--show-current"]);
    git(&["switch", "-qc", "other"]);
    commit(&with("Theirs"));
    git(&["switch", "-q", &main]);
    commit(&with("Ours"));

    let (merged, said) = git_in(path, &["merge", "other"]);
    assert!(!merged, "a conflict is never settled silently: {said}");
    // git on Windows may write the merged file with CRLF.
    let text = std::fs::read_to_string(&file).unwrap();
    let text = text.replace("\r\n", "\n");
    for part in [
        "<<<<<<< ours\nai_context:\n  version: 1\n  summary: Ours\n",
        "=======\nai_context:\n  version: 1\n  summary: Theirs\n",
    ] {
        assert!(text.contains(part), "{text}");
    }

    // Keep theirs: drop the markers and the other two sections.
    let (before, rest) = text.split_once("<<<<<<< ours\n").unwrap();
    let (theirs, after) = rest
        .split_once("=======\n")
        .unwrap()
        .1
        .split_once(">>>>>>> theirs\n")
        .unwrap();
    std::fs::write(&file, format!("{before}{theirs}{after}")).unwrap();
    git(&["commit", "-qam", "merge"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), with("Theirs"));
    let show = dit(path, &["issue", "show", "#1"]);
    assert!(show.status.success(), "{}", stderr(&show));
    assert!(stdout(&show).contains("Ship it"));
}

/// Run dit with a text on its standard input.
fn dit_reading(cwd: &Path, args: &[&str], input: &str) -> Output {
    use std::io::Write;
    let mut child = command(cwd)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // The command may refuse before it has read everything.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

const BRIEF: &str = "\
version: 1
summary: Draf faktur dipulihkan saat editor dibuka kembali.
acceptance:
  - Draf terakhir kembali.
  - \"Batas waktu: tujuh hari.\"
out_of_scope:
  - Faktur yang sudah dikirim
docs:
  - docs/decisions/retensi.md
";

#[test]
fn an_ai_context_is_set_shown_and_cleared_from_the_command_line() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    issue_with_a_comment(path);
    let set = ["issue", "context", "set", "#1", "--file", "-"];

    let none = dit(path, &["issue", "context", "show", "#1"]);
    assert!(none.status.success());
    assert_eq!(stdout(&none), "");
    assert!(stderr(&none).contains("no AI context"));

    let done = dit_reading(path, &set, BRIEF);
    assert!(done.status.success(), "{}", stderr(&done));
    assert!(stdout(&done).starts_with("updated "), "{}", stdout(&done));
    let shown = dit(path, &["issue", "context", "show", "#1"]);
    assert_eq!(stdout(&shown), BRIEF);
    // What it prints is what it reads.
    let again = dit_reading(path, &set, &stdout(&shown));
    assert!(
        stdout(&again).starts_with("unchanged "),
        "{}",
        stdout(&again)
    );

    let issue = stdout(&dit(path, &["issue", "show", "#1"]));
    assert!(
        issue.contains(&format!("\n-- ai context --\n{BRIEF}")),
        "{issue}"
    );
    assert!(issue.contains(" ai_context: written  ("), "{issue}");
    let page = context_json(path, &[]);
    assert_eq!(
        page["sections"]["ai_context"]["content"]["acceptance"][1],
        "Batas waktu: tujuh hari."
    );

    let gone = dit(path, &["issue", "context", "clear", "#1"]);
    assert!(gone.status.success(), "{}", stderr(&gone));
    let gone = dit(path, &["issue", "context", "clear", "#1"]);
    assert!(stdout(&gone).starts_with("unchanged "), "{}", stdout(&gone));
    let issue = stdout(&dit(path, &["issue", "show", "#1"]));
    assert!(issue.contains(" ai_context: removed  ("), "{issue}");
    assert!(!issue.contains("-- ai context --"), "{issue}");
}

#[test]
fn a_comment_that_goes_with_a_reworded_item_is_named() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    issue_with_a_comment(path);
    let set = ["issue", "context", "set", "#1", "--file", "-"];
    assert!(dit_reading(path, &set, BRIEF).status.success());
    let (_, file) = git_in(path, &["grep", "-l", "-e", "^number: 1$", "--", "issues"]);
    let file = path.join(file);
    let text = std::fs::read_to_string(&file).unwrap();
    let commented = text.replace(
        "    - Draf terakhir kembali.\n",
        "    # agreed with legal\n    - Draf terakhir kembali. # Budi \u{1b}[31masked\n",
    );
    assert_ne!(commented, text);
    std::fs::write(&file, commented).unwrap();
    git_in(path, &["commit", "-qam", "by hand"]);

    let more = BRIEF.replace("out_of_scope:", "  - Ketiga\nout_of_scope:");
    let kept = dit_reading(path, &set, &more);
    assert!(stdout(&kept).starts_with("updated "), "{}", stdout(&kept));
    assert_eq!(stderr(&kept), "");

    let reworded = dit_reading(path, &set, &more.replace("terakhir", "terbaru"));
    assert!(reworded.status.success());
    let said = stderr(&reworded);
    assert!(
        said.contains("not kept") && said.contains("# Budi  [31masked"),
        "{said:?}"
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("    # agreed with legal\n    - Draf terbaru kembali.\n"),
        "{text}"
    );
}

#[test]
fn an_ai_context_that_breaks_a_rule_is_refused_naming_the_field() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    issue_with_a_comment(path);
    let set = ["issue", "context", "set", "#1", "--file", "-"];
    let eleven = format!("summary: x\nacceptance:\n{}", "  - a\n".repeat(11));
    for (input, says) in [
        ("sumary: x\n", "unknown key `sumary`"),
        ("summary: x\nnot a line\n", "line 2"),
        (eleven.as_str(), "acceptance"),
        ("summary: x\ndocs:\n  - /etc/passwd\n", "docs item 1"),
        ("summary: x\u{1b}]0;y\u{7}\n", "summary"),
        ("summary: ship IT\n", "repeats the title"),
        ("", "summary"),
    ] {
        let out = dit_reading(path, &set, input);
        assert_eq!(out.status.code(), Some(1), "{input}");
        let said = stderr(&out);
        assert!(said.contains("not saved") && said.contains(says), "{said}");
        assert!(!said.contains('\u{1b}'), "{said:?}");
    }
    let shown = dit(path, &["issue", "context", "show", "#1"]);
    assert_eq!(stdout(&shown), "");
}

#[test]
fn a_lane_check_names_what_is_missing_and_an_invalid_block_can_be_read() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    assert!(dit(path, &["init"]).status.success());
    for title in ["Briefed", "Plain", "Broken"] {
        let new = ["issue", "new", title, "--lane", "backend"];
        assert!(dit(path, &new).status.success());
    }
    let set = ["issue", "context", "set", "#1", "--file", "-"];
    let done = dit_reading(path, &set, "summary: x\ncode:\n  - web:src/**\n");
    assert!(done.status.success(), "{}", stderr(&done));
    let (_, file) = git_in(path, &["grep", "-l", "-e", "^number: 3$", "--", "issues"]);
    let file = path.join(file);
    let text = std::fs::read_to_string(&file).unwrap();
    let broken = text.replace(
        "\nstatus:",
        "\nai_context:\n  version: 1\n  x: \u{1b}c\nstatus:",
    );
    std::fs::write(&file, broken).unwrap();
    git_in(path, &["commit", "-qam", "by hand"]);

    let check = dit(path, &["issue", "context", "check", "--lane", "backend"]);
    assert!(check.status.success(), "{}", stderr(&check));
    let said = stdout(&check);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines[0],
        "lane backend: 3 open issues — 1 with an AI context, 1 without, 1 that cannot be read"
    );
    assert!(lines[1].starts_with("#1 "), "{said}");
    assert!(
        lines[1].ends_with("Briefed — no acceptance · web:src/** (not_registered)"),
        "{said}"
    );
    assert!(lines[2].contains(" absent ") && lines[2].ends_with("Plain"));
    assert!(
        lines[3].ends_with("Broken — cannot be read: summary: missing"),
        "{said}"
    );

    let show = dit(path, &["issue", "context", "show", "#3"]);
    assert_eq!(show.status.code(), Some(1));
    assert_eq!(stdout(&show), "ai_context:\n  version: 1\n  x:  c\n");
    assert!(stderr(&show).contains("summary: missing"));
    let issue = stdout(&dit(path, &["issue", "show", "#3"]));
    assert!(
        issue.contains("-- ai context --\nthis one cannot be read: summary: missing\n"),
        "{issue}"
    );
}

/// Every command and the session-start hook refuse a cache folder that came
/// from git, in a plain sentence and without touching it. `dit doctor` reports
/// it, although an ignore rule for the folder is in place.
#[test]
fn a_cache_from_git_is_refused_by_every_command_and_reported_by_doctor() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let ok = |args: &[&str]| {
        let out = dit(&ws, args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        stdout(&out)
    };
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(&ws).output();
        assert!(out.as_ref().unwrap().status.success(), "{args:?}: {out:?}");
    };
    ok(&["init"]);
    ok(&["issue", "new", "Login"]);
    std::fs::remove_dir_all(ws.join(".dit-cache")).unwrap();
    std::fs::create_dir_all(ws.join(".dit-cache")).unwrap();
    std::fs::write(ws.join(".dit-cache/brief.last"), "crafted").unwrap();
    git(&["add", "-f", ".dit-cache"]);
    git(&["commit", "-q", "-m", "a crafted cache"]);

    let repair = "`git rm -rf .dit-cache`";
    for args in [
        &["list"][..],
        &["issue", "new", "Another"],
        &["ai", "brief", "--remember"],
        &["sync"],
        &["reindex"],
        &["init"],
        &["workspace", "current"],
        &["ui", "--port", "0"],
    ] {
        let out = dit(&ws, args);
        assert!(!out.status.success(), "{args:?}: {}", stdout(&out));
        assert!(stderr(&out).contains(repair), "{args:?}: {}", stderr(&out));
    }
    let doctor = dit(&ws, &["doctor"]);
    assert_eq!(doctor.status.code(), Some(1), "{}", stderr(&doctor));
    let said = stdout(&doctor);
    let line = said.lines().find(|l| l.contains("cache-ignored")).unwrap();
    assert!(
        line.starts_with("[ERROR]") && line.contains(repair),
        "{said}"
    );
    let left: Vec<_> = std::fs::read_dir(ws.join(".dit-cache")).unwrap().collect();
    assert_eq!(left.len(), 1, "nothing was written: {left:?}");

    git(&["rm", "-rfq", ".dit-cache"]);
    git(&["commit", "-q", "-m", "remove DIT's cache"]);
    assert!(ok(&["list"]).contains("Login"));
    assert!(ok(&["doctor"]).contains("[ ok  ] cache-ignored"));
}
