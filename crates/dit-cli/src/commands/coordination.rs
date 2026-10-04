//! The coordination plane: `dit workflow`, `claim`, `ready`, `inbox` and `sync`.

use std::process::ExitCode;

use dit_core::{ClaimOptions, DitError, LaneSpec};

use super::{me_for, open, resolve};
use crate::cli::WorkflowCmd;

pub(crate) fn sync(remote: String, branch: String) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let report = dit.sync(dit_core::SyncOptions {
        remote,
        branch,
        ..dit_core::SyncOptions::default()
    })?;
    println!(
        "pulled {} commit{}, pushed {}, {} field{} auto-merged",
        report.pulled,
        if report.pulled == 1 { "" } else { "s" },
        report.pushed,
        report.auto_resolved.len(),
        if report.auto_resolved.len() == 1 {
            ""
        } else {
            "s"
        },
    );
    for f in &report.auto_resolved {
        println!("  merged  {} ({})", f.path, f.summary);
    }
    if report.needs_human.is_empty() {
        Ok(ExitCode::SUCCESS)
    } else {
        for c in &report.needs_human {
            println!("needs a human: {} — {}", c.path.display(), c.detail);
        }
        Ok(ExitCode::from(1))
    }
}

pub(crate) fn workflow(cmd: WorkflowCmd) -> Result<ExitCode, DitError> {
    match cmd {
        WorkflowCmd::Init { lanes } => {
            let mut dit = open()?;
            let specs: Vec<LaneSpec> = lanes
                .into_iter()
                .map(|id| LaneSpec {
                    label: id[..1].to_uppercase() + &id[1..],
                    id,
                    owners: Vec::new(),
                })
                .collect();
            let report = dit.init_workflow(&specs)?;
            if report.schema_created {
                println!("wrote .dit/schema/workflow.yaml (statuses, lanes, coordination)");
            } else {
                if report.lanes_written {
                    println!("appended lanes: to .dit/schema/workflow.yaml");
                }
                if report.coordination_written {
                    println!("appended coordination: to .dit/schema/workflow.yaml");
                }
            }
            if report.report_template_written {
                println!("wrote .dit/templates/integration-report.md (the evidence report)");
            }
            if !report.schema_created
                && !report.lanes_written
                && !report.coordination_written
                && !report.report_template_written
            {
                println!("nothing to do — the coordination plane is already scaffolded");
            }
            Ok(ExitCode::SUCCESS)
        }
        WorkflowCmd::Lanes => {
            let dit = open()?;
            // Lanes are free-form now (ADR 0019): the registry only hints
            // order, labels, and owners — so the listing is over the data,
            // joined with whatever the registry knows.
            let counts = dit.lane_counts()?;
            for (id, count) in &counts {
                let registered = dit
                    .lane_meta(id)
                    .map(|(label, owners)| {
                        format!(
                            "{}{}",
                            label,
                            if owners.is_empty() {
                                String::new()
                            } else {
                                format!(" owners: {}", owners.join(", "))
                            }
                        )
                    })
                    .unwrap_or_default();
                println!("{:<16} {:<4} {}", id, count, registered);
            }
            if counts.is_empty() {
                println!("no lanes in use — set one with `dit issue set REF lane=name`");
            }
            println!("claim TTL: {} minutes", dit.claim_ttl_minutes());
            Ok(ExitCode::SUCCESS)
        }
    }
}

pub(crate) fn claim(
    reference: String,
    renew: bool,
    takeover: bool,
    release: bool,
    force: bool,
    explicit: Option<&str>,
) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let id = resolve(&dit, &reference)?;
    let me = me_for(&dit, explicit);
    let opts = ClaimOptions {
        renew,
        takeover,
        release,
        force,
    };
    match dit.claim(&id, &me, opts) {
        Ok(report) => {
            if report.wrote {
                println!("{} {}", report.note, id.short_ref().as_str());
            } else {
                println!("{} ({})", report.note, id.short_ref().as_str());
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(DitError::Refuse(why)) => {
            eprintln!("dit: {why}");
            Ok(ExitCode::from(2))
        }
        Err(e) => Err(e),
    }
}

pub(crate) fn ready(lane: Option<String>, until: Option<String>) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let ready = dit.ready(lane.as_deref(), until.as_deref())?;
    // Held back for proof (ADR 0024): blockers are through, but a
    // scenario the issue needs does not hold for its env. Named,
    // because "nothing ready" hides what the lane is waiting on.
    let held = dit.unproven(lane.as_deref())?;
    let handle = |issue: &dit_core::Issue| {
        issue
            .number
            .map(|n| format!("#{n}"))
            .unwrap_or_else(|| issue.id.short_ref().as_str().to_owned())
    };
    if ready.is_empty() {
        println!(
            "nothing ready{}",
            lane.as_deref()
                .map(|l| format!(" in lane {l}"))
                .unwrap_or_default()
        );
    }
    for hit in &ready {
        let issue = &hit.issue.issue;
        println!(
            "{:<10} {:<9} {}",
            handle(issue),
            issue.lane.as_deref().unwrap_or("(unlaned)"),
            issue.title
        );
    }
    if !held.is_empty() {
        println!("\nheld until proven (blockers are through; the seam is not):");
        for hit in &held {
            let issue = &hit.issue.issue;
            let scenarios = match &hit.readiness {
                dit_core::Readiness::Unproven { scenarios } => scenarios.join(", "),
                _ => String::new(),
            };
            let env = issue.env.as_deref().map_or_else(
                || "no env set — `dit issue set <issue> env=<name>`".to_owned(),
                |e| format!("not proven on {e} — `dit morse sync <scenario> --env {e}`"),
            );
            println!(
                "{:<10} {:<9} {}\n           needs {scenarios}: {env}",
                handle(issue),
                issue.lane.as_deref().unwrap_or("(unlaned)"),
                issue.title
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn inbox(lane: Option<String>) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let items = dit.inbox(lane.as_deref())?;
    if items.is_empty() {
        println!(
            "inbox empty{} — no thread is waiting on this lane",
            lane.as_deref()
                .map(|l| format!(" for lane {l}"))
                .unwrap_or_default()
        );
        return Ok(ExitCode::SUCCESS);
    }
    for item in &items {
        let issue = &item.issue.issue;
        let handle = issue
            .number
            .map(|n| format!("#{n}"))
            .unwrap_or_else(|| issue.id.short_ref().as_str().to_owned());
        println!(
            "{:<10} {:<9} {}",
            handle,
            issue.lane.as_deref().unwrap_or("(unlaned)"),
            issue.title
        );
        let excerpt: String = item
            .root
            .body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(72)
            .collect();
        println!(
            "  last {} {} ({} replies)",
            item.last_author,
            &item.last_at[..10.min(item.last_at.len())],
            item.replies
        );
        println!("  thread: {excerpt}");
    }
    Ok(ExitCode::SUCCESS)
}
