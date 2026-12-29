//! The workspaces on this machine (ADR 0028): a per-machine list of
//! `{ name, path }` and a default, in DIT's config directory. It is never
//! committed anywhere — like `.dit/morse.local.yaml`, it describes this
//! machine, so it is written atomically with no transaction.

use std::path::{Path, PathBuf};

use crate::{Dit, DitError};

/// How often a workspace a server cloned syncs with its forge.
const DEFAULT_SYNC_SECS: u64 = 15;

/// The file the registry lives in, inside the config directory.
pub const REGISTRY_FILE: &str = "workspaces.yaml";

/// One registered workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub name: String,
    pub path: PathBuf,
    /// Seconds between background syncs (ADR 0036), or `None` when this
    /// machine does not sync the workspace by itself. Per machine, never per
    /// repository: a repository must not be able to make its clones push.
    pub sync_every: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Registry {
    file: PathBuf,
    workspaces: Vec<WorkspaceEntry>,
    default: Option<String>,
}

/// DIT's per-machine config directory: `$XDG_CONFIG_HOME/dit`, else
/// `~/.config/dit`. `None` when there is no home to put it in.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("dit"));
    }
    home().map(|h| h.join(".config").join("dit"))
}

/// Where "New workspace" puts a workspace: `~/Documents/DIT`, or `~/DIT`
/// on a machine with no Documents folder.
pub fn default_workspace_root() -> Option<PathBuf> {
    let home = home()?;
    let documents = home.join("Documents");
    Some(if documents.is_dir() {
        documents.join("DIT")
    } else {
        home.join("DIT")
    })
}

/// This user's home folder — `HOME`, else `USERPROFILE`.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// A workspace name: a lowercase word, letters and digits joined by `-` or
/// `_`, starting with a letter — it is a URL segment and a folder name.
fn check_name(name: &str) -> Result<(), DitError> {
    let mut chars = name.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && name.len() <= 48;
    if ok {
        Ok(())
    } else {
        Err(DitError::Refuse(format!(
            "`{name}` is not a workspace name — a lowercase word like `acme` or `side-project`"
        )))
    }
}

/// A name from a folder's own name: `Side Project` → `side-project`.
fn name_from(path: &Path) -> String {
    let raw = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let slug = dit_model::slugify(&raw, 48);
    let mut name = if slug.starts_with(|c: char| c.is_ascii_lowercase()) {
        slug
    } else {
        format!("ws-{slug}")
    };
    name.truncate(48);
    name.trim_end_matches('-').to_owned()
}

impl Registry {
    /// Read the registry from `dir`; a missing file is an empty registry.
    pub fn load(dir: &Path) -> Result<Registry, DitError> {
        let file = dir.join(REGISTRY_FILE);
        let mut registry = Registry {
            file: file.clone(),
            workspaces: Vec::new(),
            default: None,
        };
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(registry),
            Err(e) => return Err(e.into()),
        };
        let bad = |why: &str| DitError::Refuse(format!("{}: {why}", file.display()));
        let root = dit_parse::parse_yaml(&text).map_err(|e| bad(&e.to_string()))?;
        if let Some(items) = root.get("workspaces").and_then(|w| w.as_seq()) {
            for item in items {
                let (Some(name), Some(path)) = (
                    item.get("name").and_then(|n| n.as_str()),
                    item.get("path").and_then(|p| p.as_str()),
                ) else {
                    return Err(bad("every workspace needs a `name` and a `path`"));
                };
                let sync_every = match item.get("sync").and_then(|v| v.as_str()) {
                    None => None,
                    Some(secs) => Some(
                        secs.parse::<u64>()
                            .ok()
                            .filter(|s| *s > 0)
                            .ok_or_else(|| bad("`sync` is a number of seconds"))?,
                    ),
                };
                registry.workspaces.push(WorkspaceEntry {
                    name: name.to_owned(),
                    path: PathBuf::from(path),
                    sync_every,
                });
            }
        }
        registry.default = root
            .get("default")
            .and_then(|d| d.as_str())
            .map(str::to_owned);
        Ok(registry)
    }

    /// Every registered workspace, in the order they were added.
    pub fn workspaces(&self) -> &[WorkspaceEntry] {
        &self.workspaces
    }

    /// The workspace registered under `name`.
    pub fn get(&self, name: &str) -> Option<&WorkspaceEntry> {
        self.workspaces.iter().find(|w| w.name == name)
    }

    /// The default workspace: the one marked so, else the first.
    pub fn default_entry(&self) -> Option<&WorkspaceEntry> {
        self.default
            .as_deref()
            .and_then(|d| self.get(d))
            .or_else(|| self.workspaces.first())
    }

    /// The workspace a command names: `--workspace`, then `DIT_WORKSPACE`.
    /// `Ok(None)` when neither names one — the current directory decides.
    pub fn resolve(
        &self,
        flag: Option<&str>,
        env: Option<&str>,
    ) -> Result<Option<&WorkspaceEntry>, DitError> {
        let Some(name) = flag.or(env).map(str::trim).filter(|n| !n.is_empty()) else {
            return Ok(None);
        };
        self.get(name).map(Some).ok_or_else(|| {
            DitError::Missing(format!(
                "workspace `{name}` — `dit workspace list` shows the ones on this machine"
            ))
        })
    }

    /// Make a new workspace called `name` under `root` (ADR 0028): the
    /// folder, `dit init` in it, and the registry entry. Nobody types a path.
    pub fn create(&mut self, name: &str, root: &Path, driver: &Path) -> Result<PathBuf, DitError> {
        check_name(name)?;
        if self.get(name).is_some() {
            return Err(DitError::Refuse(format!(
                "a workspace called `{name}` already exists"
            )));
        }
        let path = root.join(name);
        if path.exists() && std::fs::read_dir(&path)?.next().is_some() {
            return Err(DitError::Refuse(format!(
                "{} already holds files — choose another name, or add that folder instead",
                path.display()
            )));
        }
        std::fs::create_dir_all(&path)?;
        // Stored canonical, as `add` stores it, so one folder is one entry
        // however it was reached (`/var` and `/private/var` on macOS).
        let path = path.canonicalize()?;
        Dit::init(&path, driver)?;
        self.push(name.to_owned(), path.clone())?;
        Ok(path)
    }

    /// Register an existing folder. `must_be_workspace` is the browser's
    /// rule: only a folder that already holds `.dit/config.yaml` — a plain
    /// repository opens as a code map, and a page must not be able to point
    /// DIT at any repository on the disk (ADR 0028). Returns the name; a
    /// folder already registered keeps the name it has.
    pub fn add(
        &mut self,
        name: Option<&str>,
        path: &Path,
        must_be_workspace: bool,
    ) -> Result<String, DitError> {
        if !path.is_dir() {
            return Err(DitError::Refuse(format!(
                "{} is not a folder on this machine",
                path.display()
            )));
        }
        let path = path.canonicalize()?;
        if let Some(existing) = self.workspaces.iter().find(|w| w.path == path) {
            return Ok(existing.name.clone());
        }
        if must_be_workspace && !Dit::is_workspace(&path).unwrap_or(false) {
            return Err(DitError::Refuse(format!(
                "{} is not a DIT workspace — create one with New workspace, or add this folder from a terminal with `dit workspace add`",
                path.display()
            )));
        }
        let mut name = name.map(str::to_owned).unwrap_or_else(|| name_from(&path));
        check_name(&name)?;
        // A workspace from elsewhere may arrive on a machine with no git
        // identity, where every write would fail: give it the default `dit
        // init` gives. A code repository is only read, and left alone.
        if Dit::is_workspace(&path).unwrap_or(false) {
            let repo = dit_vcs::Repo::open(&path)?;
            crate::cache::refuse_tracked(&repo, crate::CACHE_DIR)?;
            crate::ensure_identity(&repo)?;
        }
        let base = name.clone();
        let mut n = 2;
        while self.get(&name).is_some() {
            name = format!("{base}-{n}");
            n += 1;
        }
        self.push(name.clone(), path)?;
        Ok(name)
    }

    /// Clone a workspace from the team's forge into `root/name` and adopt it
    /// (ADR 0037): the URL must be a forge address
    /// ([`dit_vcs::remote::CheckedRemote`]), and the clone a DIT workspace.
    /// It is registered with the merge driver `driver` set and background
    /// sync on. Returns where it landed.
    pub fn clone_workspace(
        &mut self,
        name: &str,
        url: &str,
        root: &Path,
        driver: &Path,
    ) -> Result<PathBuf, DitError> {
        check_name(name)?;
        if self.get(name).is_some() {
            return Err(DitError::Refuse(format!(
                "`{name}` is taken — pick another name"
            )));
        }
        let remote = dit_vcs::remote::CheckedRemote::parse(url).map_err(DitError::Refuse)?;
        let dest = root.join(name);
        if dest.exists() {
            return Err(DitError::Refuse(format!(
                "{} is already there — pick another name",
                dest.display()
            )));
        }
        dit_vcs::remote::clone_remote(&remote, &dest).map_err(|e| {
            DitError::Refuse(format!(
                "could not clone {}: {e} — is the server's deploy key added, with write access?",
                remote.as_str()
            ))
        })?;
        self.adopt_clone(name, &dest, driver)
    }

    /// Adopt a fresh clone at `dest` as workspace `name`, or remove it and
    /// say why: a team server serves DIT workspaces only.
    pub(crate) fn adopt_clone(
        &mut self,
        name: &str,
        dest: &Path,
        driver: &Path,
    ) -> Result<PathBuf, DitError> {
        if !Dit::is_workspace(dest).unwrap_or(false) {
            dit_store::atomic::remove_tree(dest)?;
            return Err(DitError::Refuse(
                "that repository is not a DIT workspace — run `dit init` in it and push, then add it again"
                    .to_owned(),
            ));
        }
        let repo = dit_vcs::Repo::open(dest)?;
        if let Some(name) = repo.tracked_at(crate::CACHE_DIR)? {
            dit_store::atomic::remove_tree(dest)?;
            return Err(DitError::Refuse(format!(
                "that repository has DIT's own folder `{name}` committed — run `git rm -rf {name}` \
                 in a clone of it, commit and push, then add it again"
            )));
        }
        repo.configure_merge_driver(&crate::maintenance::driver_command(driver))?;
        crate::ensure_identity(&repo)?;
        let name = self.add(Some(name), dest, true)?;
        self.set_sync(&name, Some(DEFAULT_SYNC_SECS))?;
        Ok(dest.canonicalize()?)
    }

    /// Take a workspace off the list. Its files are not touched.
    pub fn remove(&mut self, name: &str) -> Result<(), DitError> {
        let before = self.workspaces.len();
        self.workspaces.retain(|w| w.name != name);
        if self.workspaces.len() == before {
            return Err(DitError::Missing(format!("workspace `{name}`")));
        }
        if self.default.as_deref() == Some(name) {
            self.default = None;
        }
        self.save()
    }

    /// Switch background sync for `name` on (every `secs` seconds) or off,
    /// and save the list. A name that is not registered is `Missing`.
    pub fn set_sync(&mut self, name: &str, secs: Option<u64>) -> Result<(), DitError> {
        if secs == Some(0) {
            return Err(DitError::Refuse(
                "a sync interval is at least one second".to_owned(),
            ));
        }
        let Some(entry) = self.workspaces.iter_mut().find(|w| w.name == name) else {
            return Err(DitError::Missing(format!("workspace `{name}`")));
        };
        entry.sync_every = secs;
        self.save()
    }

    /// Marks `name` as the default workspace and saves the list. A name
    /// that is not registered is `Missing`.
    pub fn set_default(&mut self, name: &str) -> Result<(), DitError> {
        if self.get(name).is_none() {
            return Err(DitError::Missing(format!("workspace `{name}`")));
        }
        self.default = Some(name.to_owned());
        self.save()
    }

    fn push(&mut self, name: String, path: PathBuf) -> Result<(), DitError> {
        self.workspaces.push(WorkspaceEntry {
            name,
            path,
            sync_every: None,
        });
        if let Err(e) = self.save() {
            self.workspaces.pop();
            return Err(e);
        }
        Ok(())
    }

    fn save(&self) -> Result<(), DitError> {
        let mut out =
            String::from("# DIT workspaces on this machine (ADR 0028). Never committed.\n");
        if let Some(default) = &self.default {
            out.push_str(&format!("default: {default}\n"));
        }
        out.push_str("workspaces:\n");
        for w in &self.workspaces {
            let sync = w
                .sync_every
                .map(|secs| format!(", sync: {secs}"))
                .unwrap_or_default();
            out.push_str(&format!(
                "  - {{ name: {}, path: {}{sync} }}\n",
                w.name,
                quoted_path(&w.path)?
            ));
        }
        if let Some(parent) = self.file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        dit_store::atomic::write(&self.file, &out)?;
        Ok(())
    }
}

/// A path the YAML reader reads back exactly: it strips one pair of quotes
/// and processes no escapes, so a path holding both kinds is refused.
fn quoted_path(path: &Path) -> Result<String, DitError> {
    let text = path.to_string_lossy();
    if !text.contains('"') {
        Ok(format!("\"{text}\""))
    } else if !text.contains('\'') {
        Ok(format!("'{text}'"))
    } else {
        Err(DitError::Refuse(format!(
            "{text} holds both kinds of quote, which the workspace list cannot keep — rename the folder"
        )))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_name_becomes_a_workspace_name() {
        assert_eq!(name_from(Path::new("/x/Side Project")), "side-project");
        assert_eq!(name_from(Path::new("/x/acme")), "acme");
        // A name must start with a letter, so a leading digit is prefixed.
        assert_eq!(name_from(Path::new("/x/2024 Plans")), "ws-2024-plans");
        // Nothing usable still yields a name the registry accepts.
        let empty = name_from(Path::new("/x/???"));
        assert!(check_name(&empty).is_ok(), "`{empty}`");
        assert!(check_name(&name_from(Path::new(&"a b ".repeat(40)))).is_ok());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod clone_tests {
    use super::*;

    fn exe() -> PathBuf {
        std::env::current_exe().unwrap()
    }

    /// A clone of a DIT workspace is adopted: registered, its merge driver
    /// set, and syncing in the background. A clone of anything else is
    /// removed and refused — the server serves workspaces only.
    #[test]
    fn a_cloned_workspace_is_adopted_and_anything_else_is_taken_away() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        let root = tmp.path().join("srv");
        let ws = tmp.path().join("upstream");
        std::fs::create_dir_all(&ws).unwrap();
        Dit::init(&ws, &exe()).unwrap();
        let plain = tmp.path().join("plain");
        let repo = dit_vcs::Repo::init(&plain).unwrap();
        repo.set_identity("T", "t@test.local").unwrap();
        std::fs::write(plain.join("app.ts"), "x\n").unwrap();
        repo.add(".").unwrap();
        repo.commit("code").unwrap();

        let mut registry = Registry::load(&config).unwrap();
        dit_vcs::Repo::clone(&ws, &root.join("plan")).unwrap();
        let path = registry
            .adopt_clone("plan", &root.join("plan"), &exe())
            .unwrap();
        let entry = registry.get("plan").unwrap();
        assert_eq!(entry.path, path);
        assert!(entry.sync_every.is_some(), "a server's workspace syncs");
        assert!(dit_vcs::Repo::open(&path).unwrap().merge_driver_ready());

        dit_vcs::Repo::clone(&plain, &root.join("code")).unwrap();
        let err = registry
            .adopt_clone("code", &root.join("code"), &exe())
            .unwrap_err();
        assert!(matches!(err, DitError::Refuse(_)), "{err:?}");
        assert!(
            !root.join("code").exists(),
            "a clone that is not a workspace is removed"
        );
        assert!(registry.get("code").is_none());
    }

    /// A workspace with DIT's own folder committed is not taken in: a server
    /// removes its clone, and a folder a person names stays where it is.
    #[test]
    fn a_workspace_with_a_cache_from_git_is_not_taken_in() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("srv");
        let ws = tmp.path().join("upstream");
        std::fs::create_dir_all(&ws).unwrap();
        drop(Dit::init(&ws, &exe()).unwrap());
        let repo = dit_vcs::Repo::open(&ws).unwrap();
        repo.git(&["add", "-f", ".dit-cache/index.sqlite"]).unwrap();
        repo.commit("a crafted cache").unwrap();

        let mut registry = Registry::load(&tmp.path().join("config")).unwrap();
        dit_vcs::Repo::clone(&ws, &root.join("plan")).unwrap();
        let adopted = registry.adopt_clone("plan", &root.join("plan"), &exe());
        let added = registry.add(None, &ws, true);
        for refused in [adopted.unwrap_err(), added.unwrap_err()] {
            let why = refused.to_string();
            assert!(why.contains("`git rm -rf .dit-cache`"), "{why}");
        }
        assert!(!root.join("plan").exists(), "the server's clone is removed");
        assert!(ws.exists());
        assert!(registry.workspaces().is_empty());
    }
}

/// A team server's SSH public key, under `home/.ssh` — made with
/// `ssh-keygen` the first time, never replaced (ADR 0037).
pub fn server_ssh_key(home: &Path) -> Result<String, DitError> {
    Ok(dit_vcs::remote::ensure_ssh_key(home)?)
}
