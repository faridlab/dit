//! The background sync loop (ADR 0036): what moves commits between machines
//! without anyone running `dit sync`. One [`SyncLoop`] per workspace this
//! machine has switched on, polled by the server's [`supervise`] thread or by
//! `dit sync --watch`.
//!
//! A loop holds its own `Dit` on the workspace — exactly what a `dit sync`
//! from another terminal does — so a slow network never holds the server's
//! handle, and the server sees what arrived through its file watcher
//! (ADR 0017) like any other commit.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dit_store::atomic;
use dit_vcs::{Repo, SyncOptions, VcsError};
use tracing::{info, warn};

use crate::{Dit, DitError, Registry};

/// How long the local HEAD must stay put after moving before the loop
/// pushes it: a burst of commits goes out as one push.
pub const NUDGE_SETTLE: Duration = Duration::from_secs(2);

/// How often the supervisor rereads the workspace list, so switching sync
/// on or off takes effect without restarting the server.
const RELOAD_EVERY: Duration = Duration::from_secs(5);

/// The cache file a syncing process stamps with who it is, when it last
/// synced and how that went (ADR 0036). Other processes on the machine leave
/// the syncing to a fresh stamp. Disposable, like everything in the cache.
pub const SYNC_STAMP: &str = "sync.json";

/// What one sync attempt came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncState {
    Synced {
        pulled: usize,
        pushed: usize,
    },
    /// Nothing to sync with: the workspace has no such remote.
    NoRemote,
    /// The remote could not be reached for now.
    Offline(String),
    /// The remote cannot be synced with until a person changes something: a
    /// host key, an access key, the repository. The first line says what, in
    /// plain words; git's own follow.
    Blocked(String),
    /// Files in the working tree that are not committed; a rebase would
    /// overwrite them, so nothing moves until they are committed or removed.
    Dirty(String),
    /// A rebase stopped on these files; a person resolves them.
    NeedsHuman(Vec<PathBuf>),
    /// A writer held the workspace, or another process here already syncs.
    Deferred(String),
    /// Something that will not fix itself, such as a missing merge driver.
    Failed(String),
}

impl SyncState {
    /// One word or two for a status line and the stamp.
    pub fn label(&self) -> &'static str {
        match self {
            SyncState::Synced { .. } => "synced",
            SyncState::NoRemote => "no remote",
            SyncState::Offline(_) => "offline",
            SyncState::Blocked(_) => "cannot sync",
            SyncState::Dirty(_) => "dirty tree",
            SyncState::NeedsHuman(_) => "needs a human",
            SyncState::Deferred(_) => "deferred",
            SyncState::Failed(_) => "failed",
        }
    }

    /// The rest of the story, for a person.
    pub fn detail(&self) -> String {
        match self {
            SyncState::Synced { pulled, pushed } => format!("pulled {pulled}, pushed {pushed}"),
            SyncState::NoRemote => "the workspace has no remote to sync with".to_owned(),
            SyncState::Offline(why)
            | SyncState::Blocked(why)
            | SyncState::Deferred(why)
            | SyncState::Failed(why) => why.clone(),
            SyncState::Dirty(files) => format!(
                "uncommitted changes ({files}) — commit or remove them so this machine can sync"
            ),
            SyncState::NeedsHuman(paths) => paths
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

/// One workspace's loop. [`SyncLoop::poll`] it about once a second.
pub struct SyncLoop {
    root: PathBuf,
    every: Duration,
    remote: String,
    branch: String,
    dit: Option<Dit>,
    due: Instant,
    seen_head: Option<String>,
    moved_at: Option<Instant>,
    /// On a team server: the loop's own workspace handle is confined too,
    /// so its reindex never reads a linked checkout (ADR 0037).
    confined: bool,
}

// The workspace handle has no useful debug form; the rest says which loop.
impl std::fmt::Debug for SyncLoop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncLoop")
            .field("root", &self.root)
            .field("every", &self.every)
            .field("remote", &self.remote)
            .field("branch", &self.branch)
            .finish()
    }
}

impl SyncLoop {
    /// A loop on `root` syncing every `every`, and soon after the local HEAD
    /// moves. The first poll syncs at once.
    pub fn new(root: &Path, every: Duration) -> SyncLoop {
        SyncLoop {
            root: root.to_path_buf(),
            every,
            remote: "origin".to_owned(),
            branch: "main".to_owned(),
            dit: None,
            due: Instant::now(),
            seen_head: None,
            moved_at: None,
            confined: false,
        }
    }

    /// Confine the loop's workspace handle (ADR 0037), as a team server does
    /// with every workspace it serves.
    pub fn confined(mut self) -> SyncLoop {
        self.confined = true;
        self
    }

    /// Sync with another remote or branch than `origin`/`main`.
    pub fn with_remote(mut self, remote: &str, branch: &str) -> SyncLoop {
        self.remote = remote.to_owned();
        self.branch = branch.to_owned();
        self
    }

    /// Change the interval; the next sync keeps its time.
    pub fn set_every(&mut self, every: Duration) {
        self.every = every;
    }

    /// Sync when the interval is due or the local HEAD settled after moving;
    /// otherwise do nothing. Returns the state when a sync was attempted.
    pub fn poll(&mut self) -> Option<SyncState> {
        let now = Instant::now();
        let head = self.head();
        if head != self.seen_head {
            if self.seen_head.is_some() {
                self.moved_at = Some(now);
            }
            self.seen_head = head;
        }
        let nudged = self
            .moved_at
            .is_some_and(|at| now.saturating_duration_since(at) >= NUDGE_SETTLE);
        if now < self.due && !nudged {
            return None;
        }
        self.moved_at = None;
        self.due = now + self.every;
        let state = self.tick();
        // A pull moves HEAD too; that is not a local commit to push.
        self.seen_head = self.head();
        Some(state)
    }

    fn head(&self) -> Option<String> {
        Repo::open(&self.root).ok().and_then(|r| r.head().ok())
    }

    fn tick(&mut self) -> SyncState {
        if self.dit.is_none() {
            match Dit::open(&self.root) {
                Ok(mut dit) => {
                    if self.confined {
                        if let Err(e) = dit.confine() {
                            return SyncState::Failed(format!("cannot confine the workspace: {e}"));
                        }
                    }
                    self.dit = Some(dit);
                }
                Err(e) => return SyncState::Failed(format!("cannot open the workspace: {e}")),
            }
        }
        let Some(dit) = self.dit.as_mut() else {
            return SyncState::Failed("cannot open the workspace".to_owned());
        };
        match sync_once(dit, &self.remote, &self.branch, self.every) {
            Ok(state) => state,
            Err(e) => SyncState::Failed(e.to_string()),
        }
    }
}

/// One sync on behalf of a loop or a waiter, as a state. Errors that will
/// not go away by waiting — a missing merge driver, a broken repository —
/// stay errors; everything a later attempt can get past is a state.
pub(crate) fn sync_once(
    dit: &mut Dit,
    remote: &str,
    branch: &str,
    every: Duration,
) -> Result<SyncState, DitError> {
    if !dit.repo.has_remote(remote) {
        return Ok(SyncState::NoRemote);
    }
    if dit.repo.rebase_in_progress() {
        return Ok(SyncState::NeedsHuman(dit.repo.unmerged_paths()?));
    }
    let stamp = dit.store.layout().cache_dir().join(SYNC_STAMP);
    if someone_else_syncs(&stamp, every) {
        return Ok(SyncState::Deferred(
            "another process is syncing this workspace".to_owned(),
        ));
    }
    let state = match dit.sync(SyncOptions {
        remote: remote.to_owned(),
        branch: branch.to_owned(),
        ..SyncOptions::default()
    }) {
        Ok(report) if !report.needs_human.is_empty() => {
            SyncState::NeedsHuman(report.needs_human.into_iter().map(|c| c.path).collect())
        }
        Ok(report) => SyncState::Synced {
            pulled: report.pulled,
            pushed: report.pushed,
        },
        Err(DitError::Busy { held_by }) => SyncState::Deferred(format!("busy: {held_by}")),
        Err(DitError::Vcs(VcsError::DirtyWorktree(files))) => SyncState::Dirty(files),
        Err(DitError::Vcs(e @ VcsError::Git { .. })) => match e.remote_failure() {
            Some(why) if why.needs_a_person() => {
                SyncState::Blocked(format!("{}\n{e}", why.explain()))
            }
            Some(_) => SyncState::Offline(e.to_string()),
            // Not the network: git itself failed on this machine.
            None => SyncState::Failed(e.to_string()),
        },
        Err(e) => return Err(e),
    };
    stamp_sync(&stamp, &state);
    Ok(state)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Another process stamped a sync within two of our intervals.
fn someone_else_syncs(stamp: &Path, every: Duration) -> bool {
    let Ok(text) = std::fs::read_to_string(stamp) else {
        return false;
    };
    let Ok(stamp) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let (Some(pid), Some(at)) = (stamp["pid"].as_u64(), stamp["at"].as_u64()) else {
        return false;
    };
    let window = (every * 2).as_secs().max(1);
    pid != u64::from(std::process::id()) && at.saturating_add(window) >= now_secs()
}

fn stamp_sync(path: &Path, state: &SyncState) {
    // `{"pid", "at": seconds since the epoch, "state", "detail"}`. Best
    // effort: without the stamp a second process syncs as well — slower,
    // never wrong.
    let stamp = serde_json::json!({
        "pid": std::process::id(),
        "at": now_secs(),
        "state": state.label(),
        "detail": state.detail(),
    });
    let _ = atomic::write(path, &stamp.to_string());
}

/// The last sync of a workspace, as its stamp records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastSync {
    /// `synced`, `offline`, `cannot sync`, `dirty tree`, `needs a human`, …
    pub state: String,
    pub detail: String,
    /// Seconds since the epoch.
    pub at: u64,
}

impl LastSync {
    /// A state a person has to act on — the "Needs attention" of a team
    /// server's admin (ADR 0037). Offline and busy pass by themselves.
    pub fn needs_attention(&self) -> bool {
        matches!(
            self.state.as_str(),
            "dirty tree" | "needs a human" | "cannot sync" | "failed"
        )
    }
}

/// The last sync recorded for the workspace at `root`, if any process on
/// this machine has synced it.
pub fn last_sync_of(root: &Path) -> Option<LastSync> {
    let text = std::fs::read_to_string(root.join(".dit-cache").join(SYNC_STAMP)).ok()?;
    let stamp = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    Some(LastSync {
        state: stamp["state"].as_str()?.to_owned(),
        detail: stamp["detail"].as_str().unwrap_or("").to_owned(),
        at: stamp["at"].as_u64().unwrap_or(0),
    })
}

/// What the stamp in `cache_dir` says about the last sync, as a `dit
/// doctor` line — `None` when nothing on this machine has synced yet.
pub(crate) fn last_sync(cache_dir: &Path) -> Option<crate::Diagnostic> {
    let text = std::fs::read_to_string(cache_dir.join(SYNC_STAMP)).ok()?;
    let stamp = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    let state = stamp["state"].as_str().unwrap_or("unknown");
    let detail = stamp["detail"].as_str().unwrap_or("");
    let ago = stamp["at"]
        .as_u64()
        .map(|at| format!(" ({}s ago)", now_secs().saturating_sub(at)))
        .unwrap_or_default();
    let message = format!("last sync: {state} — {detail}{ago}");
    Some(match state {
        "synced" | "no remote" | "deferred" => crate::Diagnostic::ok("sync", message),
        _ => crate::Diagnostic::warn("sync", message),
    })
}

/// One workspace's loop, and the last state line it logged.
type Supervised = HashMap<PathBuf, (SyncLoop, Option<String>)>;

/// Run a loop for every workspace in the list at `config_dir` that this
/// machine syncs, until `stop` is set. The list is reread every few
/// seconds; a state is logged when it changes.
pub fn supervise(
    config_dir: PathBuf,
    stop: Arc<AtomicBool>,
    confined: bool,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("dit-sync".into())
        .spawn(move || {
            let mut loops = Supervised::new();
            let mut next_reload = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                if Instant::now() >= next_reload {
                    next_reload = Instant::now() + RELOAD_EVERY;
                    reload_loops(&config_dir, &mut loops, confined);
                }
                poll_loops(&mut loops);
                std::thread::sleep(Duration::from_millis(500));
            }
        })
}

/// Bring the set of loops in line with the workspace list: start the ones
/// switched on, drop the ones switched off, take up changed intervals.
fn reload_loops(config_dir: &Path, loops: &mut Supervised, confined: bool) {
    let registry = match Registry::load(config_dir) {
        Ok(registry) => registry,
        Err(e) => {
            warn!("background sync: cannot read the workspace list: {e}");
            return;
        }
    };
    let on: HashMap<PathBuf, u64> = registry
        .workspaces()
        .iter()
        .filter_map(|w| w.sync_every.map(|s| (w.path.clone(), s)))
        .collect();
    loops.retain(|path, _| on.contains_key(path));
    for (path, secs) in on {
        let every = Duration::from_secs(secs);
        loops
            .entry(path.clone())
            .or_insert_with(|| {
                let sync = SyncLoop::new(&path, every);
                (if confined { sync.confined() } else { sync }, None)
            })
            .0
            .set_every(every);
    }
}

/// Poll every loop once, logging a state when it differs from the last.
fn poll_loops(loops: &mut Supervised) {
    for (path, (sync, last)) in loops.iter_mut() {
        let Some(state) = sync.poll() else { continue };
        let line = format!("{}: {}", state.label(), state.detail());
        if last.as_deref() == Some(line.as_str()) {
            continue;
        }
        match state {
            SyncState::Synced { .. } => info!("sync {}: {line}", path.display()),
            _ => warn!("sync {}: {line}", path.display()),
        }
        *last = Some(line);
    }
}
