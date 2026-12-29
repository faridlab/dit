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
use std::time::{Duration, Instant, SystemTime};

use dit_store::atomic;
use dit_vcs::{HeldCommits, OnConflict, Repo, SyncOptions, SyncReport, VcsError};
use tracing::{info, warn};

use crate::{Dit, DitError, Registry, CACHE_DIR, SYNC_HOLDER};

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
    /// This clone and the remote changed the same lines, and nobody sits at
    /// this clone: it keeps its own commits and put them on a branch of the
    /// remote for a developer to merge (ADR 0040).
    /// With what else earlier syncs left for a person, as in `SetAside`.
    Held(HeldCommits, Vec<String>),
    /// Synced, but earlier syncs left something for a person to look at: one
    /// sentence each. Repeated until it is dealt with (ADR 0040).
    SetAside(Vec<String>),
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
            SyncState::Held(..) => "held",
            SyncState::SetAside(_) => "set aside",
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
                "files here are not committed ({files}) — edits by hand, or a save that was \
                 stopped halfway. Sync waits: commit them with git, or put them back with \
                 `git restore --staged --worktree -- <file>`"
            ),
            SyncState::NeedsHuman(paths) => listed(paths),
            SyncState::Held(held, notices) => {
                // One line for an admin; git's own words, if any, after it.
                let held = held_detail(held);
                let (plain, git) = held.split_once('\n').unwrap_or((&held, ""));
                let plain = [&[plain.to_owned()], notices.as_slice()].concat().join(" ");
                format!("{plain}\n{git}").trim_end().to_owned()
            }
            SyncState::SetAside(notices) => notices.join(" "),
        }
    }
}

fn listed(paths: &[PathBuf]) -> String {
    let names: Vec<_> = paths.iter().map(|p| p.display().to_string()).collect();
    names.join(", ")
}

/// What an admin needs to know about held changes. The first line avoids
/// git's vocabulary (DESIGN.md §9, Risk #7); git's own words, if any, follow.
fn held_detail(held: &HeldCommits) -> String {
    let (branch, paths) = (&held.branch, listed(&held.paths));
    let (changes, wait) = match held.commits {
        1 => ("1 change".to_owned(), "waits"),
        n => (format!("{n} changes"), "wait"),
    };
    let Some(error) = held.push_error.as_deref() else {
        return format!(
            "{changes} made on this server {wait} on the forge as branch {branch}. The same \
             lines changed here and on the forge in: {paths}. A developer merges that branch into \
             main from their own clone; this server then catches up by itself."
        );
    };
    let (reason, git) = error.split_once('\n').unwrap_or((error, ""));
    format!(
        "{changes} made on this server could not be combined with the forge (the same lines \
         changed in: {paths}) and could not be sent there as branch {branch}: {reason}. Nothing \
         is lost and saving still works; the server tries again at every sync.\n{git}"
    )
    .trim_end()
    .to_owned()
}

/// One workspace's loop. [`SyncLoop::poll`] it about once a second.
pub struct SyncLoop {
    root: PathBuf,
    every: Duration,
    remote: String,
    branch: String,
    dit: Option<Dit>,
    due: Instant,
    /// What a killed git left can only be from before.
    started: SystemTime,
    seen_head: Option<String>,
    moved_at: Option<Instant>,
    /// On a team server: the loop's own workspace handle is confined too,
    /// so its reindex never reads a linked checkout (ADR 0037).
    confined: bool,
    /// What a collision with the remote does: a team server holds.
    on_conflict: OnConflict,
    /// What the last sync held. Forgotten at a restart, which costs one more
    /// attempt to rebase.
    held: Option<HeldCommits>,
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
            started: SystemTime::now(),
            seen_head: None,
            moved_at: None,
            confined: false,
            on_conflict: OnConflict::Stop,
            held: None,
        }
    }

    /// Confine the loop's workspace handle (ADR 0037), as a team server does
    /// with every workspace it serves.
    pub fn confined(mut self) -> SyncLoop {
        self.confined = true;
        self
    }

    /// Hold changes that collide with the remote on a branch there, instead
    /// of staying stopped in the rebase (ADR 0040): for a clone nobody sits
    /// at, where every save would fail until somebody finished it.
    pub fn holding(mut self) -> SyncLoop {
        self.on_conflict = OnConflict::Hold;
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
        let state = sync_once(
            dit,
            &self.remote,
            &self.branch,
            self.every,
            self.on_conflict,
            self.held.clone(),
            self.started,
        )
        .unwrap_or_else(|e| SyncState::Failed(e.to_string()));
        match &state {
            SyncState::Held(held, _) => self.held = Some(held.clone()),
            SyncState::Synced { .. } | SyncState::SetAside(_) => self.held = None,
            // Offline, busy, …: nothing was learned about what is held.
            _ => {}
        }
        state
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
    on_conflict: OnConflict,
    last_held: Option<HeldCommits>,
    started: SystemTime,
) -> Result<SyncState, DitError> {
    // Before anything below reads or writes a file in that folder.
    match dit.guard_cache() {
        Err(DitError::Refuse(why)) => return Ok(SyncState::Blocked(why)),
        checked => checked?,
    }
    if !dit.repo.has_remote(remote) {
        return Ok(SyncState::NoRemote);
    }
    // A person finishes a rebase stopped at their own clone; a holding sync
    // undoes it, so there it goes on.
    let stopped = dit.repo.rebase_in_progress();
    if on_conflict == OnConflict::Stop && stopped {
        return Ok(SyncState::NeedsHuman(dit.repo.unmerged_paths()?));
    }
    let stamp = dit.store.layout().cache_dir().join(SYNC_STAMP);
    // No save works until a stopped rebase is undone, so that never waits
    // for another process's turn to pass.
    if !stopped && someone_else_syncs(&stamp, every) {
        return Ok(SyncState::Deferred(
            "another process is syncing this workspace".to_owned(),
        ));
    }
    let write_lock = dit.store.layout().write_lock();
    if atomic::locked_for(&write_lock).is_some() {
        // Takes over a lock whose holder died, and says when that was; a
        // sync with nothing to do under the lock would never find out.
        drop(atomic::acquire_lock(&write_lock, SYNC_HOLDER));
    }
    let state = match dit.sync(SyncOptions {
        remote: remote.to_owned(),
        branch: branch.to_owned(),
        on_conflict,
        last_held,
        killed_writer: killed_writer(&write_lock, started),
        ..SyncOptions::default()
    }) {
        Ok(SyncReport {
            held: Some(held),
            notices,
            ..
        }) => SyncState::Held(held, notices),
        Ok(report) if !report.needs_human.is_empty() => {
            SyncState::NeedsHuman(report.needs_human.into_iter().map(|c| c.path).collect())
        }
        Ok(report) if !report.notices.is_empty() => SyncState::SetAside(report.notices),
        Ok(report) => SyncState::Synced {
            pulled: report.pulled,
            pushed: report.pushed,
        },
        Err(DitError::Busy { held_by }) => SyncState::Deferred(format!("busy: {held_by}")),
        Err(DitError::Vcs(VcsError::DirtyWorktree(files))) => SyncState::Dirty(files),
        Err(DitError::Vcs(e @ VcsError::CacheOnRemote { .. })) => SyncState::Blocked(e.to_string()),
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
    let state = match state {
        SyncState::Synced { .. } | SyncState::SetAside(_) | SyncState::Deferred(_) => {
            stuck_lock(dit).unwrap_or(state)
        }
        other => other,
    };
    let state = match on_conflict {
        OnConflict::Hold => stuck_index(dit).unwrap_or(state),
        // The person at this clone sees git's own message.
        OnConflict::Stop => state,
    };
    stamp_sync(&stamp, &state);
    Ok(state)
}

/// How long after a writer was found dead a git it started may still run.
const GIT_OUTLIVES: Duration = Duration::from_secs(60);

/// Between when the last writer killed in this clone may have run git: from
/// when it took the write lock until somebody took over, and never after this
/// process `started`, which may since have run git itself. `None` as long as
/// that git may still be running.
fn killed_writer(write_lock: &Path, started: SystemTime) -> Option<(SystemTime, SystemTime)> {
    let (from, noticed) = atomic::dead_holder(write_lock)?;
    let over = noticed.elapsed().is_ok_and(|t| t > GIT_OUTLIVES);
    over.then(|| (from, noticed.min(started)))
}

/// git's lock on the index, kept so long that no save and no sync works: a
/// person's git waits in this clone, or one was killed and nothing shows
/// that it was DIT's.
fn stuck_index(dit: &Dit) -> Option<SyncState> {
    let lock = dit.repo.index_lock()?;
    atomic::locked_for(&lock).filter(|held| *held > GIT_OUTLIVES)?;
    Some(SyncState::Blocked(format!(
        "Nothing can be saved here for now: git is at work in this workspace, or was stopped in \
         the middle and left {}. The guide for running a team server says how to tell.",
        lock.display()
    )))
}

/// How long the write lock may be held before somebody has to look. Writes
/// and rebuilds take seconds.
const LOCK_IS_STUCK: Duration = Duration::from_secs(5 * 60);

/// A write lock that stays: whose holder hangs, or one left behind that
/// nobody can tell from a live one. Every save fails, also when the sync
/// itself had nothing to do under the lock.
fn stuck_lock(dit: &Dit) -> Option<SyncState> {
    let path = dit.store.layout().write_lock();
    atomic::locked_for(&path).filter(|held| *held > LOCK_IS_STUCK)?;
    Some(SyncState::Blocked(format!(
        "Nothing can be saved here: `{}` has kept this workspace locked for more than five \
         minutes. If that program is no longer running, remove {}.",
        atomic::lock_holder(&path),
        path.display()
    )))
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
    /// `synced`, `offline`, `cannot sync`, `dirty tree`, `held`, …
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
            "dirty tree" | "needs a human" | "held" | "set aside" | "cannot sync" | "failed"
        )
    }
}

/// The last sync recorded for the workspace at `path`, if any process on
/// this machine has synced it. Read without opening the workspace, so a cache
/// folder git tracks is looked for here too, and reported instead.
pub fn last_sync_of(path: &Path) -> Option<LastSync> {
    let repo = Repo::open(path).ok()?;
    if let Some(why) = crate::cache::problem(&repo, CACHE_DIR).ok()? {
        return Some(LastSync {
            state: SyncState::Blocked(String::new()).label().to_owned(),
            detail: why,
            at: now_secs(),
        });
    }
    let text = std::fs::read_to_string(repo.root().join(CACHE_DIR).join(SYNC_STAMP)).ok()?;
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
///
/// `team_root` is the folder a team server keeps its workspaces in. Its loops
/// are confined (ADR 0037), and in the clones under that folder, where nobody
/// works by hand, they hold what collides (ADR 0040). The list may also name
/// a person's own clone elsewhere, whose rebases are not the server's.
pub fn supervise(
    config_dir: PathBuf,
    stop: Arc<AtomicBool>,
    team_root: Option<PathBuf>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("dit-sync".into())
        .spawn(move || {
            let mut loops = Supervised::new();
            let mut next_reload = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                if Instant::now() >= next_reload {
                    next_reload = Instant::now() + RELOAD_EVERY;
                    reload_loops(&config_dir, &mut loops, team_root.as_deref());
                }
                poll_loops(&mut loops);
                std::thread::sleep(Duration::from_millis(500));
            }
        })
}

/// Bring the set of loops in line with the workspace list: start the ones
/// switched on, drop the ones switched off, take up changed intervals.
fn reload_loops(config_dir: &Path, loops: &mut Supervised, team_root: Option<&Path>) {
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
                let mut sync = SyncLoop::new(&path, every);
                if let Some(root) = team_root {
                    sync = sync.confined();
                    if is_under(&path, root) {
                        sync = sync.holding();
                    }
                }
                (sync, None)
            })
            .0
            .set_every(every);
    }
}

/// Whether `path` really is inside `root`, with symbolic links followed.
fn is_under(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(path), Ok(root)) => path.starts_with(root),
        _ => false,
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
