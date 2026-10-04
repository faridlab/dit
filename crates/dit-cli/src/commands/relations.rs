//! `dit issue related`, `path` and `hubs` (ADR 0033): the questions `dit
//! code` answers for source, asked of issues — what is around this one, how
//! do these two connect, what does the most work wait on.

use std::process::ExitCode;

use dit_core::{DitError, RelationKind};

use super::{open, resolve};
use crate::output::brief_line;

pub(crate) fn related(reference: &str, depth: usize) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let id = resolve(&dit, reference)?;
    let n = dit.related(&id, depth)?;
    let name = |id: &dit_core::IssueId| {
        n.nodes
            .iter()
            .find(|b| b.id == *id)
            .map(brief_line)
            .unwrap_or_else(|| id.short_ref().as_str().to_owned())
    };
    println!("{}", name(&n.center));
    for edge in &n.edges {
        let verb = match edge.kind {
            RelationKind::BlockedBy => "is blocked by",
            RelationKind::FedBy => "is fed by",
            RelationKind::Epic => "is in the epic",
            RelationKind::Link => "links to",
        };
        println!("  {}  {verb}  {}", name(&edge.from), name(&edge.to));
    }
    println!(
        "{} issue(s), {} relation(s), depth {}{}",
        n.nodes.len(),
        n.edges.len(),
        n.depth,
        if n.truncated {
            " — capped; ask for less depth"
        } else {
            ""
        }
    );
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn path(from: &str, to: &str) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let a = resolve(&dit, from)?;
    let b = resolve(&dit, to)?;
    let Some(hops) = dit.dependency_path(&a, &b)? else {
        println!("no dependency chain between `{from}` and `{to}`");
        return Ok(ExitCode::SUCCESS);
    };
    for hop in &hops {
        match hop.kind {
            None => println!("{}", brief_line(&hop.issue)),
            Some(kind) => {
                let verb = if hop.waits_on {
                    "waits on"
                } else {
                    "is waited on by"
                };
                println!("  {verb} ({})  {}", kind.field(), brief_line(&hop.issue));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn hubs(limit: usize) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let hubs = dit.dependency_hubs(limit)?;
    if hubs.is_empty() {
        println!("no open issue is waited on");
        return Ok(ExitCode::SUCCESS);
    }
    println!("waiting  direct  feeds  issue");
    for h in &hubs {
        println!(
            "{:>7}  {:>6}  {:>5}  {}",
            h.waiting,
            h.direct,
            h.feeds,
            brief_line(&h.issue)
        );
    }
    Ok(ExitCode::SUCCESS)
}
