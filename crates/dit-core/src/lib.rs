//! The facade — the only API the CLI, the server and the merge driver use.
//!
//! Reading and writing are separate surfaces on purpose. Every read answers
//! from the SQLite index and never opens a file: that is what keeps queries
//! fast and, more importantly, what guarantees there is exactly one
//! interpretation of "what is in this workspace" — the one the index
//! computed from git. Every write goes through a [`Transaction`] that
//! stages changes, writes them through `dit fmt`, puts them in one git
//! commit, and only then updates the index to match.
//!
//! Everything here is blocking. The two slow things underneath — running
//! git and querying SQLite — are blocking operations, and wrapping them in
//! async would infect every signature for no real parallelism: there is one
//! writer per workspace, guarded by a lock file.

// One module per bounded context, each adding its own `impl Dit` (and
// `impl Transaction` for its writes). This file keeps the two types, how a
// workspace opens, and the write pipeline every context shares.
mod activity;
mod agent;
mod ai_context;
mod arrivals;
mod attachment;
pub mod board;
pub mod code;
mod coordination;
pub mod diagnostics;
pub mod doc_templates;
mod docs;
pub mod error;
pub mod flow;
mod followup;
mod issues;
pub mod login_item;
mod maintenance;
pub mod morse;
mod numbers;
mod page;
mod ready;
pub mod registry;
mod relations;
mod releases;
pub mod sync_loop;
pub mod team;
mod unfinished;
pub mod watch;

pub use code::{
    ApiCall, ApiOperation, ApiReport, CodeGraph, CodeNeighbour, CodeNeighbourhood, CodeOverview,
    CodeUnit, CodeUnitEdge, MapEntryView, MapHealth,
};

/// Where Morse keeps environment values, server overrides and the host
/// allowlist — this machine only, gitignored from `dit init` onwards.
pub const MORSE_LOCAL_PATH: &str = ".dit/morse.local.yaml";

use std::path::{Path, PathBuf};

use dit_index::Index;
use dit_store::atomic::LockGuard;
use dit_store::{Changeset, Store};
use dit_vcs::{Repo, EMPTY_TREE};
use flow::is_doc_path;
use time::OffsetDateTime;
use unfinished::Unfinished;

/// The sanctioned disk writer (invariant I1): every write outside a
/// `Transaction` — scaffolding, drafts — goes through here, never a direct
/// `fs::write`.
pub use dit_store::atomic;

pub use board::{Board, BoardColumn};
pub use diagnostics::{Diagnostic, DiagnosticLevel};
pub use error::DitError;
// Types from below the facade that appear in its signatures. Callers
// construct arguments out of these, so they must be reachable without a
// second dependency — the facade is the only crate delivery names.
pub use agent::{
    AgentDocOptions, AgentDocReport, CodeRepoPointer, AGENT_DOC_PATH, AGENT_TOPICS,
    PERSONAL_AGENT_FILE,
};
pub use ai_context::{AiContextReport, BriefedIssue};
pub use arrivals::{
    Arrivals, ArrivedChange, ArrivedComment, ArrivedDoc, ArrivedStaleDigest, WaitFor, WaitOptions,
    WaitOutcome, WaitTick, ARRIVALS_LIST_LIMIT,
};
pub use attachment::{AttachTarget, Attached, AttachmentBytes};
pub use dit_index::{IndexedIssue, IndexedRelease, WorkspaceComment};
pub use dit_model::{
    claim_liveness, validate_date, validate_release_version, BlockerState, ChangeSummary,
    ClaimLiveness, ClearableField, Comment, Config, DataLayout, DayCount, DerivedSignal, DocEntry,
    DocPath, DocPathError, FieldPatch, Gate, Issue, IssueDraft, IssueId, IssueKind, Numbering,
    Priority, ProofMode, Readiness, Release, ReleasePatch, ReleaseStatus, StatusCategory,
    StoredFieldEvent, Workflow, WorkflowStatus, CONTENT_ROOTS, DOC_ROOTS, GENERATED_INDEX_MARKER,
};
pub use dit_model::{
    is_media_type, morse_file_path_problem, InlineRequest, MultipartPart, PartContent, RawContent,
    RequestBody,
};
pub use dit_model::{AiContext, AiContextDraft, AiContextProblem, AiContextRead, AiField};
pub use dit_model::{AttachmentError, ImageKind, MAX_ATTACHMENT_BYTES};
pub use dit_model::{
    Capture, Expect, ExpectRule, JsonCheck, MorseScenario, MorseStep, MorseValue, OperationRef,
    Selector, SpecField, SpecOperation, SpecParam, SpecServer, StepTarget,
};
pub use dit_model::{FlowGroup, FlowPhase, FlowShape, PHASE_LABEL_PREFIX};
pub use dit_parse::{ai_context_text, parse_ai_context_text, AiContextChange, AiContextTextError};
pub use dit_parse::{ImportReport, ImportedScenario};
pub use dit_vcs::{HeldCommits, OnConflict, SyncOptions, SyncReport};
pub use doc_templates::{DocTemplate, DOC_TEMPLATE_DIR};
pub use flow::{
    EdgeDisposition, FlowBoard, FlowClaim, FlowEdge, FlowLane, FlowNode, FlowOutsideBlocker,
    FlowSummary,
};
pub use login_item::{LoginItem, LOGIN_ITEM_LABEL};
pub use morse::{morse_selector, morse_value_from_json, morse_value_to_json};
pub use morse::{
    EnvEdit, EnvImported, ImportOutcome, ImportSource, LastRun, MorseEnvView, MorseEnvsView,
    MorseReport, MorseRunRecord, MorseScenarioDetail, MorseScenarioView, MorseSpecView,
    ProofHealth, ProofView, RunStepLine, ScenarioEdit, ScenarioHealth, SendDraft, SendTarget,
    SyncOutcome, SEND_KEY_PREFIX,
};
pub use registry::{
    config_dir, default_workspace_root, home, server_ssh_key, Registry, WorkspaceEntry,
};
pub use sync_loop::{last_sync_of, LastSync, SyncLoop, SyncState};
// Delivery reports what a run did, so the shapes it reports come through
// the facade rather than making every caller depend on the adapter.
pub use activity::{ActivitySummary, CategoryCounts};
pub use coordination::{
    ClaimOptions, ClaimReport, InboxItem, LaneSpec, ReadyIssue, WorkflowInitReport,
};
pub use dit_model::{DependencyKind, LinkSource};
pub use dit_morse::{RunOutcome, StepOutcome};
pub use flow::FlowShapeRef;
pub use followup::{shell_quote, FollowUp};
pub use issues::IssuePage;
pub use maintenance::{
    run_merge_driver, IndexReport, IndexSnapshot, IndexState, MigrationReport, ReindexMode,
    SkippedFile, CURRENT_ATTEMPTS,
};
pub use numbers::{DuplicateRenumber, NumberMention, NumberMove};
pub use page::{
    one_line, AiContextSection, AiContextStart, Availability, BlockerFacts, BlockerItem,
    BodySection, BudgetReport, ClaimState, ClaimView, CodeItem, CodeRootState, CodeRootView,
    CommentItem, ConflictKind, ContextIssue, ContextReadiness, ContextRequest, DecisionConflict,
    DecisionItem, DecisionState, DocPointer, IssueContext, LinkedBy, Locator, Pointer,
    QuestionItem, RelatedItem, Relation, Section, Unreachable, CONTEXT_SCHEMA, CONTEXT_VERSION,
    DEFAULT_BUDGET, MAX_BUDGET, MAX_CONTEXT_BYTES, MIN_BUDGET,
};
pub use ready::{
    NotPickable, ReadyItem, ReadyList, ReadyRequest, DEFAULT_READY_LIMIT, MAX_READY_LIMIT,
    READY_SCHEMA, READY_VERSION,
};
pub use relations::{
    DependencyHop, DependencyHub, IssueBrief, IssueNeighbourhood, IssueRelations, LinkIn, LinkOut,
    RelationEdge, RelationKind,
};
pub use watch::spawn as spawn_watcher;

/// Head/branch/dirty facts for a status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoStatus {
    pub branch: String,
    pub head: String,
    pub dirty: bool,
}

/// Where a repository's own code map lives (ADR 0025).
pub const CODE_DIR: &str = ".dit/code";

/// What a repository mapped without config treats as generated, besides a
/// file whose header says so (`@generated`, `DO NOT EDIT`).
const REPO_MAP_GENERATED: [&str; 4] = [
    "**/generated/**",
    "**/__generated__/**",
    "**/*.generated.*",
    "**/*.gen.*",
];

/// An open workspace: git repo + files on one side, the index on the other.
pub struct Dit {
    store: Store,
    index: Index,
    repo: Repo,
    workflow: Workflow,
    config: Config,
    /// Why `workflow` fell back to the default, if it did. A broken
    /// workflow.yaml must not stop the workspace from opening — reading and
    /// writing still work — but it must be visible in `doctor`.
    schema_problem: Option<String>,
    /// Opened as a code map of a repository that is not a workspace: there
    /// are no issues to read and nothing may be written.
    code_only: bool,
    /// Served by a team server (ADR 0037): the workspace's own content is
    /// all it reads — a linked checkout named in `repos:` is never opened
    /// from this machine's disk.
    confined: bool,
    /// Where a team server keeps its accounts (ADR 0037): a write by one of
    /// them is committed with that person as git's author. `None` leaves
    /// the author to this clone's git identity.
    team_accounts: Option<PathBuf>,
}

impl std::fmt::Debug for Dit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The index connection and git handle don't print anything useful;
        // where the workspace lives is the identity that matters in a log.
        f.debug_struct("Dit")
            .field("root", &self.repo.root())
            .finish()
    }
}

impl Dit {
    /// Open a workspace. The directory must be a git repository; `.dit/`
    /// itself may be missing or empty (the first transaction bootstraps it).
    pub fn open(workspace: &Path) -> Result<Dit, DitError> {
        let repo = Repo::open(workspace)?;
        let store = Store::open(repo.root());
        let index = Index::open(&store.layout().cache_dir().join("index.sqlite"))?;
        let mut dit = Dit {
            store,
            index,
            repo,
            workflow: Workflow::default_workflow(),
            config: Config::default(),
            schema_problem: None,
            code_only: false,
            confined: false,
            team_accounts: None,
        };
        dit.reload_schema();
        // Self-heal the cache before the first read: a version bump drops it,
        // a fresh clone lacks it, and another process's commits move HEAD
        // past the watermark — none of those should ever surface as an empty
        // board. Cheap when current (one git call, one sqlite read); a
        // failure is logged, never fatal — reads answer empty and `doctor`
        // says so, which is better than refusing to open the workspace.
        if let Err(e) = dit.catch_up() {
            tracing::warn!("startup index refresh failed: {e} — run `dit reindex`");
        }
        Ok(dit)
    }

    /// Whether the repository holding `path` is a DIT workspace: it carries
    /// `.dit/config.yaml`, the marker `dit init` writes. `open` is lenient on
    /// purpose (a fresh clone must open), so commands that only make sense in
    /// a workspace ask this first — before opening creates a cache.
    pub fn is_workspace(path: &Path) -> Result<bool, DitError> {
        let repo = Repo::open(path)?;
        Ok(repo.root().join(".dit").join("config.yaml").exists())
    }

    /// Open the code map for the repository holding `path` (ADR 0025). A DIT
    /// workspace with `code:` roots maps those, across repositories. Any
    /// other repository maps itself, with no config: one root covering the
    /// whole tree, its index under `.dit/code/`, where a person can see it
    /// and a `.gitignore` inside keeps it out of every commit — the
    /// repository's own `.gitignore` is never touched.
    pub fn open_code(path: &Path) -> Result<Dit, DitError> {
        if Dit::is_workspace(path)? {
            let dit = Dit::open(path)?;
            if !dit.config.code.is_empty() {
                return Ok(dit);
            }
        }
        Dit::open_repo_map(path)
    }

    /// Open the repository holding `path` for `dit ui`: the workspace when it
    /// is one — with or without code roots — and otherwise its code map.
    pub fn open_for_ui(path: &Path) -> Result<Dit, DitError> {
        if Dit::is_workspace(path)? {
            Dit::open(path)
        } else {
            Dit::open_repo_map(path)
        }
    }

    fn open_repo_map(path: &Path) -> Result<Dit, DitError> {
        let repo = Repo::open(path)?;
        let root = repo.root().to_path_buf();
        let dir = root.join(CODE_DIR);
        let ignore = dir.join(".gitignore");
        if !ignore.exists() {
            dit_store::atomic::write(
                &ignore,
                "# DIT's code map of this repository: derived from git, rebuilt on demand,\n\
                 # never committed. Delete the directory at any time.\n*\n",
            )?;
        }
        let index = Index::open(&dir.join("index.sqlite"))?;
        let id = root
            .file_name()
            .map(|n| n.to_string_lossy().replace(':', "-"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "repo".to_owned());
        let config = Config {
            code: vec![dit_model::CodeRoot {
                id,
                repo: None,
                include: Vec::new(),
                exclude: vec![".dit/**".to_owned()],
                generated: REPO_MAP_GENERATED.iter().map(|g| (*g).to_owned()).collect(),
                git_ref: None,
                python_paths: Vec::new(),
            }],
            ..Config::default()
        };
        Ok(Dit {
            store: Store::open(&root),
            index,
            repo,
            workflow: Workflow::default_workflow(),
            config,
            schema_problem: None,
            code_only: true,
            confined: false,
            team_accounts: None,
        })
    }

    /// Whether this is a repository's code map rather than a workspace — the
    /// UI shows only the Code screen, and every write is refused.
    pub fn code_only(&self) -> bool {
        self.code_only
    }

    /// The refusal a workspace-only command gives outside one.
    pub fn not_a_workspace() -> DitError {
        DitError::Refuse(
            "this repository is not a DIT workspace — name the workspace with \
             `dit -W <name> …` (`dit workspace list` shows them), or make this one \
             with `dit init` (`dit init --ai` also installs the agent guide)"
                .into(),
        )
    }

    /// Re-read workflow.yaml and config.yaml from disk. Called when opening
    /// and after any rebuild, so hand edits to the schema take effect on the
    /// next open instead of being masked by a stale copy.
    fn reload_schema(&mut self) {
        self.schema_problem = None;
        let layout = self.store.layout();
        match std::fs::read_to_string(layout.workflow_yaml()) {
            Ok(text) => match dit_parse::parse_workflow(&text) {
                Ok(wf) => self.workflow = wf,
                Err(e) => {
                    self.workflow = Workflow::default_workflow();
                    self.schema_problem = Some(format!("workflow.yaml: {e}"));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.schema_problem = Some(format!("workflow.yaml: {e}")),
        }
        match std::fs::read_to_string(layout.config_yaml()) {
            Ok(text) => match dit_parse::parse_config(&text) {
                Ok(cfg) => self.config = cfg,
                Err(e) => {
                    self.config = Config::default();
                    self.schema_problem = Some(self.schema_problem.take().map_or_else(
                        || format!("config.yaml: {e}"),
                        |prior| format!("{prior}; config.yaml: {e}"),
                    ));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.schema_problem = Some(format!("config.yaml: {e}")),
        }
    }

    // -- reads ----------------------------------------------------------------

    /// Where this workspace lives — the repo root, not the directory passed
    /// to `open` (which may have been a subdirectory).
    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The workflow this workspace runs on.
    pub fn workflow(&self) -> &Workflow {
        &self.workflow
    }

    /// This workspace's `.dit/config.yaml`, as loaded when it was opened.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Where this workspace's content roots live (ADR 0005) — the one bit
    /// every consumer branches on.
    pub fn layout(&self) -> DataLayout {
        self.store.layout().kind()
    }

    /// The alias this clone attributes writes to, if one was saved with
    /// [`Dit::set_me`]. Callers layer their own precedence on top (an
    /// explicit flag or `DIT_ME` wins; `$USER` is the last guess).
    pub fn me(&self) -> Option<String> {
        self.repo.alias()
    }

    /// Save the alias later writes are attributed to. It lives in the
    /// clone's git config — the same place as the git identity, and the
    /// honest one: it is a fact about who sits at this clone, not workspace
    /// data, so it is never committed and never shared. The shape is the
    /// comment-file rule (lowercase letters, digits, dashes), refused here so
    /// no later comment fails on a name that cannot be a file name.
    pub fn set_me(&self, alias: &str) -> Result<(), DitError> {
        let alias = alias.trim();
        check_alias(alias)?;
        self.repo.set_alias(alias)?;
        Ok(())
    }

    /// Branch, head and dirtiness for status displays. Best effort: an
    /// unborn branch (no commits yet) still reports, with an empty head.
    pub fn status(&self) -> RepoStatus {
        let branch = self
            .repo
            .current_branch()
            .unwrap_or_else(|_| "(unborn)".into());
        let head = self.repo.head().unwrap_or_default();
        // A git status that cannot run must not read as "everything is
        // committed" — reporting a dirty tree is the safe direction.
        let dirty = !self.repo.is_clean().unwrap_or(false);
        RepoStatus {
            branch,
            head,
            dirty,
        }
    }

    // -- writes -----------------------------------------------------------------

    /// Commit writes on behalf of the people in the team accounts under
    /// `config_dir` (ADR 0037): the author git records is the person, name
    /// and email; the committer stays this clone's identity.
    pub fn commit_for_team(&mut self, config_dir: &Path) {
        self.team_accounts = Some(config_dir.to_path_buf());
    }

    /// Begin a write. Fails with [`DitError::Busy`] when another process
    /// holds the workspace lock, and with [`DitError::Refuse`] while a rebase
    /// is stopped in this clone (ADR 0040). The author is named here, not read from
    /// config, because a server may commit on behalf of the person who
    /// clicked — attribution must follow the action, not the machine.
    pub fn transaction(&mut self, author: &str) -> Result<Transaction<'_>, DitError> {
        let lock = self.lock_for_writing(author)?;
        let prev_head = self.repo.head().ok();
        let store_tx = self.store.transaction(OffsetDateTime::now_utc(), author);
        Ok(Transaction {
            dit: self,
            store_tx,
            lock,
            prev_head,
            number_cursor: None,
        })
    }

    /// The write lock, for everything that writes files and commits them —
    /// a [`Transaction`] and the few writes that are not one. `holder` is
    /// the name a refused writer reads. A sync holding the lock is waited
    /// for: its rebase is short, and failing an agent's write because a
    /// background sync was mid-tick would be a spurious error.
    pub(crate) fn lock_for_writing(&self, holder: &str) -> Result<LockGuard, DitError> {
        let lock_path = self.store.layout().write_lock();
        let lock = acquire_lock_waiting(&lock_path, holder, |h| h == SYNC_HOLDER)?;
        // Looked at under the lock, so a rebase the sync is in the middle of
        // is never seen here.
        refuse_midway(&self.repo)?;
        self.finish_killed_save();
        Ok(lock)
    }
}

/// A write in progress. Everything it stages is formatted, written, put in
/// ONE git commit by [`Transaction::commit`], and mirrored into the index —
/// or, with [`Transaction::abort`] or a drop, leaves nothing behind.
pub struct Transaction<'a> {
    dit: &'a mut Dit,
    store_tx: dit_store::Transaction,
    lock: LockGuard,
    /// HEAD before this transaction commits. The diff from here to the new
    /// HEAD is exactly what this transaction did, which is what the index
    /// needs to absorb.
    prev_head: Option<String>,
    /// The last number this transaction assigned (ADR 0007). The index knows
    /// nothing about staged-but-uncommitted issues, so a second `create`
    /// inside the same transaction counts up from here instead of re-reading
    /// a stale max.
    number_cursor: Option<u32>,
}

impl std::fmt::Debug for Transaction<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transaction")
            .field("staged", &self.store_tx.staged_len())
            .finish()
    }
}

impl<'a> Transaction<'a> {
    /// Write everything staged, commit it as one git commit, and bring the
    /// index up to date. `Ok(None)` means nothing was staged — not an error,
    /// the caller's "nothing to do" is already true.
    pub fn commit(self, message: &str) -> Result<Option<String>, DitError> {
        let Transaction {
            dit,
            store_tx,
            lock,
            prev_head,
            number_cursor: _,
        } = self;
        let root = dit.repo.root();
        let rel_paths: Vec<String> = store_tx
            .writes()
            .map(|(p, _)| rel_to_root(root, p))
            .collect();
        if rel_paths.is_empty() {
            return Ok(None);
        }
        refuse_unsafe_save(&dit.repo, &rel_paths)?;
        dit.note_save(&Unfinished::new(
            prev_head.as_deref(),
            store_tx.author(),
            message,
            store_tx
                .writes()
                .map(|(p, new)| (rel_to_root(root, p), new)),
        ));
        let result = match store_tx.finish() {
            Ok(changeset) => {
                Self::commit_and_absorb(dit, changeset, &rel_paths, prev_head.as_deref(), message)
            }
            Err(e) => {
                dit.forget_save();
                Err(e.into())
            }
        };
        drop(lock);
        result
    }

    /// Commit the changeset's paths, and mirror the result into the index. On
    /// any failure the files are rolled back too, so git's index and the
    /// working tree are as they were — a failed write must not leave half a
    /// change lying around.
    fn commit_and_absorb(
        dit: &mut Dit,
        changeset: Changeset,
        rel_paths: &[String],
        prev_head: Option<&str>,
        message: &str,
    ) -> Result<Option<String>, DitError> {
        match dit.commit_as(prev_head, &changeset.author, message, rel_paths) {
            Ok(saved) => {
                // Kept while git's index is behind: the next writer sees to it.
                if saved.index_current {
                    dit.forget_save();
                }
                let Some(head) = saved.commit else {
                    return Ok(None);
                };
                if let Err(e) = dit.absorb_commit(prev_head, &head) {
                    // The commit itself succeeded. Git is the source of truth
                    // and the index is a rebuildable cache, so a failed absorb
                    // degrades to a stale index, never to a lost write.
                    tracing::warn!(
                        "index not updated after commit {head}: {e} — run `dit reindex`"
                    );
                }
                Ok(Some(head))
            }
            Err(e) => {
                changeset.rollback();
                dit.forget_save();
                Err(e)
            }
        }
    }

    /// Forget everything: staged writes never reached disk, so dropping the
    /// store transaction undoes the whole thing. The lock releases on drop.
    pub fn abort(self) {
        tracing::warn!(
            "transaction aborted — {} staged writes discarded",
            self.store_tx.staged_len()
        );
    }
}

impl Dit {
    /// Commit exactly `paths`, read at the commit `base`, as `author`, a DIT
    /// alias; empty names nobody.
    pub(crate) fn commit_as(
        &self,
        base: Option<&str>,
        author: &str,
        message: &str,
        paths: &[String],
    ) -> Result<dit_vcs::Saved, DitError> {
        let (message, by) = self.attributed(author, message);
        self.repo
            .commit_paths(base, paths, &message, by.as_ref())
            .map_err(|e| match e {
                dit_vcs::VcsError::BranchMoved => {
                    DitError::Refuse(format!("nothing was saved: {e} — try again"))
                }
                other => other.into(),
            })
    }

    /// The message and the git author of a commit `author` makes. The alias
    /// rides as a commit trailer so history can attribute events to the
    /// person who acted even when a whole team shares one machine identity
    /// (a server, CI, or a shared box).
    pub(crate) fn attributed(
        &self,
        author: &str,
        message: &str,
    ) -> (String, Option<dit_vcs::CommitAuthor>) {
        if author.is_empty() {
            return (message.to_owned(), None);
        }
        (
            format!("{message}\n\nDit-Author: {author}"),
            self.team_author(author),
        )
    }

    /// Write whole files that are neither issue nor page — the settings, the
    /// agent guide — and commit exactly them; `files` are repo-relative paths
    /// with their new text. The caller holds the write lock. A failure puts
    /// every file back.
    pub(crate) fn write_and_commit(
        &self,
        author: &str,
        message: &str,
        files: &[(String, String)],
    ) -> Result<(), DitError> {
        let base = self.repo.head().ok();
        let paths: Vec<String> = files.iter().map(|(rel, _)| rel.clone()).collect();
        refuse_unsafe_save(&self.repo, &paths)?;
        self.note_save(&Unfinished::new(
            base.as_deref(),
            author,
            message,
            files
                .iter()
                .map(|(rel, text)| (rel.clone(), Some(text.as_bytes()))),
        ));
        let mut before = Vec::new();
        let result = files
            .iter()
            .try_for_each(|(rel, text)| {
                let file = self.repo.root().join(rel);
                before.push((file.clone(), std::fs::read(&file).ok()));
                atomic::write(&file, text).map_err(DitError::from)
            })
            .and_then(|()| self.commit_as(base.as_deref(), author, message, &paths));
        if result.is_err() {
            for (file, previous) in before {
                let _ = match previous {
                    Some(bytes) => atomic::write_bytes(&file, &bytes),
                    None => atomic::remove_file(&file),
                };
            }
        }
        if !result.as_ref().is_ok_and(|saved| !saved.index_current) {
            self.forget_save();
        }
        result.map(drop)
    }

    /// The person behind `alias` on a team server, as git's author. An alias
    /// that is no account is DIT's own housekeeping, committed by the server.
    fn team_author(&self, alias: &str) -> Option<dit_vcs::CommitAuthor> {
        let team = match team::Team::load(self.team_accounts.as_ref()?) {
            Ok(team) => team,
            Err(e) => {
                // The trailer still names them: attribution in DIT is whole,
                // and somebody's change is not lost over a forge's avatar.
                tracing::warn!("committing without `{alias}` as git's author: {e}");
                return None;
            }
        };
        let who = team.get(alias)?;
        Some(dit_vcs::CommitAuthor::new(&who.name, &who.email, alias))
    }

    /// Bring the index up to date with one fresh commit: re-read every file
    /// the commit touched, and record the field events it implies. The diff
    /// range is `prev_head..head` (or the whole history for a first commit),
    /// which keeps deletions from old commits out of the work.
    fn absorb_commit(&mut self, prev_head: Option<&str>, head: &str) -> Result<(), DitError> {
        let base = prev_head.unwrap_or(EMPTY_TREE);
        let layout = self.store.layout().kind();
        let diff = self.repo.name_status(base, head, layout.diff_pathspecs())?;
        for (status, new_path) in &diff {
            let new_path = new_path.as_str();
            // A deletion names a file that is no longer at `head`; its id
            // is read from the side that still has it. Deletions arriving
            // through sync rebuild the whole index anyway, so this only has
            // to be right for this tool's own `delete_issue`.
            if *status == 'D' {
                let Some(old_text) = self.repo.show_text(&format!("{base}:{new_path}")) else {
                    continue;
                };
                if dit_model::looks_like_issue_body(new_path, layout) {
                    if let Ok((issue, _)) = dit_parse::parse_issue(&old_text) {
                        self.index.remove_issue(&issue.id)?;
                    }
                } else if is_doc_path(new_path) {
                    // A deleted document takes its flow shapes and links with it.
                    self.index.clear_flow_shapes_at(new_path)?;
                    self.index.remove_doc_links(new_path)?;
                    self.index.clear_morse_scenarios_at(new_path)?;
                    self.index.clear_code_maps_at(new_path)?;
                } else if new_path.contains("/comments/") {
                    if let Ok(comment) = dit_parse::parse_comment(&old_text) {
                        self.index.remove_comment(&comment.id)?;
                    }
                }
                continue;
            }
            let Some((text, blob)) = self.repo.show_blob(&format!("{head}:{new_path}")) else {
                continue;
            };
            if dit_model::looks_like_issue_body(new_path, layout) {
                if let Ok((issue, _)) = dit_parse::parse_issue(&text) {
                    self.index.upsert_issue(&issue, new_path, &blob)?;
                }
            } else if dit_model::is_release_file(new_path) {
                if let Ok((release, _)) = dit_parse::parse_release(&text) {
                    self.index.upsert_release(&release, new_path)?;
                }
            } else if new_path.contains("/comments/") {
                if let Ok(comment) = dit_parse::parse_comment(&text) {
                    if let Some(parent) = self.issue_owning(new_path)? {
                        self.index.upsert_comment(&parent, &comment)?;
                    }
                }
            } else if is_doc_path(new_path) {
                // A `dit-flow` fence (ADR 0020) reaches the diagram on the
                // same write that saved it, rather than waiting for a full
                // reindex — the screen is live on any process's write, and
                // shaping a flow is a write like any other.
                self.index.clear_flow_shapes_at(new_path)?;
                self.absorb_flow_fences(new_path, &text)?;
                self.index
                    .replace_doc_links(new_path, &dit_parse::wiki_links(&text))?;
                self.index.clear_morse_scenarios_at(new_path)?;
                self.absorb_morse_fences(new_path, &text)?;
                self.judge_morse_scenarios()?;
                self.index.clear_code_maps_at(new_path)?;
                self.absorb_map_fences(new_path, &text)?;
            }
        }
        let events = dit_vcs::walk_field_events(&self.repo, prev_head, layout)?;
        self.index.record_field_events(&events)?;
        // A watermark claims the index matches a commit. This absorbed only
        // `base..head`, so it may move only from `base`: an index that was
        // already behind stays marked behind, and the next catch-up heals it.
        // The state watermark is what the watcher (ADR 0017) compares HEAD
        // against: own-process writes move it here, so the watcher no-ops
        // and a write announces exactly once.
        for tier in ["events", "state"] {
            if self.index.watermark(tier)?.as_deref() == prev_head {
                self.index.set_watermark(tier, head)?;
            }
        }
        Ok(())
    }

    /// [`issue_owning`] read from HEAD, for a single comment.
    fn issue_owning(&self, comment_path: &str) -> Result<Option<IssueId>, DitError> {
        Ok(issue_owning(comment_path, |path| {
            self.repo.show_text(&format!("HEAD:{path}"))
        }))
    }
}

/// The issue a comment file belongs to: the body file living in the folder
/// above `comments/` — `README.md` since ADR 0006, the legacy `issue.md` for
/// folders that predate it. Derived from the tree, never stored, so a moved
/// folder cannot orphan a comment. `text_at` gives a path's committed text.
pub(crate) fn issue_owning(
    comment_path: &str,
    text_at: impl Fn(&str) -> Option<String>,
) -> Option<IssueId> {
    let (dir, _) = comment_path.split_once("/comments/")?;
    if dir.is_empty() {
        return None;
    }
    let text = [
        dit_model::ISSUE_BODY_FILE,
        dit_model::LEGACY_ISSUE_BODY_FILE,
    ]
    .iter()
    .find_map(|name| text_at(&format!("{dir}/{name}")))?;
    dit_parse::parse_issue(&text)
        .ok()
        .map(|(issue, _)| issue.id)
}

/// Refuse to write while git is in the middle of something: the save's commit
/// would finish it, with whatever it has staged, or be made on a history that
/// is about to be replaced.
pub(crate) fn refuse_midway(repo: &Repo) -> Result<(), DitError> {
    match repo.in_progress() {
        None => Ok(()),
        Some("rebase") => Err(DitError::Refuse(
            "nothing was saved: this workspace stopped halfway through a sync, and that has \
             to be finished first. On a team server it clears by itself within a few minutes, \
             so try again; in your own clone, `git status` shows what to finish."
                .into(),
        )),
        Some(what) => Err(DitError::Refuse(format!(
            "nothing was saved: a git {what} in this workspace is not finished, and this save \
             would have become part of it. Finish it with `git commit`, or drop it with \
             `git {what} --abort`, then try again."
        ))),
    }
}

/// How long a save waits for another git to finish with the index: a `git
/// status` holds it for a moment, a commit with an open editor for minutes.
const GIT_IS_BRIEF: std::time::Duration = std::time::Duration::from_secs(2);

/// Wait for a git that has the index for a moment; the lock it still holds
/// after [`GIT_IS_BRIEF`].
pub(crate) fn wait_for_git(repo: &Repo) -> Option<PathBuf> {
    let deadline = std::time::Instant::now() + GIT_IS_BRIEF;
    while std::time::Instant::now() < deadline {
        repo.index_lock()?;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    repo.index_lock()
}

/// Refuse a save that would undo somebody's work: a file here is older than
/// the last commit, or a git is at work. That git may be a commit somebody is
/// still writing, and a save in between would make it fail.
pub(crate) fn refuse_unsafe_save(repo: &Repo, paths: &[String]) -> Result<(), DitError> {
    if let Some(lock) = wait_for_git(repo) {
        return Err(DitError::Refuse(format!(
            "nothing was saved: another git is at work in this workspace, or was stopped in the \
             middle and left {}. Try again when it has finished. On a team server, ask whoever \
             runs it.",
            lock.display()
        )));
    }
    refuse_old_files(repo, paths)
}

/// Refuse to save over files that are older than the last commit: the branch
/// moved and this folder did not, so what DIT read is not what is committed,
/// and saving an edit of it would undo that commit's change.
pub(crate) fn refuse_old_files(repo: &Repo, paths: &[String]) -> Result<(), DitError> {
    let old = repo.older_than_head(Some(paths))?;
    let Some(first) = old.first() else {
        return Ok(());
    };
    let path = &first.path;
    let more = match old.len() - 1 {
        0 => String::new(),
        n => format!(" (and {n} more; `dit doctor` lists them)"),
    };
    Err(DitError::Refuse(if first.deleted {
        format!(
            "nothing was saved: a commit deleted `{path}`{more}, but an old copy is still in this \
             folder, and saving it would bring it back. Delete the file here if it should stay \
             deleted, or commit it with git to keep it, then try again. On a team server, ask \
             whoever runs it."
        )
    } else {
        format!(
            "nothing was saved: `{path}`{more} is older here than in the last commit, and saving \
             it would undo that commit's change. If the text here is the one to keep, commit the \
             file with git. If not, \
             `git restore --source=HEAD --staged --worktree -- '{path}'` takes the committed \
             text; edits made here by hand and not committed are then lost. Then try again. On a \
             team server, ask whoever runs it."
        )
    }))
}

/// A repo-relative, forward-slash path for git arguments — git on every
/// platform accepts this form, and quoting the wrong separator would fail
/// only on Windows, which is exactly where nobody is looking.
/// Commits fail outright without a git identity. A repo-local default keeps
/// a workspace writable on a fresh computer — made by `dit init`, or added
/// from elsewhere — and anyone who cares replaces it with their real name.
pub(crate) fn ensure_identity(repo: &Repo) -> Result<(), DitError> {
    if !repo.has_identity() {
        let who = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "dit".to_owned());
        repo.set_identity(&who, &format!("{who}@dit.local"))?;
    }
    Ok(())
}

fn rel_to_root(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

/// The shape of an alias: lowercase letters, digits and dashes — the
/// comment-file rule, since an alias becomes part of comment file names and
/// the author of commits. One rule for every place that accepts one.
pub(crate) fn check_alias(alias: &str) -> Result<(), DitError> {
    if alias.is_empty() {
        return Err(DitError::Refuse("an alias is required".into()));
    }
    if !alias
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(DitError::Refuse(format!(
            "`{alias}` cannot be an alias — use lowercase letters, digits and dashes"
        )));
    }
    Ok(())
}

/// The name the sync takes the write lock under (ADR 0036) — what a busy
/// writer is shown, and the one holder a writer waits for.
pub(crate) const SYNC_HOLDER: &str = "dit sync";

/// How long a lock that is only ever held briefly is waited for: a sync's
/// rebase by a writer, and any writer by a sync.
const LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

/// Take the write lock, retrying for up to [`LOCK_PATIENCE`] while
/// `wait_for` accepts the current holder; any other holder is reported as
/// [`DitError::Busy`] at once.
pub(crate) fn acquire_lock_waiting(
    lock_path: &Path,
    author: &str,
    wait_for: impl Fn(&str) -> bool,
) -> Result<LockGuard, DitError> {
    let deadline = std::time::Instant::now() + LOCK_PATIENCE;
    loop {
        match atomic::acquire_lock(lock_path, author) {
            Ok(guard) => return Ok(guard),
            Err(_) => {
                let held_by = atomic::lock_holder(lock_path);
                // No name to read: the lock was released between the attempt
                // and the read, or its holder has not written its name yet.
                // Either way it is changing hands — try again, never fail as
                // busy with nobody named.
                let handover = held_by.is_empty();
                if std::time::Instant::now() >= deadline || !(handover || wait_for(&held_by)) {
                    return Err(DitError::Busy { held_by });
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// Render markdown to safe HTML — the only rendering path the UI uses, so
/// the sanitizer and the wire format can never drift apart.
pub fn render_markdown(text: &str) -> String {
    dit_parse::render_html(text)
}

/// A random hex token for the local server's session auth. Same entropy
/// source as issue ids: the OS, not a clock.
pub fn generate_token() -> Result<String, DitError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| DitError::Io(std::io::Error::other(e.to_string())))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn repo_relative_paths_use_forward_slashes() {
        let rel = rel_to_root(Path::new("/w"), Path::new("/w/.dit/issues/x/issue.md"));
        assert_eq!(rel, ".dit/issues/x/issue.md");
    }
}
