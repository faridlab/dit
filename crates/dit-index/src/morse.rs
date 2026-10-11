//! Morse (§20): the spec catalogue derived from OpenAPI documents, the
//! scenarios found in fences with their judged health, recorded runs and
//! proofs. Everything here is computed at reindex or run time (I2, I5).

use rusqlite::{params, OptionalExtension, TransactionBehavior};

use crate::{flag, lines, split_lines, Index, IndexError};

/// One Morse scenario as the index holds it: the fence's own bytes, where
/// they were found, and why they could not be used if they could not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMorseScenario {
    pub scenario: String,
    pub path: String,
    pub line: usize,
    /// Empty when the fence did not parse far enough to state them.
    pub spec_id: String,
    pub pin: String,
    pub env: Option<String>,
    pub body: String,
    /// Why the fence itself could not be read. Distinct from the two below:
    /// this one means DIT never got as far as a scenario.
    pub problem: Option<String>,
    /// How many commits have touched the spec since the pin. Computed at
    /// reindex and stored here rather than answered from git on the read
    /// path, so reads still come only from the index (I2).
    pub stale_by: Option<usize>,
    /// Why the scenario cannot be run as written — one reason per line.
    pub broken: Option<String>,
}

/// One registered spec as last read (§20.2). `head` is the commit of the
/// repo holding it at the time the catalogue was built — in Mode A that is
/// the linked code repo, not this workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMorseSpec {
    pub spec_id: String,
    pub repo: Option<String>,
    pub path: String,
    pub head: Option<String>,
    pub title: Option<String>,
    pub version: Option<String>,
    pub problem: Option<String>,
    /// The document's `servers:`, so the screen can say where a request
    /// would go — or that a relative `/` names no host at all.
    pub servers: Vec<dit_model::SpecServer>,
}

/// The last run of one scenario, as the index holds it. Derived and
/// disposable: it is a fact about one machine at one moment, never about the
/// project, and it is gone at the next reindex (§20.7). Response bodies are
/// deliberately absent — the likeliest place in the product for a real token
/// to appear is a response, and an index file is still a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMorseRun {
    pub scenario: String,
    /// Seconds since the epoch, from the caller's clock.
    pub ran_at: i64,
    pub passed: bool,
    /// Set when the run never started because the host is not allowed.
    pub refused: Option<String>,
    /// One line per step: `id\tmethod\tstatus\tms\tok|fail\tdetail`.
    pub steps: String,
}

/// A scenario's proof in one environment, as judged at reindex (ADR 0024).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMorseProof {
    pub scenario: String,
    pub env: String,
    /// The spec commit the run was green against.
    pub commit: String,
    /// The day it was proven, as written in the fence.
    pub on: String,
    /// Commits touching the spec since `commit`; `None` when that could not
    /// be judged (the spec's repo unreadable, or `commit` not in it).
    pub stale_by: Option<usize>,
    pub broken: Option<String>,
}

impl Index {
    /// Replace one spec's catalogue: the spec row and every operation it
    /// describes. Called once per spec per reindex, so the catalogue can
    /// only ever say what the document at `head` says.
    pub fn replace_morse_spec(
        &mut self,
        spec: &StoredMorseSpec,
        operations: &[dit_model::SpecOperation],
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM morse_operations WHERE spec_id = ?1",
            params![spec.spec_id],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO morse_specs \
             (spec_id, repo, path, head, title, version, problem, servers) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                spec.spec_id,
                spec.repo,
                spec.path,
                spec.head,
                spec.title,
                spec.version,
                spec.problem,
                lines(
                    spec.servers
                        .iter()
                        .map(|s| vec![s.url.clone(), s.description.clone().unwrap_or_default()])
                )
            ],
        )?;
        for op in operations {
            tx.execute(
                "INSERT OR REPLACE INTO morse_operations \
                 (spec_id, operation_id, method, path, summary, tag, params, body, responses) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    spec.spec_id,
                    op.operation_id,
                    op.method,
                    op.path,
                    op.summary,
                    op.tag,
                    lines(op.params.iter().map(|p| vec![
                        p.name.clone(),
                        p.location.clone(),
                        flag(p.required)
                    ])),
                    lines(op.body.iter().map(|f| vec![
                        f.name.clone(),
                        f.kind.clone(),
                        flag(f.required)
                    ])),
                    op.responses.join("\n"),
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Forget every spec and its operations, ahead of a rebuild.
    pub fn clear_morse_specs(&mut self) -> Result<(), IndexError> {
        self.conn.execute("DELETE FROM morse_operations", [])?;
        self.conn.execute("DELETE FROM morse_specs", [])?;
        Ok(())
    }

    /// Every registered spec, by id.
    pub fn morse_specs(&self) -> Result<Vec<StoredMorseSpec>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT spec_id, repo, path, head, title, version, problem, servers \
             FROM morse_specs ORDER BY spec_id",
        )?;
        let rows = stmt.query_map([], |r| {
            let servers: String = r.get(7)?;
            Ok(StoredMorseSpec {
                spec_id: r.get(0)?,
                repo: r.get(1)?,
                path: r.get(2)?,
                head: r.get(3)?,
                title: r.get(4)?,
                version: r.get(5)?,
                problem: r.get(6)?,
                servers: split_lines(&servers)
                    .into_iter()
                    .map(|mut f| dit_model::SpecServer {
                        description: f.pop().filter(|d| !d.is_empty()),
                        url: f.pop().unwrap_or_default(),
                    })
                    .collect(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(IndexError::from)
    }

    /// One spec's operations, in the order a person reads them: by path,
    /// then by method.
    pub fn morse_operations(
        &self,
        spec_id: &str,
    ) -> Result<Vec<dit_model::SpecOperation>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT operation_id, method, path, summary, tag, params, body, responses \
             FROM morse_operations WHERE spec_id = ?1 ORDER BY path, method",
        )?;
        let rows = stmt.query_map(params![spec_id], |r| {
            let params: String = r.get(5)?;
            let body: String = r.get(6)?;
            let responses: String = r.get(7)?;
            Ok(dit_model::SpecOperation {
                operation_id: r.get(0)?,
                method: r.get(1)?,
                path: r.get(2)?,
                summary: r.get(3)?,
                tag: r.get(4)?,
                params: split_lines(&params)
                    .into_iter()
                    .filter_map(|f| match f.as_slice() {
                        [name, location, required] => Some(dit_model::SpecParam {
                            name: name.clone(),
                            location: location.clone(),
                            required: required == "1",
                        }),
                        _ => None,
                    })
                    .collect(),
                body: split_lines(&body)
                    .into_iter()
                    .filter_map(|f| match f.as_slice() {
                        [name, kind, required] => Some(dit_model::SpecField {
                            name: name.clone(),
                            kind: kind.clone(),
                            required: required == "1",
                        }),
                        _ => None,
                    })
                    .collect(),
                responses: responses
                    .lines()
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect(),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(IndexError::from)
    }

    /// Record one scenario, or the reason its fence could not be read. The
    /// first fence for a scenario wins, exactly as for flow shapes.
    pub fn upsert_morse_scenario(
        &mut self,
        scenario: &StoredMorseScenario,
    ) -> Result<bool, IndexError> {
        let taken: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM morse_scenarios WHERE scenario = ?1",
                params![scenario.scenario],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(taken) = taken {
            if taken != scenario.path {
                return Ok(false);
            }
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO morse_scenarios \
             (scenario, path, line, spec_id, pin, env, body, problem, stale_by, broken) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                scenario.scenario,
                scenario.path,
                scenario.line as i64,
                scenario.spec_id,
                scenario.pin,
                scenario.env,
                scenario.body,
                scenario.problem,
                scenario.stale_by.map(|n| n as i64),
                scenario.broken
            ],
        )?;
        Ok(true)
    }

    /// Record what the health pass worked out for one scenario. Separate
    /// from the upsert because the fence is read before the catalogue it is
    /// judged against exists.
    pub fn set_morse_health(
        &mut self,
        scenario: &str,
        stale_by: Option<usize>,
        broken: &[String],
    ) -> Result<(), IndexError> {
        let joined = (!broken.is_empty()).then(|| broken.join("\n"));
        self.conn.execute(
            "UPDATE morse_scenarios SET stale_by = ?2, broken = ?3 WHERE scenario = ?1",
            params![scenario, stale_by.map(|n| n as i64), joined],
        )?;
        Ok(())
    }

    /// Record what a run did. One row per scenario: a scenario's history is
    /// its git history, and keeping every run would be keeping a log of one
    /// machine's afternoons.
    pub fn record_morse_run(&mut self, run: &StoredMorseRun) -> Result<(), IndexError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO morse_runs (scenario, ran_at, passed, refused, steps) \
             VALUES (?1,?2,?3,?4,?5)",
            params![
                run.scenario,
                run.ran_at,
                i64::from(run.passed),
                run.refused,
                run.steps
            ],
        )?;
        Ok(())
    }

    /// Every kept run, newest first — what the History list shows.
    pub fn morse_runs_all(&self) -> Result<Vec<StoredMorseRun>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT scenario, ran_at, passed, refused, steps FROM morse_runs \
             ORDER BY ran_at DESC, scenario",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredMorseRun {
                scenario: r.get(0)?,
                ran_at: r.get(1)?,
                passed: r.get::<_, i64>(2)? != 0,
                refused: r.get(3)?,
                steps: r.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(IndexError::from)
    }

    pub fn morse_run(&self, scenario: &str) -> Result<Option<StoredMorseRun>, IndexError> {
        Ok(self
            .conn
            .query_row(
                "SELECT scenario, ran_at, passed, refused, steps FROM morse_runs WHERE scenario = ?1",
                params![scenario],
                |r| {
                    Ok(StoredMorseRun {
                        scenario: r.get(0)?,
                        ran_at: r.get(1)?,
                        passed: r.get::<_, i64>(2)? != 0,
                        refused: r.get(3)?,
                        steps: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn clear_morse_runs(&mut self) -> Result<(), IndexError> {
        self.conn.execute("DELETE FROM morse_runs", [])?;
        Ok(())
    }

    pub fn clear_morse_scenarios(&mut self) -> Result<(), IndexError> {
        self.conn.execute("DELETE FROM morse_proofs", [])?;
        self.conn.execute("DELETE FROM morse_scenarios", [])?;
        Ok(())
    }

    /// Forget the scenarios one document declared — what editing or deleting
    /// it means, before its current fences are re-read.
    pub fn clear_morse_scenarios_at(&mut self, path: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "DELETE FROM morse_proofs WHERE scenario IN \
             (SELECT scenario FROM morse_scenarios WHERE path = ?1)",
            params![path],
        )?;
        self.conn
            .execute("DELETE FROM morse_scenarios WHERE path = ?1", params![path])?;
        Ok(())
    }

    /// Every scenario, by name.
    pub fn morse_scenarios(&self) -> Result<Vec<StoredMorseScenario>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT scenario, path, line, spec_id, pin, env, body, problem, stale_by, broken \
             FROM morse_scenarios ORDER BY scenario",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredMorseScenario {
                scenario: r.get(0)?,
                path: r.get(1)?,
                line: r.get::<_, i64>(2)? as usize,
                spec_id: r.get(3)?,
                pin: r.get(4)?,
                env: r.get(5)?,
                body: r.get(6)?,
                problem: r.get(7)?,
                stale_by: r.get::<_, Option<i64>>(8)?.map(|n| n as usize),
                broken: r.get(9)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(IndexError::from)
    }

    /// Set one scenario's proofs, replacing whatever was judged before.
    pub fn replace_morse_proofs(
        &mut self,
        scenario: &str,
        proofs: &[StoredMorseProof],
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM morse_proofs WHERE scenario = ?1",
            params![scenario],
        )?;
        for p in proofs {
            tx.execute(
                "INSERT OR REPLACE INTO morse_proofs \
                 (scenario, env, pin, proven_on, stale_by, broken) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    scenario,
                    p.env,
                    p.commit,
                    p.on,
                    p.stale_by.map(|n| n as i64),
                    p.broken
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every proof, by scenario then environment.
    pub fn morse_proofs(&self) -> Result<Vec<StoredMorseProof>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT scenario, env, pin, proven_on, stale_by, broken \
             FROM morse_proofs ORDER BY scenario, env",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredMorseProof {
                scenario: r.get(0)?,
                env: r.get(1)?,
                commit: r.get(2)?,
                on: r.get(3)?,
                stale_by: r.get::<_, Option<i64>>(4)?.map(|n| n as usize),
                broken: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
