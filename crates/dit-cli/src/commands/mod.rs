//! One module per context, each holding the commands for it: `issues`,
//! `docs`, `coordination` (lanes, claims, readiness, sync), `flow`, `morse`,
//! `code`, `ai`, `workspace` (making, adding and serving workspaces) and
//! `maintenance` (doctor, reindex, numbering, upgrades). The helpers here
//! are what every command shares: finding and opening the workspace, and
//! who the writer is.

use dit_core::{Dit, DitError, IssueId};

pub(crate) mod ai;
pub(crate) mod code;
pub(crate) mod coordination;
pub(crate) mod docs;
pub(crate) mod flow;
pub(crate) mod issue_context;
pub(crate) mod issues;
pub(crate) mod maintenance;
pub(crate) mod morse;
pub(crate) mod relations;
pub(crate) mod workspace;

/// Read a body from a file, or from stdin when the path is `-`: the body
/// source an agent uses — multi-paragraph text without shell quoting, a
/// filled template without an editor.
pub(crate) fn read_body_file(path: &str) -> Result<String, DitError> {
    use std::io::Read;
    if path == "-" {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        Ok(buf)
    } else {
        Ok(std::fs::read_to_string(path)?)
    }
}

/// The workspace `--workspace` or `DIT_WORKSPACE` named, resolved once at
/// start; every command that opens "the workspace" opens this, else the
/// current directory.
pub(crate) static NAMED_WORKSPACE: std::sync::OnceLock<std::path::PathBuf> =
    std::sync::OnceLock::new();

/// Where the workspace a command acts on lives.
pub(crate) fn workspace_dir() -> Result<std::path::PathBuf, DitError> {
    match NAMED_WORKSPACE.get() {
        Some(path) => Ok(path.clone()),
        None => Ok(std::env::current_dir()?),
    }
}

pub(crate) fn registry() -> Result<dit_core::Registry, DitError> {
    let dir = dit_core::config_dir().ok_or_else(|| {
        DitError::Refuse("there is no home folder to keep the workspace list in".into())
    })?;
    dit_core::Registry::load(&dir)
}

/// The name this machine lists the workspace under, for a command that has
/// to work from any folder; `None` when it is not on the list.
pub(crate) fn workspace_name(dit: &Dit) -> Option<String> {
    let root = dit.root().canonicalize().ok()?;
    registry()
        .ok()?
        .workspaces()
        .iter()
        .find(|w| w.path.canonicalize().is_ok_and(|path| path == root))
        .map(|w| w.name.clone())
}

/// Open the workspace a command acts on — refusing, before anything is
/// written, a repository that is not a DIT workspace. Without this, a dit
/// command run in a code repository took it for a workspace: it left a
/// `.dit-cache/` behind, and `dit issue new` committed into the code.
pub(crate) fn open() -> Result<Dit, DitError> {
    ensure_workspace()?;
    Dit::open(&workspace_dir()?)
}

/// Refuse a workspace-only command outside a workspace — before `open`,
/// which would leave a `.dit-cache/` behind in a repository that is not one.
pub(crate) fn ensure_workspace() -> Result<(), DitError> {
    let cwd = workspace_dir()?;
    if Dit::is_workspace(&cwd)? {
        Ok(())
    } else {
        Err(Dit::not_a_workspace())
    }
}

/// The alias writes are attributed to: what the user said, else what this
/// clone saved (the settings panel's `me`), else the machine's `$USER`.
pub(crate) fn me_for(dit: &Dit, explicit: Option<&str>) -> String {
    explicit
        .map(str::to_owned)
        .or_else(|| dit.me())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Resolve a reference to exactly one issue (ADR 0018): full id, short ref
/// or `#N`, with ambiguity rejected naming the candidates.
pub(crate) fn resolve(dit: &Dit, reference: &str) -> Result<IssueId, DitError> {
    dit.resolve(reference)
}
