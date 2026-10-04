//! Updates for the menu bar app (ADR 0032): ask the `dit` in this bundle
//! whether a newer release exists — the only network call, made by the
//! updater the CLI already has — and install one through Homebrew when
//! Homebrew installed the app, or open the release page when it did not.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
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
    /// Homebrew installed the version but this app was not restarted — it
    /// runs the old binary until someone quits and opens it.
    Installed(String),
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

/// The file Homebrew's output for the last update goes to, and the one its
/// exit status is written to when it ends, both in [`update_log_dir`].
pub const LOG_FILE: &str = "update.log";
pub const STATUS_FILE: &str = "update.status";

/// How long the menu waits for Homebrew before calling the update stuck.
const UPDATE_PATIENCE: Duration = Duration::from_secs(30 * 60);

/// `~/Library/Logs/DIT`, where an update's output is kept for whoever asks
/// why it stopped.
pub fn update_log_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join("Library/Logs/DIT"))
}

/// `brew upgrade --cask dit`, started detached: a subshell starts it in the
/// background and exits at once, so Homebrew's parent becomes launchd.
/// Homebrew refuses to quit an app it is running inside — it walks its own
/// ancestry — and only an app it quit is one it opens again after the
/// upgrade. Started as this app's child, it did neither, and the old
/// version kept running. The output and the exit status go to files, the
/// one way a detached process can still report back.
pub fn detached_upgrade(brew: &Path, logs: &Path) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            r#"mkdir -p "$1" && rm -f "$1/update.status" && ( "$2" upgrade --cask dit >"$1/update.log" 2>&1; echo $? >"$1/update.status" ) &"#,
            "sh",
        ])
        .arg(logs)
        .arg(brew)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// How a detached update ended, read from its status file; `None` while it
/// is still running. Success while this app still runs means Homebrew could
/// not quit it, so the new version waits for a restart.
pub fn update_outcome(status: Option<&str>, version: &str, log: &Path) -> Option<UpdateState> {
    let code = status?.trim();
    Some(if code == "0" {
        UpdateState::Installed(version.to_owned())
    } else {
        UpdateState::Failed(format!(
            "the update stopped — Homebrew's output is in {}",
            log.display()
        ))
    })
}

/// Run the update: Homebrew, detached, quits this app, replaces it and opens
/// it again. Until then the menu says "Updating…"; if Homebrew ends while
/// this app is still here, the menu says how it ended.
pub fn start_update(brew: &Path, version: &str, state: Arc<Mutex<UpdateState>>) {
    let Some(logs) = update_log_dir() else {
        *lock(&state) =
            UpdateState::Failed("there is no home folder to keep the update's log in".into());
        return;
    };
    *lock(&state) = UpdateState::Updating(version.to_owned());
    match detached_upgrade(brew, &logs).status() {
        Ok(started) if started.success() => {}
        Ok(_) | Err(_) => {
            *lock(&state) = UpdateState::Failed("cannot start Homebrew".into());
            return;
        }
    }
    let version = version.to_owned();
    let _ = std::thread::Builder::new()
        .name("dit-update".into())
        .spawn(move || {
            let status = logs.join(STATUS_FILE);
            let log = logs.join(LOG_FILE);
            let started = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let written = std::fs::read_to_string(&status).ok();
                if let Some(outcome) = update_outcome(written.as_deref(), &version, &log) {
                    *lock(&state) = outcome;
                    return;
                }
                if started.elapsed() > UPDATE_PATIENCE {
                    *lock(&state) = UpdateState::Failed(format!(
                        "Homebrew has not finished — its output is in {}",
                        log.display()
                    ));
                    return;
                }
            }
        });
}

fn lock(state: &Mutex<UpdateState>) -> std::sync::MutexGuard<'_, UpdateState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// The bug this guards: started as the app's own child, `brew` saw the
    /// app among its ancestors and refused to quit it — so the old version
    /// kept running and nothing reopened the new one. Launched detached,
    /// `brew`'s ancestry runs to launchd without passing through the app.
    #[cfg(unix)]
    #[test]
    fn homebrew_runs_detached_and_its_outcome_is_written_down() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let brew = tmp.path().join("brew");
        let parent = tmp.path().join("parent");
        std::fs::write(
            &brew,
            format!(
                // Every ancestor up to launchd, the walk Homebrew makes.
                "#!/bin/sh\np=$$; chain=''\nwhile [ \"$p\" -gt 1 ]; do p=$(ps -o ppid= -p $p | tr -d ' '); chain=\"$chain $p\"; done\necho $chain > '{}'\necho \"upgrading $*\"\nexit 3\n",
                parent.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();
        let logs = tmp.path().join("Logs/DIT");

        let status = detached_upgrade(&brew, &logs).status().unwrap();
        assert!(status.success(), "the launcher returns at once");
        let file = logs.join(STATUS_FILE);
        let mut waited = 0;
        while !file.exists() && waited < 100 {
            std::thread::sleep(Duration::from_millis(50));
            waited += 1;
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "3");
        let chain = std::fs::read_to_string(&parent).unwrap();
        let ancestors: Vec<&str> = chain.split_whitespace().collect();
        assert_eq!(
            ancestors.last(),
            Some(&"1"),
            "the walk ends at launchd: {chain}"
        );
        assert!(
            !ancestors.contains(&std::process::id().to_string().as_str()),
            "the process that launched brew is not among its ancestors: {chain}"
        );
        let log = std::fs::read_to_string(logs.join(LOG_FILE)).unwrap();
        assert!(log.contains("upgrading upgrade --cask dit"), "{log}");
    }

    #[test]
    fn an_update_s_outcome_is_read_from_its_status() {
        let log = Path::new("/Users/x/Library/Logs/DIT/update.log");
        assert_eq!(update_outcome(None, "0.16.0", log), None, "still running");
        assert_eq!(
            update_outcome(Some("0\n"), "0.16.0", log),
            Some(UpdateState::Installed("0.16.0".into()))
        );
        match update_outcome(Some("1"), "0.16.0", log) {
            Some(UpdateState::Failed(why)) => assert!(why.contains("update.log"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
}
