//! Where releases are published (ADR 0044): the public repository `faridlab/dit`.
//!
//! DIT was developed in a private repository before, and nobody else can download
//! from that one. Every place that tells a person or a program where to
//! fetch DIT has to name the public release repository, or `brew install`,
//! `dit upgrade` and the tray's update link stop working for everyone. One test
//! reads them all, so they cannot drift apart.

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
        ci.contains("            scripts/install.sh\n"),
        "the release workflow must attach scripts/install.sh to the release"
    );
}

#[test]
fn the_release_workflow_publishes_only_in_its_own_repository() {
    let ci = read(".github/workflows/ci.yml");
    let uploads = ci.matches("softprops/action-gh-release@").count();
    assert_eq!(
        uploads, 2,
        "the tarballs and DIT.app with its cask are each uploaded once"
    );
    assert!(
        !ci.contains("repository: ") && !ci.contains("DIT_RELEASES_TOKEN"),
        "a release is built and published in {RELEASE_REPO} itself, with no token for another repository"
    );
}
