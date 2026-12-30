//! Where releases are published (ADR 0044): the public repository `faridlab/dit`.
//!
//! DIT was developed in a private repository before, and nobody else can download
//! from that one. Every place that tells a person or a program where to
//! fetch DIT has to name the public release repository, or `brew install`,
//! `dit upgrade` and the tray's update link stop working for everyone. One test
//! reads them all, so they cannot drift apart.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;

const RELEASE_REPO: &str = "faridlab/dit";
const FORMER_REPO: &str = "faridlab/dit-cli";

fn read(path: &str) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    assert!(!text.is_empty(), "{path} is missing or empty");
    text
}

#[test]
fn every_download_location_names_the_public_release_repository() {
    let places = [
        (
            "crates/dit-cli/src/upgrade.rs",
            format!("https://api.github.com/repos/{RELEASE_REPO}\""),
        ),
        (
            "crates/dit-tray/src/update.rs",
            format!("https://github.com/{RELEASE_REPO}/releases/latest\""),
        ),
        (
            "packaging/homebrew/dit.rb",
            format!("https://github.com/{RELEASE_REPO}/releases/download/"),
        ),
        ("scripts/install.sh", format!("repo=\"{RELEASE_REPO}\"")),
    ];
    for (path, expected) in places {
        let text = read(path);
        assert!(
            text.contains(&expected),
            "{path} must fetch releases from {RELEASE_REPO}: expected `{expected}`"
        );
        assert!(
            !text.contains(FORMER_REPO),
            "{path} still names the private former repository {FORMER_REPO}"
        );
    }
}

#[test]
fn the_one_line_install_reads_the_installer_from_the_public_release() {
    let readme = read("README.md");
    let line = format!(
        "curl -fsSL https://github.com/{RELEASE_REPO}/releases/latest/download/install.sh | bash"
    );
    assert!(
        readme.contains(&line),
        "README.md must install with `{line}`"
    );
    let ci = read(".github/workflows/ci.yml");
    assert!(
        ci.contains("cp scripts/install.sh dist/") && ci.contains("            dist/install.sh\n"),
        "the release workflow must attach scripts/install.sh to the release"
    );
}

#[test]
fn the_release_workflow_publishes_only_in_its_own_repository() {
    let ci = read(".github/workflows/ci.yml");
    assert_eq!(
        ci.matches("gh release create").count(),
        1,
        "one job publishes all files of a release together"
    );
    assert!(
        !ci.contains("action-gh-release"),
        "a build job must not publish its own files: the release would be public before it is complete"
    );
    assert!(
        !ci.contains("repository: ") && !ci.contains("DIT_RELEASES_TOKEN"),
        "a release is built and published in {RELEASE_REPO} itself, with no token for another repository"
    );
}

/// The build jobs of 0.23.0 published their files one by one. Two were
/// cancelled, so the latest release had no installer and no build for Apple
/// silicon until they ran again.
#[cfg(unix)]
#[test]
fn a_release_with_a_missing_or_damaged_file_is_not_published() {
    use std::path::Path;
    use std::process::Command;

    let check = |dir: &Path| {
        let out = Command::new("bash")
            .arg("scripts/check-release-files.sh")
            .arg(dir)
            .output()
            .expect("bash runs");
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), text)
    };
    // The digest of an empty file, so that the test needs no tool to make one.
    let digest = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let archives = [
        "dit-x86_64-unknown-linux-gnu.tar.gz",
        "dit-aarch64-unknown-linux-gnu.tar.gz",
        "dit-x86_64-unknown-linux-musl.tar.gz",
        "dit-aarch64-unknown-linux-musl.tar.gz",
        "dit-aarch64-apple-darwin.tar.gz",
        "dit-x86_64-apple-darwin.tar.gz",
        "DIT-macos.zip",
    ];
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let dir = tmp.path();
    for name in archives {
        fs::write(dir.join(name), "").expect("write");
        fs::write(
            dir.join(format!("{name}.sha256")),
            format!("{digest}  {name}\n"),
        )
        .expect("write");
    }
    fs::write(dir.join("dit.rb"), "cask").expect("write");
    fs::write(dir.join("install.sh"), "installer").expect("write");
    assert_eq!(check(dir), (true, String::new()));

    for missing in ["install.sh", "dit-aarch64-apple-darwin.tar.gz"] {
        let kept = fs::read(dir.join(missing)).expect("read");
        fs::remove_file(dir.join(missing)).expect("remove");
        let (complete, said) = check(dir);
        assert!(!complete && said.contains(missing), "{missing}: {said}");
        fs::write(dir.join(missing), kept).expect("write");
    }

    fs::write(dir.join("unexpected.txt"), "").expect("write");
    let (complete, said) = check(dir);
    assert!(!complete && said.contains("unexpected.txt"), "{said}");
    fs::remove_file(dir.join("unexpected.txt")).expect("remove");

    fs::write(dir.join("DIT-macos.zip"), "cut off").expect("write");
    let (complete, said) = check(dir);
    assert!(!complete && said.contains("DIT-macos.zip"), "{said}");
}
