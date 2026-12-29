//! `dit ai`: install the agent guide, or print the specification.

use std::process::ExitCode;

use dit_core::{ContextRequest, Dit, DitError, PERSONAL_AGENT_FILE};

use super::{ensure_workspace, me_for, open, registry, workspace_name, NAMED_WORKSPACE};
use crate::cli::{AiCmd, AiHookCmd, OutputFormat};

pub(crate) fn ai(cmd: AiCmd, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    match cmd {
        AiCmd::Spec { topic: None } => {
            let dit = open()?;
            print!("{}", dit.agent_spec());
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::Spec { topic: Some(topic) } => {
            let dit = open()?;
            match dit.agent_topic(&topic) {
                Some(text) => {
                    print!("{text}");
                    Ok(ExitCode::SUCCESS)
                }
                None => Err(DitError::Refuse(format!(
                    "`{topic}` is not a topic — the topics are {}",
                    dit_core::AGENT_TOPICS.join(", ")
                ))),
            }
        }
        AiCmd::Add { tools } => {
            ensure_workspace()?;
            let mut dit = open()?;
            let report = dit.write_agent_docs(&dit_core::AgentDocOptions {
                all: false,
                only: tools,
            })?;
            if report.document_written {
                println!("wrote {}", dit_core::AGENT_DOC_PATH);
            }
            for path in &report.legacy_replaced {
                println!("replaced the old peer-protocol block in {path}");
            }
            if report.changed {
                println!("pointed at it from: {}", report.pointers.join(", "));
            } else {
                println!(
                    "nothing to do — {} already points at the guide",
                    report.pointers.join(", ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::Page {
            reference,
            budget,
            format,
        } => {
            let mut dit = open()?;
            let mut request = ContextRequest::new(&reference, budget as usize);
            request.workspace = workspace_name(&dit);
            let page = dit.issue_context_current(&request)?;
            match format {
                OutputFormat::Text => print!("{}", page.to_text()?),
                OutputFormat::Json => println!("{}", page.to_json()?),
            }
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::News { since } => {
            let dit = open()?;
            let lines = dit.ai_news(since.as_deref())?;
            if lines.is_empty() {
                println!(
                    "nothing newer than {}",
                    since.as_deref().unwrap_or("your guide")
                );
            } else {
                for line in lines {
                    println!("{line}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::Hook { cmd } => match cmd {
            AiHookCmd::Install => {
                let dit = open()?;
                match dit.install_agent_hook()? {
                    true => {
                        println!("installed: every Claude session here now opens with the brief")
                    }
                    false => println!("already installed"),
                }
                Ok(ExitCode::SUCCESS)
            }
        },
        AiCmd::Brief {
            since,
            full,
            lane,
            issue,
            remember,
        } => {
            let mut dit = open()?;
            dit.catch_up()?;
            // `--remember` reads this machine's last end commit and leaves
            // the new one behind — what the SessionStart hook runs.
            let since = match since {
                Some(s) => Some(s),
                None if remember => dit.brief_last_seen(),
                None => None,
            };
            let head = match &since {
                Some(since) => {
                    let me = me_for(&dit, explicit);
                    brief_arrivals(&mut dit, since, full, &lane, &issue, &me)?
                }
                None => None,
            };
            // The DIT stream: the guide's stamp is the session's last-seen
            // version (ADR 0021), so a binary that moved past it is news.
            match dit.agent_guide_stamp() {
                None => println!("no agent guide yet — run `dit ai init`"),
                Some(Some(stamp)) if stamp == env!("CARGO_PKG_VERSION") => {}
                Some(stamp) => {
                    let news = dit.ai_news(Some(stamp.as_deref().unwrap_or("0.0.0")))?;
                    println!(
                        "DIT {} is newer than your guide ({}) — {} agent line(s): run \
                         `dit ai init`, then `dit ai news`",
                        env!("CARGO_PKG_VERSION"),
                        stamp.as_deref().unwrap_or("unstamped"),
                        news.len()
                    );
                }
            }
            let end = match head {
                Some(h) => h,
                None => dit.current_head()?,
            };
            if remember {
                dit.set_brief_last_seen(&end)?;
            }
            let short = &end[..12.min(end.len())];
            println!("read up to {short} — pass it back as --since next time");
            Ok(ExitCode::SUCCESS)
        }
        AiCmd::Init { all, only } => {
            // Where you are decides (ADR 0034): a code repository that is
            // not a workspace gets a pointer to the workspace tracking it.
            let cwd = std::env::current_dir()?;
            if matches!(Dit::is_workspace(&cwd), Ok(false)) {
                return point_code_repo(&cwd, all || !only.is_empty());
            }
            ensure_workspace()?;
            let mut dit = open()?;
            let report = dit.write_agent_docs(&dit_core::AgentDocOptions { all, only })?;
            if report.document_written {
                println!("wrote {}", dit_core::AGENT_DOC_PATH);
            }
            for path in &report.legacy_replaced {
                println!("replaced the old peer-protocol block in {path}");
            }
            if report.changed {
                println!("pointed at it from: {}", report.pointers.join(", "));
            } else {
                println!("nothing to do — the agent guide is already current");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// The brief's arrivals stream: the `--since` read, one line or the full
/// listing, returning the commit it read up to.
fn brief_arrivals(
    dit: &mut Dit,
    since: &str,
    full: bool,
    lane: &Option<String>,
    issue: &Option<String>,
    me: &str,
) -> Result<Option<String>, DitError> {
    let got = match (lane, issue) {
        (Some(lane), _) => dit.arrivals_for_lane(since, Some(me), lane)?,
        (None, Some(issue)) => {
            let id = super::resolve(dit, issue)?;
            dit.arrivals_for_issue(since, Some(me), &id)?
        }
        (None, None) => dit.arrivals(since, Some(me))?,
    };
    if got.reset {
        eprintln!(
            "dit: `{since}` is not in this history — the range was rewritten; take a fresh look"
        );
        return Ok(None);
    }
    let short = &since[..12.min(since.len())];
    if full {
        super::coordination::print_arrivals(&got);
    } else if got.is_empty() {
        println!("no arrivals since {short}");
    } else {
        let decisions = got.docs.iter().filter(|d| d.kind == "adr").count();
        let extra = if decisions > 0 {
            format!(
                " ({decisions} decision{})",
                if decisions > 1 { "s" } else { "" }
            )
        } else {
            String::new()
        };
        let noun = if got.count() == 1 {
            "arrival"
        } else {
            "arrivals"
        };
        println!(
            "{} {noun}{extra} since {short} — `dit ai brief --since {short} --full`",
            got.count()
        );
    }
    Ok(Some(got.head))
}

/// `dit ai init` in a code repository: point its agents at the workspace
/// `-W` / `DIT_WORKSPACE` names, else the default one, in the personal
/// `CLAUDE.local.md`. Nothing is committed in the code repository.
fn point_code_repo(code: &std::path::Path, tool_flags: bool) -> Result<ExitCode, DitError> {
    if tool_flags {
        return Err(DitError::Refuse(format!(
            "--all and --only choose a workspace's agent files; in a code repository the pointer \
             goes in {PERSONAL_AGENT_FILE}"
        )));
    }
    let list = registry()?;
    let entry = match NAMED_WORKSPACE.get() {
        Some(path) => list.workspaces().iter().find(|w| &w.path == path),
        None => list.default_entry(),
    }
    .ok_or_else(|| {
        DitError::Refuse(
            "this repository is not a DIT workspace, and no workspace is named to point it at — \
             run `dit -W <workspace> ai init` here (`dit workspace list` shows them), or \
             `dit init --ai` to make this repository a workspace with the agent guide"
                .into(),
        )
    })?;
    let workspace = Dit::open(&entry.path)?;
    let report = workspace.point_code_repo(code, &entry.name)?;
    if report.changed {
        println!(
            "pointed this repository's agents at workspace `{}` in {}",
            entry.name, PERSONAL_AGENT_FILE
        );
    } else {
        println!(
            "nothing to do — {} already points at workspace `{}`",
            PERSONAL_AGENT_FILE, entry.name
        );
    }
    if !report.ignored {
        println!(
            "note: {PERSONAL_AGENT_FILE} is not gitignored — add it to .gitignore so the pointer stays yours"
        );
    }
    Ok(ExitCode::SUCCESS)
}
