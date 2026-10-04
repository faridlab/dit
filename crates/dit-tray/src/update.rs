//! Updates for the menu bar app (ADR 0032): ask the `dit` in this bundle
//! whether a newer release exists — the only network call, made by the
//! updater the CLI already has — and install one through Homebrew when
//! Homebrew installed the app, or open the release page when it did not.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often the app asks on its own.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Where a release is described, for an app Homebrew did not install.
pub const RELEASES_PAGE: &str = "https://github.com/faridlab/dit-cli/releases/latest";

/// Where Homebrew lives on Apple silicon and on Intel Macs.
const BREWS: [&str; 2] = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"];
const CASKROOMS: [&str; 2] = ["/opt/homebrew/Caskroom/dit", "/usr/local/Caskroom/dit"];

/// What the menu says about updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    /// Not asked yet, or the last check could not reach the network.
    Unknown,
    Checking,
    Current,
    Available(String),
    /// `brew upgrade` is running; it will quit and reopen this app.
    Updating(String),
    Failed(String),
}

/// `dit upgrade --check`'s line, read.
pub fn parse_check(line: &str) -> Option<UpdateState> {
    match line.trim().split_once(' ') {
        Some(("update", version)) if !version.is_empty() => {
            Some(UpdateState::Available(version.to_owned()))
        }
        Some(("current", _)) => Some(UpdateState::Current),
        _ => None,
    }
}

/// How an update is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateAction {
    /// Homebrew installed this app: `brew upgrade --cask dit`.
    Brew(PathBuf),
    /// Anything else: show the release page; never overwrite our own files.
    ReleasePage,
}

/// Decide from where things are: a `brew` that exists, and a `dit` cask it
/// keeps. Taken as arguments so the decision can be tested anywhere.
pub fn update_action(brews: &[&Path], caskrooms: &[&Path]) -> UpdateAction {
    let installed_by_brew = caskrooms.iter().any(|c| c.is_dir());
    match brews.iter().find(|b| b.is_file()) {
        Some(brew) if installed_by_brew => UpdateAction::Brew(brew.to_path_buf()),
        _ => UpdateAction::ReleasePage,
    }
}

/// The action on this Mac.
pub fn this_machines_action() -> UpdateAction {
    let brews: Vec<&Path> = BREWS.iter().map(Path::new).collect();
    let caskrooms: Vec<&Path> = CASKROOMS.iter().map(Path::new).collect();
    update_action(&brews, &caskrooms)
}

/// A thread that checks at start, every [`CHECK_EVERY`], and whenever the
/// returned sender is poked. Its answers land in `state`.
pub fn spawn_checker(dit: PathBuf, state: Arc<Mutex<UpdateState>>) -> Sender<()> {
    let (tx, rx) = mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("dit-update-check".into())
        .spawn(move || loop {
            // An update already under way is not interrupted by a check.
            if !matches!(*lock(&state), UpdateState::Updating(_)) {
                *lock(&state) = UpdateState::Checking;
                let answer = ask(&dit);
                let mut current = lock(&state);
                if !matches!(*current, UpdateState::Updating(_)) {
                    *current = answer;
                }
            }
            match rx.recv_timeout(CHECK_EVERY) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        });
    tx
}

fn ask(dit: &Path) -> UpdateState {
    let out = Command::new(dit)
        .args(["upgrade", "--check"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(out) if out.status.success() => {
            parse_check(&String::from_utf8_lossy(&out.stdout)).unwrap_or(UpdateState::Unknown)
        }
        // Offline or rate-limited: say nothing rather than alarm anyone.
        _ => UpdateState::Unknown,
    }
}

/// Run the update. Homebrew quits this app, replaces it and opens it again;
/// its output goes nowhere on purpose — a pipe to this process would break
/// the moment the app quits, and kill Homebrew halfway. If Homebrew stops
/// while this app is still here, the menu says so.
pub fn start_update(brew: &Path, version: &str, state: Arc<Mutex<UpdateState>>) {
    *lock(&state) = UpdateState::Updating(version.to_owned());
    let child = Command::new(brew)
        .args(["upgrade", "--cask", "dit"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            let _ = std::thread::Builder::new()
                .name("dit-update".into())
                .spawn(move || {
                    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
                    let mut s = lock(&state);
                    *s = if ok {
                        // Homebrew had nothing to do, or reopened us already.
                        UpdateState::Current
                    } else {
                        UpdateState::Failed(
                            "the update stopped — run `brew upgrade --cask dit` in Terminal to see why"
                                .into(),
                        )
                    };
                });
        }
        Err(e) => *lock(&state) = UpdateState::Failed(format!("cannot run Homebrew: {e}")),
    }
}

fn lock(state: &Mutex<UpdateState>) -> std::sync::MutexGuard<'_, UpdateState> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_check_line_is_read_as_the_cli_writes_it() {
        assert_eq!(
            parse_check("update 0.15.0\n"),
            Some(UpdateState::Available("0.15.0".into()))
        );
        assert_eq!(parse_check("current 0.14.0"), Some(UpdateState::Current));
        assert_eq!(parse_check(""), None);
        assert_eq!(parse_check("update "), None);
    }

    #[test]
    fn homebrew_updates_only_an_app_it_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let brew = tmp.path().join("brew");
        std::fs::write(&brew, "").unwrap();
        let cask = tmp.path().join("Caskroom/dit");
        std::fs::create_dir_all(&cask).unwrap();
        let none = tmp.path().join("nowhere");

        assert_eq!(
            update_action(&[&brew], &[&cask]),
            UpdateAction::Brew(brew.clone())
        );
        assert_eq!(update_action(&[&brew], &[&none]), UpdateAction::ReleasePage);
        assert_eq!(update_action(&[&none], &[&cask]), UpdateAction::ReleasePage);
    }
}
