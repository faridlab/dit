//! Printing that several commands share: an issue's handle, an issue list,
//! the board, one issue in full, and the status line.

use std::io::{ErrorKind, Write};

use dit_core::{one_line, Dit, IndexedIssue};

/// What a shell reports for a program that a closed pipe ended (128 + SIGPIPE).
const PIPE_CLOSED: i32 = 141;

/// Write to standard output, for `print!` and `println!`. When the reader has
/// closed the pipe there is nobody left to answer, so dit ends there quietly.
pub(crate) fn to_stdout(text: std::fmt::Arguments<'_>, end: &str) {
    let mut out = std::io::stdout().lock();
    let written = out
        .write_fmt(text)
        .and_then(|()| out.write_all(end.as_bytes()));
    if let Err(e) = written {
        if e.kind() == ErrorKind::BrokenPipe {
            std::process::exit(PIPE_CLOSED);
        }
        eprintln!("dit: cannot write the output: {e}");
        std::process::exit(1);
    }
}

/// Write a line to standard error, for `eprintln!`. A message nobody can
/// receive must not stop the work it is about.
pub(crate) fn to_stderr(text: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr().lock(), "{text}");
}

/// One line that holds text other people wrote, such as a title: nothing in
/// it can start another line or drive the terminal.
pub(crate) fn say(text: std::fmt::Arguments<'_>) {
    println!("{}", one_line(&text.to_string()));
}

/// The handle a human reads for an issue (ADR 0007): `#12` when the
/// workspace numbered it, the short ref otherwise.
pub(crate) fn handle(i: &dit_core::Issue) -> String {
    match i.number {
        Some(n) => format!("#{n}"),
        None => i.id.short_ref().as_str().to_owned(),
    }
}

/// A field's change on one line. An AI context is many lines, so only what
/// happened to it is said.
pub(crate) fn change(
    field: &str,
    old: Option<&str>,
    new: Option<&str>,
    arrow: &str,
    none: &str,
) -> String {
    let filled = |value: Option<&str>| value.is_some_and(|v| !v.is_empty());
    match (field, filled(old), filled(new)) {
        ("ai_context", false, _) => "written".to_owned(),
        ("ai_context", _, false) => "removed".to_owned(),
        ("ai_context", ..) => "changed".to_owned(),
        _ => format!("{} {arrow} {}", old.unwrap_or(none), new.unwrap_or(none)),
    }
}

pub(crate) fn print_list(hits: &[IndexedIssue]) {
    for hit in hits {
        let i = &hit.issue;
        say(format_args!(
            "{:<7}  {:<11} {:<4} {}",
            handle(i),
            i.status,
            i.priority
                .map(|p| p.as_str().to_owned())
                .unwrap_or_else(|| "-".into()),
            i.title,
        ));
    }
}

pub(crate) fn print_board(board: &dit_core::Board) {
    for col in &board.columns {
        say(format_args!("{} ({})", col.label, col.issues.len()));
        for i in &col.issues {
            say(format_args!("  {}  {}", handle(&i.issue), i.issue.title));
        }
    }
}

pub(crate) fn print_status(dit: &Dit) {
    let s = dit.status();
    println!(
        "branch {} head {} {}",
        s.branch,
        &s.head[..7.min(s.head.len())],
        if s.dirty { "(dirty)" } else { "(clean)" },
    );
}

pub(crate) fn print_issue(hit: &IndexedIssue) {
    let i = &hit.issue;
    say(format_args!("{}  {}", handle(i), i.title));
    if i.number.is_some() {
        // The short ref is the permanent identifier; the number is only the
        // display handle, so `show` is where both meet.
        say(format_args!("ref: {}", i.id.short_ref().as_str()));
    }
    say(format_args!(
        "type: {}  status: {}  priority: {}",
        i.kind.as_str(),
        i.status,
        i.priority.map(|p| p.as_str()).unwrap_or("-"),
    ));
    if !i.assignees.is_empty() {
        say(format_args!("assignees: {}", i.assignees.join(", ")));
    }
    if !i.labels.is_empty() {
        say(format_args!("labels: {}", i.labels.join(", ")));
    }
    say(format_args!(
        "created: {}  updated: {}",
        i.created, i.updated
    ));
    if !i.body.trim().is_empty() {
        println!();
        for line in i.body.lines() {
            println!("{line}");
        }
    }
}

/// One related issue on one line: number, short ref, title, status — or
/// the short ref and `(gone)` when nothing in the index answers to it.
pub(crate) fn brief_line(b: &dit_core::IssueBrief) -> String {
    if b.gone {
        return format!("{} (gone)", b.short_ref);
    }
    let number = b.number.map(|n| format!("#{n} ")).unwrap_or_default();
    format!("{number}{} {} [{}]", b.short_ref, b.title, b.status)
}

/// An issue's relations, both ways; a kind it has none of is left out.
pub(crate) fn print_relations(r: &dit_core::IssueRelations) {
    let mut lines: Vec<String> = Vec::new();
    let mut group = |label: &str, briefs: &[dit_core::IssueBrief]| {
        for b in briefs {
            lines.push(format!("  {label:<11} {}", brief_line(b)));
        }
    };
    if let Some(epic) = &r.epic {
        group("epic", std::slice::from_ref(epic));
    }
    group("child", &r.children);
    group("blocked by", &r.blocked_by);
    group("blocks", &r.blocks);
    group("fed by", &r.fed_by);
    group("feeds", &r.feeds);
    for flow in &r.flows {
        lines.push(format!("  {:<11} {flow}", "flow"));
    }
    for l in &r.links_out {
        let to = match (&l.issue, &l.page) {
            (Some(issue), _) => brief_line(issue),
            (None, Some(page)) => page.clone(),
            (None, None) => format!("{} (no such issue)", l.target),
        };
        lines.push(format!("  {:<11} {to}", "links to"));
    }
    for l in &r.links_in {
        let from = match (&l.issue, &l.page, &l.comment) {
            (Some(issue), _, Some(_)) => format!("{} (a comment)", brief_line(issue)),
            (Some(issue), _, None) => brief_line(issue),
            (None, Some(page), _) => page.clone(),
            _ => continue,
        };
        lines.push(format!("  {:<11} {from}", "linked from"));
    }
    if !lines.is_empty() {
        println!("\n-- relations --");
        for line in lines {
            say(format_args!("{line}"));
        }
    }
}
