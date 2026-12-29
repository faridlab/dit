//! Atomic file operations — the single place in the workspace that opens
//! files for writing.
//!
//! A crash or power loss mid-write must never leave a half-written Markdown
//! file behind: the source of truth is git, and a corrupt file becomes a
//! conflict the merge driver cannot reason about. So every write goes to a
//! temporary sibling first, is flushed to disk, and is then moved onto the
//! target with an atomic rename — readers see either the old bytes or the
//! new bytes, never a mix.

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Write `contents` to `path`, creating parent directories as needed.
///
/// The temporary file is written next to the target (same filesystem, so the
/// rename stays atomic), flushed, then renamed over the target.
pub fn write(path: &Path, contents: &str) -> io::Result<()> {
    write_bytes(path, contents.as_bytes())
}

/// `write` for content that is not text — an attachment, or a rollback
/// restoring whatever bytes were there before.
pub fn write_bytes(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = sibling_temp_path(path);
    {
        let mut f = File::create(&tmp)?;
        f.write_all(contents)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

/// `write` without waiting for the disk, for a note that only has to outlive
/// this process: a reader still sees all of it or none.
pub fn write_unsynced(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = sibling_temp_path(path);
    File::create(&tmp)?.write_all(contents.as_bytes())?;
    fs::rename(&tmp, path)
}

/// `write` for a secret — a password store, a server key: readable and
/// writable by the owner only (0600 on Unix) from the moment the temporary
/// file exists, so there is no instant in which another user can read it.
/// Replacing a file that was readable leaves a private one.
pub fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = sibling_temp_path(path);
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        // A temp left by a crashed writer keeps the mode it was created
        // with; set it again rather than trust it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

/// `write`, then make the file executable — a git hook git will run.
pub fn write_executable(path: &Path, contents: &str) -> io::Result<()> {
    write(path, contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(perms.mode() | 0o755);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

/// Remove a file this workspace owns. Grouped here (rather than at call
/// sites) so that every filesystem mutation in the codebase has one address.
pub fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

/// Remove a folder and everything in it — a clone a server refused to adopt
/// (ADR 0037). Grouped here for the same reason as [`remove_file`].
pub fn remove_tree(path: &Path) -> io::Result<()> {
    fs::remove_dir_all(path)
}

/// After a rollback deletes freshly created files, remove the now-empty
/// directories they created, walking up to (but not past) `stop`.
/// Best-effort: a directory that is not empty, or a concurrent creator, just
/// stops the walk.
pub fn prune_empty_dirs_up_to(dir: &Path, stop: &Path) {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if d == stop || !d.starts_with(stop) {
            break;
        }
        if fs::remove_dir(d).is_err() {
            break;
        }
        cur = d.parent();
    }
}

fn sibling_temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    // The process id keeps concurrent writers from sharing a temp name.
    path.with_file_name(format!(".{name}.tmp-{}", std::process::id()))
}

/// The holder of the single-writer lock. Dropping it releases the lock.
#[derive(Debug)]
pub struct LockGuard {
    path: PathBuf,
    /// Released after the file is gone, by the drop of this field — or by
    /// the operating system when the process dies.
    _os: Option<OsLock>,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// The operating system's lock on a file, released when this is dropped and
/// when the process dies.
#[derive(Debug)]
pub struct OsLock(File);

impl Drop for OsLock {
    fn drop(&mut self) {
        // Closing the file is not enough: a child process another thread is
        // just starting has a copy of it, and would keep the lock until its
        // program runs.
        let _ = self.0.unlock();
    }
}

/// The second line of a lock file whose holder also has the operating
/// system's lock. Without it the holder is an older DIT that never takes
/// that lock, so its being free says nothing about whether the holder lives.
const OS_LOCKED: &str = "ends with its process";

/// How long a lock file may stay empty. A holder writes its name at once;
/// only a power cut leaves the file without it.
const UNNAMED_FOR: Duration = Duration::from_secs(10);

/// Acquire the workspace write lock, or fail with a message naming the
/// current holder so the user knows which process to stop.
///
/// Two things together: a file created exclusively, which names the holder
/// and which every version of DIT respects, and the operating system's lock
/// on a second file beside it, which ends with the process. Whoever has the
/// second and finds the first marked [`OS_LOCKED`] knows its holder died, and
/// takes over. The second file is never removed, so two processes cannot
/// hold it as two different files, and only one of them can take over.
pub fn acquire_lock(path: &Path, holder: &str) -> Result<LockGuard, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create the lock directory: {e}"))?;
    }
    let os = match try_os_lock(&beside(path)) {
        Ok(os) => Some(os),
        Err(TryLockError::WouldBlock) => return Err(taken_by(path)),
        // A file system without such locks: the file alone has to do, and a
        // crash then leaves it for a person to remove.
        Err(TryLockError::Error(_)) => None,
    };
    if os.is_some() && holder_is_gone(path) {
        remember_dead_holder(path);
        let _ = fs::remove_file(path);
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut f) => {
            let mark = if os.is_some() { OS_LOCKED } else { "" };
            let _ = f.write_all(format!("{holder}\n{mark}\n").as_bytes());
            Ok(LockGuard {
                path: path.to_owned(),
                _os: os,
            })
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(taken_by(path)),
        Err(e) => Err(format!("cannot acquire the write lock: {e}")),
    }
}

fn taken_by(path: &Path) -> String {
    let holder = lock_holder(path);
    let holder = if holder.is_empty() {
        "an unknown process"
    } else {
        &holder
    };
    format!("another DIT process is writing to this workspace: {holder}")
}

/// Whether the lock file at `path` was left behind. Only meaningful to who
/// has the operating system's lock beside it.
fn holder_is_gone(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    if text.lines().nth(1) == Some(OS_LOCKED) {
        return true;
    }
    let unnamed = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    unnamed.is_empty() && locked_for(path).is_some_and(|t| t > UNNAMED_FOR)
}

/// Keep when the dead holder of the lock at `path` took it and when that was
/// noticed, beside the lock: what a program it ran left behind was made in
/// between. Best effort — without it nothing is taken for left behind.
fn remember_dead_holder(path: &Path) {
    let taken = fs::metadata(path).and_then(|m| m.modified());
    let nanos = |t: SystemTime| t.duration_since(UNIX_EPOCH).map(|d| d.as_nanos());
    if let (Ok(Ok(from)), Ok(until)) = (taken.map(nanos), nanos(SystemTime::now())) {
        let _ = write(&dead_holder_file(path), &format!("{from} {until}"));
    }
}

/// When the last holder that died with the lock at `path` took it, and when
/// another process noticed and took over.
pub fn dead_holder(path: &Path) -> Option<(SystemTime, SystemTime)> {
    let text = fs::read_to_string(dead_holder_file(path)).ok()?;
    let (from, until) = text.split_once(' ')?;
    let time = |nanos: &str| {
        let nanos = nanos.trim().parse().ok()?;
        UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))
    };
    Some((time(from)?, time(until)?))
}

/// Who holds the write lock at `path`, by the name it gave; empty when
/// nobody does or the holder has not written its name yet.
pub fn lock_holder(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().next().unwrap_or_default().trim().to_owned()
}

/// How long the write lock at `path` has been held; `None` when it is free.
pub fn locked_for(path: &Path) -> Option<Duration> {
    fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

/// Wait up to `patience` for the operating system's lock on `path`, a file
/// kept for nothing else.
pub fn os_lock(path: &Path, patience: Duration) -> io::Result<OsLock> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let deadline = Instant::now() + patience;
    loop {
        match try_os_lock(path) {
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            taken => return taken.map_err(io::Error::from),
        }
    }
}

fn try_os_lock(path: &Path) -> Result<OsLock, TryLockError> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(TryLockError::Error)?;
    file.try_lock()?;
    Ok(OsLock(file))
}

/// `write.lock` → `write.lock.os`.
fn beside(path: &Path) -> PathBuf {
    with_suffix(path, ".os")
}

/// `write.lock` → `write.lock.dead`.
fn dead_holder_file(path: &Path) -> PathBuf {
    with_suffix(path, ".dead")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn write_creates_parents_and_hides_temp_files() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a/b/c.md");
        write(&p, "hello\n").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "hello\n");
        assert_eq!(fs::read_dir(tmp.path().join("a/b")).unwrap().count(), 1);
    }

    /// A secret is private from its first byte: the temp file is created
    /// 0600, so no moment exists in which another user could read it, and
    /// replacing a file that was readable leaves a private one.
    #[cfg(unix)]
    #[test]
    fn a_private_write_is_never_readable_by_others() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("team/accounts.json");
        write(&p, "was public\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();

        write_private(&p, "secret\n").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "secret\n");
        let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{mode:o}");
        assert_eq!(fs::read_dir(tmp.path().join("team")).unwrap().count(), 1);
    }

    #[test]
    fn a_tree_is_removed_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("clone/.git/objects/x");
        write(&p, "x").unwrap();
        remove_tree(&tmp.path().join("clone")).unwrap();
        assert!(!tmp.path().join("clone").exists());
    }

    #[test]
    fn lock_names_the_holder_and_releases_on_drop() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("write.lock");
        let g = acquire_lock(&lock, "cli 1").unwrap();
        assert!(acquire_lock(&lock, "cli 2").unwrap_err().contains("cli 1"));
        drop(g);
        assert!(acquire_lock(&lock, "cli 2").is_ok());
    }
}
