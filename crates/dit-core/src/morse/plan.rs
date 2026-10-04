//! From a scenario to a run plan: the stored scenario, its spec, the
//! machine-local environment, and every step's target resolved — the
//! plan `dit-morse` is handed. Building it sends nothing (I11).

use std::collections::BTreeMap;

use dit_index::StoredMorseScenario;
use dit_model::{SpecEntry, StepTarget};
use dit_morse::{LocalConfig, PlannedStep, RunPlan};

use super::MORSE_FILE_MAX_BYTES;
use crate::{Dit, DitError};

impl Dit {
    pub(super) fn stored_scenario(&self, scenario: &str) -> Result<StoredMorseScenario, DitError> {
        self.index
            .morse_scenarios()?
            .into_iter()
            .find(|s| s.scenario == scenario)
            .ok_or_else(|| DitError::Missing(format!("scenario `{scenario}`")))
    }

    pub(super) fn spec_entry(&self, id: &str) -> Result<SpecEntry, DitError> {
        self.config
            .specs
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| {
                DitError::Refuse(format!(
                    "`spec: {id}` is not registered — add it under `specs:` in .dit/config.yaml"
                ))
            })
    }

    /// This machine's environments and allowed hosts, with the two CI
    /// environment variables folded in. Read from the gitignored local file,
    /// never from anything that travels with the repository.
    pub(super) fn morse_local(&self, env_name: &str) -> Result<LocalConfig, DitError> {
        let path = self.repo.root().join(crate::MORSE_LOCAL_PATH);
        let mut local = match std::fs::read_to_string(&path) {
            Ok(text) => LocalConfig::parse(&text)
                .map_err(|e| DitError::Refuse(format!("{}: {e}", crate::MORSE_LOCAL_PATH)))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LocalConfig::default(),
            Err(e) => return Err(e.into()),
        };
        local.overlay(
            env_name,
            std::env::var(dit_morse::ALLOW_HOSTS_VAR).ok().as_deref(),
            std::env::var(dit_morse::VARS_VAR).ok().as_deref(),
        );
        Ok(local)
    }

    /// Turn a stored scenario into something that can be sent: every step
    /// resolved against the spec at HEAD, the base URL taken from the API's
    /// own `servers:` entry, and the values from this machine.
    pub(super) fn plan(&self, scenario: &str, env: Option<&str>) -> Result<RunPlan, DitError> {
        let stored = self.stored_scenario(scenario)?;
        if let Some(problem) = &stored.problem {
            return Err(DitError::Refuse(format!(
                "scenario `{scenario}` does not parse ({}:{}): {problem}",
                stored.path, stored.line
            )));
        }
        let parsed = dit_parse::parse_morse_scenario(&stored.body)
            .map_err(|e| DitError::Refuse(format!("scenario `{scenario}`: {e}")))?;
        let env_name = env.or(parsed.env.as_deref());
        let (spec, base_url, vars) = self.target(&parsed.spec.id, env_name)?;
        // Specs other than the scenario's own, each read once at HEAD.
        let mut others: std::collections::BTreeMap<String, (dit_model::OpenApiSpec, String)> =
            std::collections::BTreeMap::new();

        let mut steps = Vec::new();
        for step in &parsed.steps {
            let mut step_base = None;
            let (method, path) = match &step.operation {
                StepTarget::Inline(id) => {
                    let found = parsed
                        .requests
                        .iter()
                        .find(|r| &r.id == id)
                        .ok_or_else(|| {
                            DitError::Refuse(format!("step `{}` names no request", step.id))
                        })?;
                    (found.method.clone(), found.path.clone())
                }
                StepTarget::Operation(op) => {
                    let step_spec = if op.spec == parsed.spec.id {
                        &spec
                    } else {
                        if !others.contains_key(&op.spec) {
                            let (other, other_base, _) = self.target(&op.spec, env_name)?;
                            others.insert(op.spec.clone(), (other, other_base));
                        }
                        let (other, other_base) = &others[&op.spec];
                        step_base = Some(other_base.clone());
                        other
                    };
                    let found = step_spec.operation(&op.operation).ok_or_else(|| {
                        DitError::Refuse(format!(
                            "step `{}` calls `{}`, which the spec no longer describes",
                            step.id,
                            op.qualified()
                        ))
                    })?;
                    (found.method.clone(), found.path.clone())
                }
            };
            steps.push(PlannedStep {
                id: step.id.clone(),
                base_url: step_base,
                method,
                path,
                params: step.params.clone(),
                headers: step.headers.clone(),
                query: step.query.clone(),
                body: step.body.clone(),
                expect: step.expect.clone(),
                capture: step.capture.clone(),
            });
        }

        Ok(RunPlan {
            scenario: parsed.scenario.clone(),
            base_url,
            files: self.files_sent_by(&steps)?,
            vars,
            steps,
        })
    }

    /// Where a spec's requests go and what this machine supplies for them:
    /// the document at HEAD, the base URL from the environment's override or
    /// the spec's own `servers:`, and the environment's values. Nothing here
    /// comes from a committed DIT file (§20.6), which is why a run and a
    /// single Send share it.
    pub(super) fn target(
        &self,
        spec_id: &str,
        env_name: Option<&str>,
    ) -> Result<(dit_model::OpenApiSpec, String, dit_morse::template::Vars), DitError> {
        let entry = self.spec_entry(spec_id)?;
        let repo = self.spec_repo(&entry).map_err(DitError::Refuse)?;
        let text = repo
            .get()
            .show_text(&format!("HEAD:{}", entry.path))
            .ok_or_else(|| {
                DitError::Refuse(format!("`{}` is not in its repo at HEAD", entry.path))
            })?;
        let spec = dit_parse::parse_openapi(&text)
            .map_err(|e| DitError::Refuse(format!("{}: {e}", entry.path)))?;

        let local = self.morse_local(env_name.unwrap_or("default"))?;
        let local_env = env_name.and_then(|name| local.envs.get(name));
        let base_url = local_env
            .and_then(|e| e.server.clone())
            .or_else(|| spec.server_for(env_name).map(|s| s.url.clone()))
            .ok_or_else(|| {
                DitError::Refuse(format!(
                    "nothing says where `{spec_id}` lives — the spec has no `servers:` entry and \
                     no environment overrides it"
                ))
            })?;
        // A generated spec very often declares `servers: - url: /`, which says
        // "wherever this is deployed" and names no host at all. That is a
        // perfectly good document and an impossible instruction, so it is
        // worth its own sentence rather than failing later as a malformed URL.
        if !base_url.contains("://") {
            return Err(DitError::Refuse(format!(
                "the spec for `{}` says its server is `{base_url}`, which is relative — it names \
                 no host, so nothing can be sent. Give the `{}` environment a `server:` in \
                 {}, for example:\n\
                 \n  envs:\n    {}:\n      server: \"http://localhost:8080\"\n",
                spec_id,
                env_name.unwrap_or("default"),
                crate::MORSE_LOCAL_PATH,
                env_name.unwrap_or("default"),
            )));
        }
        let vars = local_env.map(|e| e.vars.clone()).unwrap_or_default();
        Ok((spec, base_url, vars))
    }

    /// The bytes of every file the steps' bodies send, read from the
    /// workspace's HEAD (ADR 0027). Never the working tree: an edit nobody
    /// committed is not what the scenario says, and a git-ignored file — the
    /// local secrets, a `.env` — is not in HEAD at all, so a fence arriving
    /// by pull request cannot name one and have it sent.
    pub(super) fn files_sent_by(
        &self,
        steps: &[PlannedStep],
    ) -> Result<BTreeMap<String, Vec<u8>>, DitError> {
        let mut files = BTreeMap::new();
        for step in steps {
            let Some(body) = &step.body else { continue };
            for path in body.files() {
                if files.contains_key(path) {
                    continue;
                }
                if let Some(problem) = dit_model::morse_file_path_problem(path) {
                    return Err(DitError::Refuse(format!(
                        "step `{}`, `{path}`: {problem}",
                        step.id
                    )));
                }
                let bytes = self.repo.blob_bytes(&format!("HEAD:{path}")).ok_or_else(|| {
                    DitError::Refuse(format!(
                        "step `{}` sends `{path}`, which is not in the repository at HEAD — a file part \
                         is read from the last commit, never from the working tree, so commit it first",
                        step.id
                    ))
                })?;
                if bytes.len() > MORSE_FILE_MAX_BYTES {
                    return Err(DitError::Refuse(format!(
                        "step `{}` sends `{path}`, which is {} bytes — a file part is at most 10 MB",
                        step.id,
                        bytes.len()
                    )));
                }
                files.insert(path.to_owned(), bytes);
            }
        }
        Ok(files)
    }
}
