//! `dit flow`: list the flows, or show one as a stage-by-stage tree.

use std::process::ExitCode;

use dit_core::DitError;

use super::open;
use crate::cli::FlowCmd;

pub(crate) fn flow(cmd: FlowCmd) -> Result<ExitCode, DitError> {
    match cmd {
        FlowCmd::List => {
            let dit = open()?;
            let flows = dit.flows()?;
            if flows.is_empty() {
                println!("no flows yet — put an issue in one with `dit issue set REF flows=name`");
                return Ok(ExitCode::SUCCESS);
            }
            for f in &flows {
                println!("{:<3} {}", f.issues, f.name);
            }
            Ok(ExitCode::SUCCESS)
        }
        FlowCmd::Show { name } => {
            let dit = open()?;
            let want: Option<&str> = if name == "all" { None } else { Some(&name) };
            let board = dit.flow_board(want)?;
            if board.nodes.is_empty() {
                println!(
                    "flow `{name}` has no members — `dit issue set REF flows={name}` adds one"
                );
                return Ok(ExitCode::SUCCESS);
            }
            println!(
                "{} — {} member(s), {} {}(s), {} lane(s)",
                want.unwrap_or("(all flows)"),
                board.nodes.len(),
                board.stages,
                if board.phases.is_empty() {
                    "stage"
                } else {
                    "phase"
                },
                board.lanes.len()
            );
            // A fence that is there and unreadable is said out loud: the
            // columns below are computed, and the reader should know why.
            if let Some(problem) = &board.shape_problem {
                println!(
                    "\n! {}:{} — {} (columns below are computed from blocked_by)",
                    problem.path, problem.line, problem.detail
                );
            }
            let by_id: std::collections::HashMap<dit_core::IssueId, &dit_core::FlowNode> =
                board.nodes.iter().map(|n| (n.id, n)).collect();
            let on_main: std::collections::HashSet<&dit_core::IssueId> =
                board.main_path.iter().collect();
            for stage in 0..board.stages {
                // With a fence the columns carry the names the team
                // chose; without one they are the computed ranks.
                match board.phases.get(stage) {
                    Some(phase) => println!("\n{} ({})", phase.label, phase.id),
                    None if board.phases.is_empty() => println!("\nstage {stage}"),
                    None => println!("\nunphased"),
                }
                let mut stage_nodes: Vec<&dit_core::FlowNode> =
                    board.nodes.iter().filter(|n| n.stage == stage).collect();
                stage_nodes.sort_by_key(|n| (n.lane.clone().unwrap_or_default(), n.row));
                for n in stage_nodes {
                    let handle = n
                        .number
                        .map(|h| format!("#{h}"))
                        .unwrap_or_else(|| n.short_ref.clone());
                    // `NotPickable` covers both "someone is on it" and
                    // "it is finished", and reading a done issue as
                    // in-flight is the difference between a flow that is
                    // landing and one that is stuck.
                    let done = n.category == Some(dit_core::StatusCategory::Done);
                    let mark = match n.readiness {
                        _ if done => "done",
                        dit_core::Readiness::Ready => "ready",
                        dit_core::Readiness::NotPickable => "in-flight",
                        dit_core::Readiness::Blocked { .. } => "blocked",
                        dit_core::Readiness::Unproven { .. } => "unproven",
                    };
                    let main = if on_main.contains(&n.id) { "*" } else { " " };
                    let claim = n
                        .claim
                        .as_ref()
                        .map(|c| {
                            format!(" [{}{}]", c.claimed_by, if c.stale { " stale" } else { "" })
                        })
                        .unwrap_or_default();
                    println!(
                        " {main} {handle:<9} {:<8} {mark:<8} {}{claim}",
                        n.lane.as_deref().unwrap_or("-"),
                        n.title
                    );
                    let _ = &by_id;
                }
            }
            if board.main_path.len() > 1 {
                let handles: Vec<String> = board
                    .main_path
                    .iter()
                    .filter_map(|id| {
                        by_id.get(id).map(|n| {
                            n.number
                                .map(|h| format!("#{h}"))
                                .unwrap_or_else(|| n.short_ref.clone())
                        })
                    })
                    .collect();
                println!("\ncritical path (*): {}", handles.join(" -> "));
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
