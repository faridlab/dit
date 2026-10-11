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
