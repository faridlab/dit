//! Remotes a team server clones from (ADR 0037): only what a forge serves,
//! never a URL that runs a command or reads the server's own disk.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use dit_vcs::remote::CheckedRemote;

#[test]
fn a_forge_url_is_accepted_as_written() {
    for url in [
        "git@github.com:acme/plan.git",
        "git@gitlab.example.com:group/sub/plan.git",
        "ssh://git@github.com/acme/plan.git",
        "ssh://git@git.example.com:2222/acme/plan.git",
        "https://github.com/acme/plan.git",
        "https://git.example.com:8443/acme/plan",
        "  https://github.com/acme/plan.git  ",
    ] {
        let checked = CheckedRemote::parse(url).unwrap_or_else(|e| panic!("{url}: {e}"));
        assert_eq!(checked.as_str(), url.trim());
    }
}

#[test]
fn anything_that_could_run_a_command_or_read_the_disk_is_refused() {
    for url in [
        // git's remote helpers run programs
        "ext::sh -c touch% /tmp/pwned",
        "fd::17",
        "transport::anything",
        // the server's own disk
        "file:///etc",
        "/var/lib/dit/other",
        "../other",
        "C:\\repos\\plan",
        // options smuggled in as a URL
        "-uploadpack=touch /tmp/pwned",
        "--upload-pack=x",
        "git@github.com:-oProxyCommand=x",
        "ssh://-oProxyCommand=x/acme/plan",
        // credentials do not belong in a URL kept in .git/config
        "https://user:token@github.com/acme/plan.git",
        "https://token@github.com/acme/plan.git",
        // unencrypted, or not a forge protocol DIT clones
        "http://github.com/acme/plan.git",
        "git://github.com/acme/plan.git",
        // malformed
        "",
        "https://",
        "https:///plan.git",
        "github.com:acme/plan.git",
        "git@github.com:",
        "https://github.com/acme/plan.git\nx",
        "https://github.com/ac me/plan.git",
    ] {
        assert!(CheckedRemote::parse(url).is_err(), "{url:?} was accepted");
    }
}

#[cfg(unix)]
#[test]
fn the_server_key_is_made_once_and_never_replaced() {
    use dit_vcs::remote::ensure_ssh_key;
    let home = tempfile::tempdir().unwrap();
    let first = ensure_ssh_key(home.path()).unwrap();
    assert!(first.starts_with("ssh-ed25519 "), "{first}");
    let again = ensure_ssh_key(home.path()).unwrap();
    assert_eq!(first, again, "an existing key is kept");

    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(home.path().join(".ssh/id_ed25519"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
}

/// What git 2.45 and OpenSSH 9.7 printed against a real `sshd` whose key,
/// accepted keys and repository were changed one at a time, and what hosted
/// forges print for the same refusals. Both programs exit 128 whatever went
/// wrong, so the words are the only signal there is.
#[test]
fn a_failure_a_person_must_fix_is_told_from_one_that_passes() {
    use dit_vcs::RemoteFailure as F;
    let unreadable = "\nfatal: Could not read from remote repository.\n\nPlease make sure you \
                      have the correct access rights\nand the repository exists.";
    let changed = "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\n\
         @    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n\
         @@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\n\
         IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\n\
         Offending ED25519 key in /root/.ssh/known_hosts:1\n\
         Host key for localhost has changed and you have requested strict checking.\n\
         Host key verification failed.";
    for (text, want) in [
        (changed, F::HostKeyChanged),
        ("Host key verification failed.", F::HostKeyUnknown),
        (
            "git@localhost: Permission denied (publickey,keyboard-interactive).",
            F::AccessRefused,
        ),
        (
            "Received disconnect from 10.0.0.2 port 22:2: Too many authentication failures",
            F::AccessRefused,
        ),
        (
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            F::AccessRefused,
        ),
        (
            "fatal: 'none.git' does not appear to be a git repository",
            F::RepositoryMissing,
        ),
        ("ERROR: Repository not found.", F::RepositoryMissing),
        (
            "remote: Repository not found.\n\
             fatal: repository 'https://github.com/acme/none.git/' not found",
            F::RepositoryMissing,
        ),
        ("fatal: couldn't find remote ref main", F::BranchMissing),
        (
            "remote: protected\nTo localhost:repo.git\n ! [remote rejected] main -> main \
             (pre-receive hook declined)\nerror: failed to push some refs to 'localhost:repo.git'",
            F::PushRefused,
        ),
        (
            "ERROR: The key you are authenticating with has been marked as read only.",
            F::PushRefused,
        ),
        (
            "fatal: unable to access 'https://forge/x/': SSL certificate problem: certificate has \
             expired",
            F::Certificate,
        ),
        (
            "ssh: connect to host localhost port 22: Connection refused",
            F::Temporary,
        ),
        (
            "ssh: Could not resolve hostname forge.invalid: nodename nor servname provided, or \
             not known",
            F::Temporary,
        ),
        (
            "kex_exchange_identification: read: Connection reset by peer",
            F::Temporary,
        ),
        (
            "fatal: unable to access 'https://forge/x/': The requested URL returned error: 503",
            F::Temporary,
        ),
        // Two machines pushed in the same second: the next sync takes it.
        (
            " ! [rejected]        main -> main (fetch first)",
            F::Temporary,
        ),
        (
            " ! [remote rejected] main -> main (cannot lock ref 'refs/heads/main': is at a1 but \
             expected b2)",
            F::Temporary,
        ),
        ("something no list holds", F::Unrecognised),
        ("", F::Unrecognised),
    ] {
        let got = F::of(&format!("{text}{unreadable}"));
        assert_eq!(got, want, "{text}");
        assert_eq!(got.needs_a_person(), want != F::Temporary, "{text}");
    }
}

/// The words are matched in English, so git is asked to speak it whatever
/// the machine's language is; only a failure to reach the remote is judged.
#[test]
fn only_a_fetch_or_a_push_that_failed_is_judged() {
    use dit_vcs::{RemoteFailure, Repo};
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::init(tmp.path()).unwrap();
    repo.add_remote("origin", &tmp.path().join("gone.git"))
        .unwrap();
    let fetch = repo.fetch("origin", "main").unwrap_err();
    assert_eq!(
        fetch.remote_failure(),
        Some(RemoteFailure::RepositoryMissing),
        "{fetch}"
    );
    let local = repo.git(&["rev-parse", "no-such-revision"]).unwrap_err();
    assert_eq!(local.remote_failure(), None, "{local}");
}
