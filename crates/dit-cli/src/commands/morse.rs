//! `dit morse`: API scenarios — read their health, run them, and import or edit them.

use std::process::ExitCode;

use dit_core::DitError;

use super::{me_for, open};
use crate::cli::{MorseCmd, MorseEnv, MorseImport};

pub(crate) fn morse(cmd: MorseCmd, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    match cmd {
        MorseCmd::Specs => specs(),
        MorseCmd::Operations { spec } => operations(spec),
        MorseCmd::Allow { host } => allow(host),
        MorseCmd::Import { what } => import(what, explicit),
        MorseCmd::Env { what } => env(what),
        MorseCmd::Run { scenario, env } => run(scenario, env),
        MorseCmd::Send {
            operation,
            env,
            params,
            query,
            headers,
            body,
            status,
        } => send(operation, env, params, query, headers, body, status),
        MorseCmd::Sync { scenario, env } => sync(scenario, env, explicit),
        MorseCmd::Check => check(),
    }
}

fn specs() -> Result<ExitCode, DitError> {
    let dit = open()?;
    let report = dit.morse_report()?;
    if report.specs.is_empty() {
        println!(
            "no specs registered — add one under `specs:` in .dit/config.yaml, \
         e.g. `- {{ id: auth, path: api/openapi.yaml }}`"
        );
        return Ok(ExitCode::SUCCESS);
    }
    for spec in &report.specs {
        let where_ = spec
            .repo
            .as_deref()
            .map_or_else(|| spec.path.clone(), |r| format!("{r}:{}", spec.path));
        match &spec.problem {
            None => println!(
                "{:<12} {:>4} op(s)  {}  {}",
                spec.id,
                spec.operations.len(),
                spec.title.as_deref().unwrap_or("-"),
                where_
            ),
            Some(problem) => {
                println!("{:<12} unreadable  {where_}", spec.id);
                println!("             {problem}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn operations(spec: String) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let report = dit.morse_report()?;
    let Some(found) = report.specs.iter().find(|s| s.id == spec) else {
        eprintln!("no spec `{spec}` — `dit morse specs` lists the registered ones");
        return Ok(ExitCode::FAILURE);
    };
    if let Some(problem) = &found.problem {
        eprintln!("spec `{spec}` could not be read: {problem}");
        return Ok(ExitCode::FAILURE);
    }
    for op in &found.operations {
        println!(
            "{:<7} {:<32} {:<24} {}",
            op.method,
            op.path,
            op.operation_id,
            op.summary.as_deref().unwrap_or("")
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn allow(host: Option<String>) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let Some(host) = host else {
        let hosts = dit.morse_allowed_hosts()?;
        if hosts.is_empty() {
            println!(
                "no hosts allowed on this machine — nothing can be run until one is. \
             `dit morse allow <host>` adds it"
            );
        }
        for host in hosts {
            println!("{host}");
        }
        return Ok(ExitCode::SUCCESS);
    };
    if dit.morse_allow(&host)? {
        println!("{host} is now allowed on this machine, and nowhere else");
    } else {
        println!("{host} was already allowed");
    }
    Ok(ExitCode::SUCCESS)
}

fn import(what: MorseImport, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let me = me_for(&dit, explicit);
    let (source, doc, spec, dry_run) = match what {
        MorseImport::Curl {
            command,
            doc,
            scenario,
            spec,
            dry_run,
        } => (
            // The shell already split the words; quote each one
            // back so the importer reads the same words, not the
            // pieces of a header that held a space.
            dit_core::ImportSource::Curl {
                command: shell_join(&command),
                scenario,
            },
            doc,
            spec,
            dry_run,
        ),
        MorseImport::Postman {
            file,
            doc,
            spec,
            dry_run,
        } => (
            dit_core::ImportSource::Postman {
                json: std::fs::read_to_string(&file)?,
            },
            doc,
            spec,
            dry_run,
        ),
        MorseImport::PostmanEnv { file } => {
            let imported = dit.morse_import_env(&std::fs::read_to_string(&file)?)?;
            println!(
                "environment {} is on this machine, in {}",
                imported.name,
                dit_core::MORSE_LOCAL_PATH
            );
            for note in imported.notes {
                println!("  note: {note}");
            }
            return Ok(ExitCode::SUCCESS);
        }
    };
    let preview = dit.morse_import_preview(&source, spec.as_deref())?;
    for scenario in &preview.scenarios {
        println!(
            "{} ({}, {} step(s))",
            scenario.name,
            scenario.spec,
            scenario.steps.len()
        );
        for step in &scenario.steps {
            println!("  {}  {}", step.id, step.operation.qualified());
        }
        if !scenario.requires.is_empty() {
            println!("  requires {}", scenario.requires.join(", "));
        }
    }
    for note in &preview.notes {
        println!("note: {note}");
    }
    if dry_run {
        println!("\n--dry-run: nothing written");
        return Ok(ExitCode::SUCCESS);
    }
    let done = dit.morse_import(&source, spec.as_deref(), &doc, &me)?;
    println!(
        "\nwrote {} into {doc} as one commit",
        done.scenarios.join(", ")
    );
    Ok(ExitCode::SUCCESS)
}

fn env(what: MorseEnv) -> Result<ExitCode, DitError> {
    let dit = open()?;
    match what {
        MorseEnv::Set {
            name,
            server,
            vars,
            unset,
        } => {
            let mut set = Vec::new();
            for pair in vars {
                let (k, v) = pair
                    .split_once('=')
                    .ok_or_else(|| DitError::Refuse(format!("`{pair}` is not NAME=VALUE")))?;
                set.push((k.trim().to_owned(), Some(v.to_owned())));
            }
            set.extend(unset.into_iter().map(|k| (k, None)));
            let server = server.map(|s| Some(s).filter(|s| !s.trim().is_empty()));
            dit.morse_edit_env(&name, dit_core::EnvEdit::Upsert { server, set })?;
            println!("environment {name} saved in {}", dit_core::MORSE_LOCAL_PATH);
        }
        MorseEnv::Rm { name } => {
            dit.morse_edit_env(&name, dit_core::EnvEdit::Delete)?;
            println!("environment {name} removed");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run(scenario: String, env: Option<String>) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let outcome = dit.morse_run(&scenario, env.as_deref())?;
    print_run(&outcome);
    Ok(if outcome.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn send(
    operation: String,
    env: Option<String>,
    params: Vec<String>,
    query: Vec<String>,
    headers: Vec<String>,
    body: Option<String>,
    status: Option<u16>,
) -> Result<ExitCode, DitError> {
    let operation = dit_core::OperationRef::parse(&operation)
        .ok_or_else(|| DitError::Refuse(format!("`{operation}` is not `<spec>/<operationId>`")))?;
    let pairs = |items: &[String], sep: char| -> Result<Vec<_>, DitError> {
        items
            .iter()
            .map(|item| {
                let (k, v) = item
                    .split_once(sep)
                    .ok_or_else(|| DitError::Refuse(format!("`{item}` is not `name{sep}value`")))?;
                Ok((
                    k.trim().to_owned(),
                    dit_core::MorseValue::Str(v.trim().to_owned()),
                ))
            })
            .collect()
    };
    let draft = dit_core::SendDraft {
        target: dit_core::SendTarget::Operation(operation),
        params: pairs(&params, '=')?,
        query: pairs(&query, '=')?,
        headers: pairs(&headers, ':')?,
        body: body
            .as_deref()
            .map(dit_core::morse_value_from_json)
            .transpose()?
            .map(dit_core::RequestBody::Json),
        expect: dit_core::Expect {
            status,
            json: Vec::new(),
        },
        capture: Vec::new(),
    };
    let mut dit = open()?;
    let outcome = dit.morse_send(&draft, env.as_deref())?;
    print_run(&outcome);
    Ok(if outcome.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn sync(
    scenario: String,
    env: Option<String>,
    explicit: Option<&str>,
) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let me = me_for(&dit, explicit);
    let synced = dit.morse_sync(&scenario, env.as_deref(), &me)?;
    print_run(&synced.run);
    match &synced.moved_to {
        Some(commit) => println!(
            "\npinned {scenario} to {} and recorded it proven on {} in {}",
            &commit[..7.min(commit.len())],
            synced.env,
            synced.path
        ),
        None => println!(
            "\nthe pin was left where it was and no proof was recorded for {} — \
         both move only on a green run, because each is a claim that this was proven",
            synced.env
        ),
    }
    Ok(if synced.moved_to.is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn check() -> Result<ExitCode, DitError> {
    let dit = open()?;
    let report = dit.morse_report()?;
    for spec in report.specs.iter().filter(|s| s.problem.is_some()) {
        println!(
            "spec {} — {}",
            spec.id,
            spec.problem.as_deref().unwrap_or("")
        );
    }
    if report.scenarios.is_empty() {
        println!("no scenarios yet — write a `dit-morse` fence in a document under docs/");
    }
    for s in &report.scenarios {
        let at = format!("{}:{}", s.path, s.line);
        match &s.health {
            dit_core::ScenarioHealth::Fresh => {
                println!("fresh       {:<24} {at}", s.scenario);
            }
            dit_core::ScenarioHealth::Stale { commits } => {
                println!(
                    "stale       {:<24} {at}  — `{}` has moved {commits} commit(s) \
                 since this was checked",
                    s.scenario, s.spec_id
                );
            }
            dit_core::ScenarioHealth::Broken { reasons } => {
                println!("broken      {:<24} {at}", s.scenario);
                for reason in reasons {
                    println!("            {reason}");
                }
            }
            dit_core::ScenarioHealth::Unreadable { detail } => {
                println!("unreadable  {:<24} {at}", s.scenario);
                println!("            {detail}");
            }
        }
        // Where it was proven, per environment (ADR 0024). An
        // environment absent here was never proven — not assumed.
        if s.proofs.is_empty() {
            println!(
                "            proven nowhere yet — `dit morse sync {} --env <name>`",
                s.scenario
            );
        }
        for p in &s.proofs {
            let state = match &p.health {
                dit_core::ProofHealth::Fresh => "holds".to_owned(),
                dit_core::ProofHealth::Stale { commits } => {
                    format!("stale — the spec moved {commits} commit(s) since")
                }
                dit_core::ProofHealth::Broken { reason } => {
                    format!("broken — {reason}")
                }
            };
            println!(
                "            proven on {:<16} {} at {}: {state}",
                p.env,
                p.on,
                &p.commit[..7.min(p.commit.len())]
            );
        }
    }
    // The callers' side (ADR 0025): read from the code map as
    // the last `dit code` command or reindex left it — a check
    // never starts a first parse of a large root.
    if !dit.config().code.is_empty() {
        let api = dit.code_api()?;
        if !api.calls.is_empty() {
            println!(
                "\ncode: {} orphan call(s) no spec describes, {} operation(s) called and \
             proven nowhere, {} operation(s) with no handler — `dit code api`",
                api.orphans().count(),
                api.unproven().len(),
                api.handlerless.len()
            );
        }
    }
    // Stale never fails the check: it reports that the world
    // moved, which is the thing to know, not a thing to fix here.
    Ok(if report.is_clean() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
/// One run, step by step. A red step says what it wanted and what it got,
/// because "failed" on its own sends someone back to the terminal to guess.
fn print_run(outcome: &dit_core::RunOutcome) {
    if let Some(refused) = &outcome.refused {
        eprintln!("{refused}");
        return;
    }
    for step in &outcome.steps {
        let status = step
            .status
            .map_or_else(|| "---".to_owned(), |s| s.to_string());
        println!(
            "{}  {:<6} {status:<4} {:>5}ms  {}",
            if step.passed() { "ok  " } else { "FAIL" },
            step.method,
            step.duration_ms,
            step.url
        );
        if let Some(error) = &step.error {
            println!("      {error}");
        }
        for failure in &step.failures {
            println!("      {failure}");
        }
        for (name, value) in &step.captured {
            // Captured values are printed: a run is a debugging session, and
            // hiding what was carried forward is what makes one long.
            println!("      captured {name} = {value}");
        }
        // So is the body — this terminal asked, and it is the one place a
        // response may be read (§20.7). The page never receives it.
        if let Some(body) = step.body.as_deref().filter(|b| !b.is_empty()) {
            for line in body.lines() {
                println!("      | {line}");
            }
        }
    }
    if outcome.passed() {
        println!("\n{} step(s), all green", outcome.steps.len());
    }
}

/// Words joined back into one command line that splits into the same words:
/// each one single-quoted when it holds anything a shell would treat
/// specially, a `'` inside written as `'\''`.
fn shell_join(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            let plain = !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
            if plain {
                w.clone()
            } else {
                format!("'{}'", w.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::shell_join;

    #[test]
    fn words_the_shell_split_are_joined_back_into_the_same_words() {
        // `dit morse import curl -- curl -H 'Authorization: Bearer x'`
        // arrives as separate words; joined plainly, the header split in two.
        let words: Vec<String> = [
            "curl",
            "-H",
            "Authorization: Bearer x",
            "it's",
            "https://a.test/p?q=1",
        ]
        .iter()
        .map(|w| (*w).to_owned())
        .collect();
        assert_eq!(
            shell_join(&words),
            "curl -H 'Authorization: Bearer x' 'it'\\''s' 'https://a.test/p?q=1'"
        );
    }
}
