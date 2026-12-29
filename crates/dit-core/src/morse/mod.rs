//! Morse (§20, ADR 0022): the read side of API scenarios, and the reindex
//! pass that fills it.
//!
//! Two things are assembled here and neither of them sends a request. The
//! catalogue is derived from each registered OpenAPI document at reindex —
//! never copied into a DIT file (I5) — and every scenario found in a
//! `dit-morse` fence is judged against it: is the spec it was pinned to
//! still where it was, and does every operation it names still exist?
//!
//! Both answers are computed during reindex and stored, so the read path
//! still comes only from the index (I2). Firing a scenario is Morse 2 and
//! lives in `dit-morse`; nothing in this module can reach the network (I11).
//!
//! The rest of Morse sits beside this file: [`plan`] turns a scenario into
//! a run plan, [`run`] fires one through `dit-morse` and records the
//! result, [`edit`] is the workbench's scenario editing (ADR 0023), [`env`]
//! the machine-local environments and host allowlist, and [`import`] reads
//! Postman and curl (ADR 0027).

use std::path::Path;

use dit_index::{StoredMorseProof, StoredMorseScenario, StoredMorseSpec};
use dit_model::{MorseScenario, SpecEntry, StepTarget};
use dit_vcs::Repo;

use crate::{Dit, DitError};

mod edit;
mod env;
mod import;
mod plan;
mod run;

use run::parse_run_line;

pub use edit::{
    morse_selector, morse_value_from_json, morse_value_to_json, MorseScenarioDetail, ScenarioEdit,
    MORSE_FILE_MAX_BYTES,
};
pub use env::{EnvEdit, EnvImported, MorseEnvView, MorseEnvsView};
pub use import::{ImportOutcome, ImportSource};
pub use run::{MorseRunRecord, SendDraft, SendTarget, SyncOutcome, SEND_KEY_PREFIX};

/// One registered spec, as the catalogue holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MorseSpecView {
    pub id: String,
    /// The linked repo holding it (Mode A), or `None` for this workspace.
    pub repo: Option<String>,
    pub path: String,
    pub title: Option<String>,
    pub version: Option<String>,
    /// The commit of the repo holding the spec when the catalogue was built.
    pub head: Option<String>,
    pub operations: Vec<dit_model::SpecOperation>,
    /// The document's `servers:`.
    pub servers: Vec<dit_model::SpecServer>,
    /// Why the document could not be read, when it could not. A spec with a
    /// problem still appears: a service whose document has gone missing is
    /// something to say out loud, not something to hide.
    pub problem: Option<String>,
}

/// What `dit morse check` reports about one scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScenarioHealth {
    /// The spec has not moved since the pin and every operation resolves.
    Fresh,
    /// The spec has moved. The scenario may still be correct — that is what
    /// running it answers — but nothing has checked since.
    Stale { commits: usize },
    /// It cannot be run as written: an operation that no longer exists, an
    /// unregistered spec, a value nothing provides.
    Broken { reasons: Vec<String> },
    /// The fence itself did not parse.
    Unreadable { detail: String },
}

impl ScenarioHealth {
    /// The one-word name of this state, as screens and the CLI show it.
    pub fn label(&self) -> &'static str {
        match self {
            ScenarioHealth::Fresh => "fresh",
            ScenarioHealth::Stale { .. } => "stale",
            ScenarioHealth::Broken { .. } => "broken",
            ScenarioHealth::Unreadable { .. } => "unreadable",
        }
    }
}

/// One scenario, and where to find it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MorseScenarioView {
    pub scenario: String,
    pub path: String,
    pub line: usize,
    pub spec_id: String,
    pub pin: String,
    pub env: Option<String>,
    /// Step ids in order — enough for a list without re-parsing the fence.
    pub steps: Vec<String>,
    /// The variable names the environment must provide. Names only: a value
    /// in a committed file would be a secret in git history (§20.6).
    pub requires: Vec<String>,
    pub health: ScenarioHealth,
    /// The most recent run, if this workspace has one since its last
    /// reindex. Derived and disposable (§20.7) — it says what one machine
    /// saw at one moment, which is why it never reaches a file.
    pub last_run: Option<LastRun>,
    /// Where it was proven green, one per environment, each judged against
    /// the spec as it stands (ADR 0024).
    pub proofs: Vec<ProofView>,
}

/// One environment's proof, as `check`, the screen and readiness read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofView {
    pub env: String,
    pub commit: String,
    pub on: String,
    pub health: ProofHealth,
}

/// Whether a proof still speaks for the spec as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProofHealth {
    /// Proven against the spec at its current state.
    Fresh,
    /// The spec has moved `commits` times since it was proven.
    Stale { commits: usize },
    /// The proof cannot be judged: its commit is not in the spec's history,
    /// or the spec could not be read.
    Broken { reason: String },
}

impl ProofView {
    /// Proven for the spec as it stands — what readiness asks (ADR 0024).
    pub fn holds(&self) -> bool {
        self.health == ProofHealth::Fresh
    }
}

fn proof_view(p: StoredMorseProof) -> ProofView {
    let health = match (&p.broken, p.stale_by) {
        (Some(reason), _) => ProofHealth::Broken {
            reason: reason.clone(),
        },
        (None, Some(0)) => ProofHealth::Fresh,
        (None, Some(commits)) => ProofHealth::Stale { commits },
        (None, None) => ProofHealth::Broken {
            reason: "the spec's repository could not be read to judge it".to_owned(),
        },
    };
    ProofView {
        env: p.env,
        commit: p.commit,
        on: p.on,
        health,
    }
}

/// A run, reduced to what a screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastRun {
    pub ran_at: i64,
    pub passed: bool,
    pub refused: Option<String>,
    pub steps: Vec<RunStepLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStepLine {
    pub id: String,
    pub method: String,
    pub status: Option<u16>,
    pub duration_ms: u64,
    pub passed: bool,
    /// Why it failed, or what it captured — whichever there is to say.
    pub detail: String,
}

/// Everything the Morse screen and `dit morse check` read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MorseReport {
    pub specs: Vec<MorseSpecView>,
    pub scenarios: Vec<MorseScenarioView>,
}

impl MorseReport {
    /// True when nothing is broken or unreadable — what a check command
    /// exits on. Stale is not a failure: it is a fact about the world.
    pub fn is_clean(&self) -> bool {
        !self.scenarios.iter().any(|s| {
            matches!(
                s.health,
                ScenarioHealth::Broken { .. } | ScenarioHealth::Unreadable { .. }
            )
        }) && self.specs.iter().all(|s| s.problem.is_none())
    }
}

/// The repository a spec lives in. Mode C and a vendored document are here;
/// Mode A points at a linked repo, read through a ref exactly as §5 reads
/// code — never merged and never checked out.
pub(crate) enum SpecRepo<'a> {
    Here(&'a Repo),
    Linked(Repo),
}

impl SpecRepo<'_> {
    pub(crate) fn get(&self) -> &Repo {
        match self {
            SpecRepo::Here(repo) => repo,
            SpecRepo::Linked(repo) => repo,
        }
    }
}

impl Dit {
    /// The catalogue and every scenario judged against it. A pure index
    /// read: everything it reports was worked out at reindex.
    pub fn morse_report(&self) -> Result<MorseReport, DitError> {
        let mut specs = Vec::new();
        for spec in self.index.morse_specs()? {
            specs.push(MorseSpecView {
                operations: self.index.morse_operations(&spec.spec_id)?,
                id: spec.spec_id,
                repo: spec.repo,
                path: spec.path,
                title: spec.title,
                version: spec.version,
                head: spec.head,
                problem: spec.problem,
                servers: spec.servers,
            });
        }

        let mut proofs_by: std::collections::HashMap<String, Vec<ProofView>> =
            std::collections::HashMap::new();
        for p in self.index.morse_proofs()? {
            proofs_by
                .entry(p.scenario.clone())
                .or_default()
                .push(proof_view(p));
        }
        let mut scenarios = Vec::new();
        for stored in self.index.morse_scenarios()? {
            let proofs = proofs_by.remove(&stored.scenario).unwrap_or_default();
            let last_run = self.index.morse_run(&stored.scenario)?;
            let parsed = dit_parse::parse_morse_scenario(&stored.body).ok();
            let health = if let Some(detail) = &stored.problem {
                ScenarioHealth::Unreadable {
                    detail: detail.clone(),
                }
            } else if let Some(broken) = &stored.broken {
                ScenarioHealth::Broken {
                    reasons: broken.lines().map(str::to_owned).collect(),
                }
            } else {
                match stored.stale_by {
                    Some(0) | None => ScenarioHealth::Fresh,
                    Some(commits) => ScenarioHealth::Stale { commits },
                }
            };
            scenarios.push(MorseScenarioView {
                scenario: stored.scenario,
                path: stored.path,
                line: stored.line,
                spec_id: stored.spec_id,
                pin: stored.pin,
                env: stored.env,
                steps: parsed
                    .as_ref()
                    .map(|s| s.steps.iter().map(|st| st.id.clone()).collect())
                    .unwrap_or_default(),
                requires: parsed.map(|s| s.requires).unwrap_or_default(),
                health,
                last_run: last_run.map(|row| LastRun {
                    ran_at: row.ran_at,
                    passed: row.passed,
                    refused: row.refused,
                    steps: row.steps.lines().filter_map(parse_run_line).collect(),
                }),
                proofs,
            });
        }
        Ok(MorseReport { specs, scenarios })
    }

    /// Committed files that look like OpenAPI documents and are not
    /// registered yet — what the "Register a spec" form offers, so nobody
    /// types a path. Read from HEAD; vendored trees are skipped.
    pub fn morse_spec_candidates(&self) -> Result<Vec<String>, DitError> {
        const SKIP: &[&str] = &[
            "node_modules/",
            "vendor/",
            "target/",
            "dist/",
            "build/",
            ".dit/",
            ".git/",
        ];
        let registered: Vec<&str> = self
            .config
            .specs
            .iter()
            .filter(|e| e.repo.is_none())
            .map(|e| e.path.as_str())
            .collect();
        let files: Vec<(String, String)> = self
            .repo
            .ls_tree(".")?
            .into_iter()
            .filter(|(path, _)| {
                let lower = path.to_ascii_lowercase();
                (lower.ends_with(".yaml") || lower.ends_with(".yml") || lower.ends_with(".json"))
                    && !SKIP
                        .iter()
                        .any(|skip| lower.starts_with(skip) || lower.contains(&format!("/{skip}")))
                    && !lower.ends_with("package-lock.json")
                    && !registered.contains(&path.as_str())
            })
            .take(2000)
            .collect();
        let shas: Vec<String> = files.iter().map(|(_, sha)| sha.clone()).collect();
        let texts = self.repo.read_blobs(&shas)?;
        let mut found = Vec::new();
        for ((path, _), text) in files.into_iter().zip(texts) {
            let Some(text) = text else { continue };
            let head: String = text.chars().take(4000).collect();
            // YAML says it at the start of a line; JSON, often all on one
            // line, says it as a key anywhere in the opening.
            let declares = if path.to_ascii_lowercase().ends_with(".json") {
                head.contains("\"openapi\"") || head.contains("\"swagger\"")
            } else {
                head.lines().any(|line| {
                    let t = line.trim_start().trim_start_matches(['"', '\'']);
                    t.starts_with("openapi:")
                        || t.starts_with("swagger:")
                        || t.starts_with("openapi\"")
                        || t.starts_with("swagger\"")
                })
            };
            if declares {
                found.push(path);
            }
            if found.len() >= 100 {
                break;
            }
        }
        Ok(found)
    }

    /// Register an OpenAPI document as a spec (ADR 0027): the form's twin of
    /// adding a `specs:` entry by hand. The file must be committed and must
    /// read as OpenAPI; one commit, and the catalogue is rebuilt at once.
    pub fn morse_register_spec(
        &mut self,
        id: &str,
        path: &str,
        repo: Option<&str>,
        author: &str,
    ) -> Result<(), DitError> {
        let mut chars = id.chars();
        let id_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !id_ok {
            return Err(DitError::Refuse(format!(
                "`{id}` is not a spec id — a lowercase word, like `billing`; a step calls `<id>/<operationId>`"
            )));
        }
        if self.config.specs.iter().any(|e| e.id == id) {
            return Err(DitError::Refuse(format!(
                "a spec called `{id}` is already registered"
            )));
        }
        let path = path.trim();
        if path.contains("://") || dit_model::morse_file_path_problem(path).is_some() {
            return Err(DitError::Refuse(format!(
                "`{path}` must be a path in the repository — a spec is read from git, never fetched from an address"
            )));
        }
        let entry = SpecEntry {
            id: id.to_owned(),
            repo: repo.map(str::to_owned).filter(|r| !r.trim().is_empty()),
            path: path.to_owned(),
        };
        let spec_repo = self.spec_repo(&entry).map_err(DitError::Refuse)?;
        let text = spec_repo
            .get()
            .show_text(&format!("HEAD:{path}"))
            .ok_or_else(|| {
                DitError::Refuse(format!(
                    "`{path}` is not in the repository at HEAD — commit it first"
                ))
            })?;
        dit_parse::parse_openapi(&text)
            .map_err(|e| DitError::Refuse(format!("`{path}` is not an OpenAPI document: {e}")))?;
        self.write_config_commit(
            &format!("dit morse: register spec {id}"),
            author,
            |config| {
                config.specs.push(entry);
            },
        )?;
        self.refresh_morse_specs()?;
        self.judge_morse_scenarios()?;
        Ok(())
    }

    /// Take a spec off the list — unless a scenario stands on it.
    pub fn morse_unregister_spec(&mut self, id: &str, author: &str) -> Result<(), DitError> {
        if !self.config.specs.iter().any(|e| e.id == id) {
            return Err(DitError::Missing(format!("spec `{id}`")));
        }
        let using: Vec<String> = self
            .index
            .morse_scenarios()?
            .into_iter()
            .filter(|s| dit_parse::parse_morse_scenario(&s.body).is_ok_and(|p| p.spec.id == id))
            .map(|s| s.scenario)
            .collect();
        if !using.is_empty() {
            return Err(DitError::Refuse(format!(
                "`{id}` cannot be unregistered: scenario{} {} stand{} on it",
                if using.len() == 1 { "" } else { "s" },
                using
                    .iter()
                    .map(|u| format!("`{u}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
                if using.len() == 1 { "s" } else { "" }
            )));
        }
        self.write_config_commit(
            &format!("dit morse: unregister spec {id}"),
            author,
            |config| config.specs.retain(|e| e.id != id),
        )?;
        self.refresh_morse_specs()?;
        self.judge_morse_scenarios()?;
        Ok(())
    }

    /// Change `.dit/config.yaml` and commit only that file, under the
    /// single-writer lock. The change is made to the file as it is now:
    /// another process may have changed it since this one read it.
    pub(crate) fn write_config_commit(
        &mut self,
        message: &str,
        author: &str,
        change: impl FnOnce(&mut dit_model::Config),
    ) -> Result<(), DitError> {
        let holder = if author.is_empty() { "dit" } else { author };
        let _lock = self.lock_for_writing(holder)?;
        let file = self.store.layout().config_yaml();
        let mut config = match std::fs::read_to_string(&file) {
            Ok(text) => dit_parse::parse_config(&text).map_err(|e| {
                DitError::Refuse(format!(
                    "nothing was saved: .dit/config.yaml cannot be read ({e}) — fix it first"
                ))
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.config.clone(),
            Err(e) => return Err(e.into()),
        };
        change(&mut config);
        let rel = crate::rel_to_root(self.repo.root(), &file);
        let text = dit_parse::write_config(&config);
        self.write_and_commit(author, message, &[(rel, text)])?;
        self.config = config;
        Ok(())
    }

    /// Rebuild the catalogue from every registered spec. Called at reindex,
    /// before the fences are read, because a scenario is judged against it.
    pub(crate) fn refresh_morse_specs(&mut self) -> Result<(), DitError> {
        self.index.clear_morse_specs()?;
        let entries = self.config.specs.clone();
        for entry in &entries {
            let (stored, operations) = self.read_spec(entry);
            self.index.replace_morse_spec(&stored, &operations)?;
        }
        Ok(())
    }

    /// Read one registered document into a catalogue row. Every failure is
    /// reported rather than raised: one unreadable spec must not cost a
    /// workspace its reindex.
    fn read_spec(&self, entry: &SpecEntry) -> (StoredMorseSpec, Vec<dit_model::SpecOperation>) {
        let mut stored = StoredMorseSpec {
            spec_id: entry.id.clone(),
            repo: entry.repo.clone(),
            path: entry.path.clone(),
            head: None,
            title: None,
            version: None,
            problem: None,
            servers: Vec::new(),
        };
        let repo = match self.spec_repo(entry) {
            Ok(repo) => repo,
            Err(detail) => {
                stored.problem = Some(detail);
                return (stored, Vec::new());
            }
        };
        stored.head = repo.get().head().ok();
        let Some(text) = repo.get().show_text(&format!("HEAD:{}", entry.path)) else {
            stored.problem = Some(format!(
                "`{}` is not in {} at HEAD",
                entry.path,
                entry
                    .repo
                    .as_deref()
                    .map_or_else(|| "this workspace".to_owned(), |r| format!("repo `{r}`"))
            ));
            return (stored, Vec::new());
        };
        match dit_parse::parse_openapi(&text) {
            Ok(spec) => {
                stored.title = spec.title;
                stored.version = spec.version;
                stored.servers = spec.servers;
                (stored, spec.operations)
            }
            Err(err) => {
                stored.problem = Some(err.to_string());
                (stored, Vec::new())
            }
        }
    }

    /// Which repository holds a spec. A linked repo has to be available as a
    /// local checkout: DIT will not fetch one to answer a read, and Morse 1
    /// sends nothing at all.
    fn spec_repo(&self, entry: &SpecEntry) -> Result<SpecRepo<'_>, String> {
        self.repo_for(entry.repo.as_deref())
    }

    /// The repository a registry entry names: this workspace when `None`, a
    /// `repos:` entry otherwise — opened only when it is a local checkout,
    /// and read through git, never checked out.
    pub(crate) fn repo_for(&self, name: Option<&str>) -> Result<SpecRepo<'_>, String> {
        let Some(name) = name else {
            return Ok(SpecRepo::Here(&self.repo));
        };
        if self.confined {
            return Err(format!("`repo: {name}`: {}", crate::code::CONFINED_LINKED));
        }
        let Some(link) = self.config.repos.iter().find(|r| r.name == name) else {
            return Err(format!(
                "`repo: {name}` is not one of the linked repos — add it under `repos:` first"
            ));
        };
        let path = Path::new(&link.remote);
        if !path.is_dir() {
            return Err(format!(
                "the linked repo `{name}` is not a local checkout ({}), so its spec cannot be read here",
                link.remote
            ));
        }
        Repo::open(path)
            .map(SpecRepo::Linked)
            .map_err(|e| format!("the linked repo `{name}` could not be opened: {e}"))
    }

    /// Read one document's `dit-morse` fences into the index. Returns how
    /// many were passed over: a fence too broken to even name its scenario
    /// has nowhere to report itself, and a second fence for a scenario
    /// another document already holds is a warning, not a merge.
    pub(crate) fn absorb_morse_fences(
        &mut self,
        path: &str,
        text: &str,
    ) -> Result<usize, DitError> {
        let mut skipped = 0;
        for fence in dit_parse::morse_fences(text) {
            let parsed = dit_parse::parse_morse_scenario(&fence.body);
            let stored = match &parsed {
                Ok(scenario) => StoredMorseScenario {
                    scenario: scenario.scenario.clone(),
                    path: path.to_owned(),
                    line: fence.line,
                    spec_id: scenario.spec.id.clone(),
                    pin: scenario.spec.commit.clone(),
                    env: scenario.env.clone(),
                    body: fence.body.clone(),
                    problem: None,
                    stale_by: None,
                    broken: None,
                },
                Err(err) => {
                    let Some(name) = dit_parse::scenario_in_fence(&fence.body) else {
                        skipped += 1;
                        continue;
                    };
                    StoredMorseScenario {
                        scenario: name,
                        path: path.to_owned(),
                        line: fence.line,
                        spec_id: String::new(),
                        pin: String::new(),
                        env: None,
                        body: fence.body.clone(),
                        problem: Some(err.to_string()),
                        stale_by: None,
                        broken: None,
                    }
                }
            };
            if !self.index.upsert_morse_scenario(&stored)? {
                skipped += 1;
            }
        }
        Ok(skipped)
    }

    /// Judge every stored scenario against the catalogue and the history of
    /// the repo holding its spec, and record the verdict. Runs at the end of
    /// reindex, once both halves exist.
    pub(crate) fn judge_morse_scenarios(&mut self) -> Result<(), DitError> {
        let stored = self.index.morse_scenarios()?;
        let entries = self.config.specs.clone();
        for row in stored {
            if row.problem.is_some() {
                continue; // the fence never parsed; there is nothing to judge
            }
            let Ok(scenario) = dit_parse::parse_morse_scenario(&row.body) else {
                continue;
            };
            let entry = entries.iter().find(|e| e.id == scenario.spec.id);
            let mut reasons = self.unresolved_operations(&scenario)?;
            reasons.extend(unbound_reasons(&scenario));

            let mut stale_by = None;
            // Each proof is judged like the pin: how far the spec has moved
            // since the commit it was proven against (ADR 0024).
            let mut proofs: Vec<StoredMorseProof> = scenario
                .proven
                .iter()
                .map(|p| StoredMorseProof {
                    scenario: row.scenario.clone(),
                    env: p.env.clone(),
                    commit: p.commit.clone(),
                    on: p.on.clone(),
                    stale_by: None,
                    broken: None,
                })
                .collect();
            match entry {
                None => reasons.push(format!(
                    "`spec: {}` is not registered — add it under `specs:` in .dit/config.yaml",
                    scenario.spec.id
                )),
                Some(entry) => match self.spec_repo(entry) {
                    Err(detail) => reasons.push(detail),
                    Ok(repo) => {
                        let repo = repo.get();
                        if !repo.has_commit(&scenario.spec.commit) {
                            reasons.push(format!(
                                "the pinned commit `{}` is not in the repo holding `{}` — \
                                 the pin names a history this spec does not have",
                                scenario.spec.commit, scenario.spec.id
                            ));
                        } else {
                            stale_by = repo
                                .commits_touching_since(&scenario.spec.commit, &entry.path)
                                .ok();
                        }
                        for proof in &mut proofs {
                            if repo.has_commit(&proof.commit) {
                                proof.stale_by =
                                    repo.commits_touching_since(&proof.commit, &entry.path).ok();
                            } else {
                                proof.broken = Some(format!(
                                    "proven against `{}`, which is not in the repo holding `{}`",
                                    proof.commit, scenario.spec.id
                                ));
                            }
                        }
                    }
                },
            }
            self.index
                .set_morse_health(&row.scenario, stale_by, &reasons)?;
            self.index.replace_morse_proofs(&row.scenario, &proofs)?;
        }
        Ok(())
    }

    /// Steps naming an operation the catalogue does not have. The catalogue
    /// is the spec at HEAD, so this is "the API no longer offers this".
    fn unresolved_operations(&self, scenario: &MorseScenario) -> Result<Vec<String>, DitError> {
        let mut reasons = Vec::new();
        for step in &scenario.steps {
            // An inline request is the fence's own statement about an
            // endpoint no document describes, so there is no catalogue to
            // check it against — the parser has already refused the shapes
            // that would be wrong.
            let Some(op) = step.operation.as_operation() else {
                if let StepTarget::Inline(id) = &step.operation {
                    if let Some(request) = scenario.requests.iter().find(|r| &r.id == id) {
                        reasons.extend(unfilled_params(&step.id, &request.path, &step.params));
                    }
                }
                continue;
            };
            let known = self.index.morse_operations(&op.spec)?;
            let Some(found) = known.iter().find(|k| k.operation_id == op.operation) else {
                reasons.push(format!(
                    "step `{}` calls `{}`, which the spec no longer describes",
                    step.id,
                    op.qualified()
                ));
                continue;
            };
            reasons.extend(unfilled_params(&step.id, &found.path, &step.params));
        }
        Ok(reasons)
    }
}

/// Path parameters the step leaves without a value. Sending the literal
/// `{id}` to a server is a request nobody wrote (ADR 0023).
fn unfilled_params(
    step: &str,
    path: &str,
    params: &[(String, dit_model::MorseValue)],
) -> Vec<String> {
    dit_model::path_params(path)
        .into_iter()
        .filter(|name| !params.iter().any(|(key, _)| key == name))
        .map(|name| {
            format!(
                "step `{step}` calls `{path}` and gives path parameter `{name}` no value — add \
                 `params: {{ {name}: ... }}`"
            )
        })
        .collect()
}

/// Variables a scenario reads that nothing provides. Pure — the analysis
/// lives in `dit-model`; this only phrases it.
fn unbound_reasons(scenario: &MorseScenario) -> Vec<String> {
    scenario
        .unbound_variables()
        .into_iter()
        .map(|u| {
            if u.captured_later {
                format!(
                    "step `{}` reads `{{{{{}}}}}`, which a later step captures — the chain is \
                     in the wrong order",
                    u.step, u.name
                )
            } else {
                format!(
                    "step `{}` reads `{{{{{}}}}}`, which no step captures and `requires:` \
                     does not list",
                    u.step, u.name
                )
            }
        })
        .collect()
}
