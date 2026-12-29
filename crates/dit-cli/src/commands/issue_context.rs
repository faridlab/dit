//! `dit issue context`: reading, writing and removing the AI context of an
//! issue, and listing what a lane's issues hold.

use std::process::ExitCode;

use dit_core::{
    ai_context_text, one_line, parse_ai_context_text, AiContextChange, AiContextRead, Dit,
    DitError, IssueId, Pointer, Transaction,
};

use super::{me_for, open, read_body_file, resolve};
use crate::cli::IssueContextCmd;

pub(crate) fn context(cmd: IssueContextCmd, me: Option<&str>) -> Result<ExitCode, DitError> {
    match cmd {
        IssueContextCmd::Show { reference } => show(&open()?, &reference),
        IssueContextCmd::Set { reference, file } => {
            let text = read_body_file(&file)?;
            let draft = parse_ai_context_text(&text)
                .map_err(|e| DitError::Refuse(format!("the AI context was not saved — {e}")))?;
            write(&reference, me, "ai context", |tx, id| {
                tx.set_ai_context(id, draft)
            })
        }
        IssueContextCmd::Clear { reference } => {
            write(&reference, me, "ai context removed", |tx, id| {
                Ok(AiContextChange {
                    changed: tx.clear_ai_context(id)?,
                    ..AiContextChange::default()
                })
            })
        }
        IssueContextCmd::Check { lane } => check(&open()?, &lane),
    }
}

fn write(
    reference: &str,
    me: Option<&str>,
    what: &str,
    stage: impl FnOnce(&mut Transaction<'_>, &IssueId) -> Result<AiContextChange, DitError>,
) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let id = resolve(&dit, reference)?;
    let short = id.short_ref();
    let me = me_for(&dit, me);
    let mut tx = dit.transaction(&me)?;
    let change = stage(&mut tx, &id)?;
    if change.changed {
        tx.commit(&format!("update {short}: {what}"))?;
        println!("updated {short}: {what}");
        for comment in &change.dropped_comments {
            eprintln!(
                "dit: a comment was not kept, the text it stood on is gone: {}",
                one_line(comment)
            );
        }
    } else {
        println!("unchanged {short}");
    }
    Ok(ExitCode::SUCCESS)
}

fn show(dit: &Dit, reference: &str) -> Result<ExitCode, DitError> {
    let id = resolve(dit, reference)?;
    let read = dit.ai_context(&id)?;
    match &read {
        AiContextRead::Absent => eprintln!("dit: no AI context on {}", id.short_ref()),
        AiContextRead::Present {
            context,
            unknown_keys,
        } => {
            print!("{}", ai_context_text(context));
            if !unknown_keys.is_empty() {
                eprintln!(
                    "dit: {} more field(s) this DIT does not know — kept on every save, not shown",
                    unknown_keys.len()
                );
            }
        }
        AiContextRead::Invalid { .. } | AiContextRead::Unsupported { .. } => {
            let hit = dit.get(id.as_str())?;
            let entry = hit.and_then(|hit| hit.issue.ai_context).unwrap_or_default();
            for line in entry.lines() {
                println!("{}", one_line(line));
            }
            eprintln!("dit: the AI context {}", why_unread(&read));
            return Ok(ExitCode::from(1));
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Why an AI context that is there is not read as one.
fn why_unread(read: &AiContextRead) -> String {
    match read {
        AiContextRead::Invalid { problems } => {
            let all: Vec<String> = problems.iter().map(ToString::to_string).collect();
            format!("cannot be read: {}", all.join("; "))
        }
        AiContextRead::Unsupported { version } => one_line(&format!(
            "is written for version {version}, which this DIT does not read"
        )),
        AiContextRead::Absent | AiContextRead::Present { .. } => String::new(),
    }
}

/// The AI context as `dit issue show` prints it; nothing when there is none.
pub(crate) fn print_ai_context(dit: &Dit, id: &IssueId) -> Result<(), DitError> {
    match dit.ai_context(id)? {
        AiContextRead::Absent => {}
        AiContextRead::Present { context, .. } => {
            println!("\n-- ai context --");
            print!("{}", ai_context_text(&context));
        }
        unread => println!("\n-- ai context --\nthis one {}", why_unread(&unread)),
    }
    Ok(())
}

fn check(dit: &Dit, lane: &str) -> Result<ExitCode, DitError> {
    let report = dit.ai_context_check(lane)?;
    let in_state = |state: &str| {
        let issues = report.issues.iter();
        issues.filter(|i| i.read.state() == state).count()
    };
    println!(
        "lane {}: {} open issues — {} with an AI context, {} without, {} that cannot be read",
        one_line(lane),
        report.issues.len(),
        in_state("present"),
        in_state("absent"),
        in_state("invalid") + in_state("unsupported_version"),
    );
    for issue in &report.issues {
        let mut notes: Vec<String> = Vec::new();
        match &issue.read {
            AiContextRead::Present { context, .. } if context.acceptance().is_empty() => {
                notes.push("no acceptance".into());
            }
            AiContextRead::Absent | AiContextRead::Present { .. } => {}
            unread => notes.push(why_unread(unread)),
        }
        notes.extend(issue.unreachable.iter().map(Pointer::text));
        let number = issue.number.map(|n| format!("#{n} ")).unwrap_or_default();
        let line = format!(
            "{number}{} {:<19} {}{}{}",
            issue.id.short_ref(),
            issue.read.state(),
            issue.title,
            if notes.is_empty() { "" } else { " — " },
            notes.join(" · ")
        );
        println!("{}", one_line(&line));
    }
    if report.unreadable_issues > 0 {
        eprintln!(
            "dit: {} issue file(s) cannot be read, and may belong to this lane: `dit reindex` \
             names them",
            report.unreadable_issues
        );
    }
    Ok(ExitCode::SUCCESS)
}
