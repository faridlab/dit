//! The coordination plane: `dit workflow`, `claim`, `ready`, `inbox` and `sync`.

use std::process::ExitCode;

use dit_core::{
    one_line, shell_quote, Arrivals, ClaimOptions, DitError, LaneSpec, ReadyRequest, WaitFor,
    WaitOptions, WaitOutcome, WaitTick, DEFAULT_READY_LIMIT,
};

use super::{me_for, open, resolve, workspace_name};
use crate::cli::{OutputFormat, WorkflowCmd};
use crate::output::{change, say};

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
            say(format_args!(
                "needs a human: {} — {}",
                c.path.display(),
                c.detail
            ));
        }
        eprintln!(
            "dit: to finish, edit each file, mark it with `git add <file>`, run \
             `git rebase --continue`, then `dit sync` again"
        );
        Ok(ExitCode::from(1))
    }
}

/// `dit sync --watch`: the background loop in the foreground, one line per
/// change of state, until Ctrl-C.
pub(crate) fn sync_watch(remote: String, branch: String, every: u64) -> Result<ExitCode, DitError> {
    let root = open()?.root().to_path_buf();
    let mut sync = dit_core::SyncLoop::new(&root, std::time::Duration::from_secs(every.max(1)))
        .with_remote(&remote, &branch);
    eprintln!(
        "dit: syncing {} every {}s — Ctrl-C to stop",
        root.display(),
        every.max(1)
    );
    let mut last = String::new();
    loop {
        if let Some(state) = sync.poll() {
            let line = format!("{}: {}", state.label(), state.detail());
            // A quiet tick is not news; a change of state is.
            let quiet = matches!(
                state,
                dit_core::SyncState::Synced {
                    pulled: 0,
                    pushed: 0
                }
            );
            if line != last && !(quiet && last.starts_with("synced")) {
                println!("{line}");
            }
            last = line;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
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

pub(crate) fn ready(
    lane: Option<String>,
    until: Option<String>,
    format: OutputFormat,
    limit: Option<u32>,
    explicit: Option<&str>,
) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    if let OutputFormat::Json = format {
        let request = ReadyRequest {
            lane,
            until,
            workspace: workspace_name(&dit),
            limit: limit.map_or(DEFAULT_READY_LIMIT, |n| n as usize),
            ..ReadyRequest::new(&me_for(&dit, explicit))
        };
        println!("{}", dit.ready_list_current(&request)?.to_json());
        return Ok(ExitCode::SUCCESS);
    }
    if limit.is_some() {
        return Err(DitError::Refuse(
            "--limit goes with --format json; the text list is never cut".into(),
        ));
    }
    let ready = dit.ready(lane.as_deref(), until.as_deref())?;
    // Held back for proof (ADR 0024): blockers are through, but a
    // scenario the issue needs does not hold for its env. Named,
    // because "nothing ready" hides what the lane is waiting on.
    let held = dit.unproven(lane.as_deref(), until.as_deref())?;
    let handle = |issue: &dit_core::Issue| {
        issue
            .number
            .map(|n| format!("#{n}"))
            .unwrap_or_else(|| issue.id.short_ref().as_str().to_owned())
    };
    // Beside the list, not in it: scripts read standard output.
    let unreadable = dit.unreadable_issues()?;
    if unreadable > 0 {
        let (files, them) = match unreadable {
            1 => ("file", "it"),
            _ => ("files", "them"),
        };
        eprintln!(
            "dit: {unreadable} issue {files} cannot be read, so this list may miss work — \
             `dit reindex` names {them}"
        );
    }
    if ready.is_empty() {
        println!(
            "nothing ready{}",
            lane.as_deref()
                .map(|l| format!(" in lane {l}"))
                .unwrap_or_default()
        );
    }
    let row = |issue: &dit_core::Issue| {
        one_line(&format!(
            "{:<10} {:<9} {}",
            handle(issue),
            issue.lane.as_deref().unwrap_or("(unlaned)"),
            issue.title
        ))
    };
    for hit in &ready {
        println!("{}", row(&hit.issue.issue));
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
                |e| {
                    // The name is authored: quoted, or it could end the command.
                    let quoted = shell_quote(e);
                    format!("not proven on {e} — `dit morse sync <scenario> --env {quoted}`")
                },
            );
            println!("{}", row(issue));
            println!(
                "{}",
                one_line(&format!("           needs {scenarios}: {env}"))
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn inbox(lane: Option<String>) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let items = dit.inbox(lane.as_deref())?;
    if items.is_empty() {
        say(format_args!(
            "inbox empty{} — no thread is waiting on this lane",
            lane.as_deref()
                .map(|l| format!(" for lane {l}"))
                .unwrap_or_default()
        ));
        return Ok(ExitCode::SUCCESS);
    }
    for item in &items {
        let issue = &item.issue.issue;
        let handle = issue
            .number
            .map(|n| format!("#{n}"))
            .unwrap_or_else(|| issue.id.short_ref().as_str().to_owned());
        say(format_args!(
            "{:<10} {:<9} {}",
            handle,
            issue.lane.as_deref().unwrap_or("(unlaned)"),
            issue.title
        ));
        let excerpt: String = item
            .root
            .body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(72)
            .collect();
        say(format_args!(
            "  last {} {} ({} replies)",
            item.last_author,
            &item.last_at[..10.min(item.last_at.len())],
            item.replies
        ));
        say(format_args!("  thread: {excerpt}"));
    }
    Ok(ExitCode::SUCCESS)
}

/// What `dit wait` was asked for, as parsed.
pub(crate) struct WaitArgs {
    pub target: String,
    pub lane: Option<String>,
    pub status: Option<String>,
    pub timeout: Option<u64>,
    pub every: u64,
    pub remote: String,
    pub branch: String,
}

pub(crate) fn wait(args: WaitArgs, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let me = me_for(&dit, explicit);
    let what = match args.target.as_str() {
        "ready" => WaitFor::Ready {
            lane: args.lane.clone(),
        },
        "inbox" => WaitFor::Inbox {
            lane: args.lane.clone(),
        },
        reference => match resolve(&dit, reference) {
            Ok(id) => WaitFor::Issue {
                id,
                status: args.status.clone(),
            },
            Err(e @ (DitError::Refuse(_) | DitError::Ambiguous { .. })) => {
                eprintln!("dit: {e}");
                return Ok(ExitCode::from(2));
            }
            Err(e) => return Err(e),
        },
    };
    let opts = WaitOptions {
        every: std::time::Duration::from_secs(args.every.max(1)),
        timeout: args.timeout.map(std::time::Duration::from_secs),
        me: Some(me),
        remote: args.remote,
        branch: args.branch,
    };
    eprintln!("dit: waiting for {}", describe(&dit, &what));
    // One line per change of state, not one per tick: a waiter left running
    // for an hour offline should say so once.
    let mut last_deferred: Option<String> = None;
    let mut on_tick = |tick: &WaitTick| match tick {
        WaitTick::Synced { pulled, pushed } => {
            last_deferred = None;
            if *pulled > 0 || *pushed > 0 {
                eprintln!("dit: synced — pulled {pulled}, pushed {pushed}");
            }
        }
        WaitTick::Deferred(why) => {
            if last_deferred.as_deref() != Some(why.as_str()) {
                eprintln!("dit: not synced: {why}");
                last_deferred = Some(why.clone());
            }
        }
    };
    let outcome = match dit.wait(&what, &opts, &mut on_tick) {
        Ok(outcome) => outcome,
        Err(DitError::Refuse(why)) => {
            eprintln!("dit: {why}");
            return Ok(ExitCode::from(2));
        }
        Err(e) => return Err(e),
    };
    match outcome {
        WaitOutcome::Met { arrivals } => {
            print_arrivals(&arrivals);
            print_met(&dit, &what)?;
            Ok(ExitCode::SUCCESS)
        }
        WaitOutcome::NeedsHuman { report, arrivals } => {
            print_arrivals(&arrivals);
            for c in &report.needs_human {
                say(format_args!(
                    "needs a human: {} — {}",
                    c.path.display(),
                    c.detail
                ));
            }
            Ok(ExitCode::from(1))
        }
        WaitOutcome::TimedOut { arrivals } => {
            print_arrivals(&arrivals);
            say(format_args!(
                "timed out — still waiting for {}",
                describe(&dit, &what)
            ));
            Ok(ExitCode::from(4))
        }
    }
}

/// `#N (SHORT)` when the issue has a number — both, because two machines
/// offline can mint the same number (ADR 0007) — else the short ref alone.
fn handle(id: &dit_core::IssueId, number: Option<u32>) -> String {
    let short = id.short_ref();
    match number {
        Some(n) => format!("#{n} ({})", short.as_str()),
        None => short.as_str().to_owned(),
    }
}

fn describe(dit: &dit_core::Dit, what: &WaitFor) -> String {
    let lane = |lane: &Option<String>| {
        lane.as_deref()
            .map(|l| format!(" in lane {l}"))
            .unwrap_or_default()
    };
    match what {
        WaitFor::Ready { lane: l } => format!("an issue ready to pick{}", lane(l)),
        WaitFor::Inbox { lane: l } => format!("a thread waiting on you{}", lane(l)),
        WaitFor::Issue { id, status } => {
            let number = dit
                .get(id.as_str())
                .ok()
                .flatten()
                .and_then(|i| i.issue.number);
            let target = status.as_deref().unwrap_or("its terminal status");
            format!("{} to reach {target}", handle(id, number))
        }
    }
}

/// `dit arrivals --since <commit>` (proposal Part 2, N4.9): the stateless
/// what-changed read. The last line names the commit it read up to, so the
/// caller passes it back next time — no marker is stored anywhere, so
/// parallel sessions never fight over one.
pub(crate) fn arrivals(
    since: &str,
    include_mine: bool,
    lane: Option<&str>,
    issue: Option<&str>,
    explicit: Option<&str>,
) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    // Reads answer from the index; another process may have committed.
    dit.catch_up()?;
    let me = if include_mine {
        None
    } else {
        Some(me_for(&dit, explicit))
    };
    let got = match (lane, issue) {
        (Some(lane), _) => dit.arrivals_for_lane(since, me.as_deref(), lane)?,
        (None, Some(issue)) => {
            let id = resolve(&dit, issue)?;
            dit.arrivals_for_issue(since, me.as_deref(), &id)?
        }
        (None, None) => dit.arrivals(since, me.as_deref())?,
    };
    if got.reset {
        eprintln!(
            "dit: `{since}` is not in this history — the range was rewritten; take a fresh look"
        );
        return Ok(ExitCode::from(2));
    }
    print_arrivals(&got);
    if got.is_empty() {
        println!("nothing arrived");
    }
    let head = &got.head;
    let short = &head[..12.min(head.len())];
    println!("read up to {short} — pass it back as --since next time");
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn print_arrivals(arrivals: &Arrivals) {
    if arrivals.truncated {
        say(format_args!(
            "{} commits arrived — too many to list; `dit list` shows where things stand",
            arrivals.commits
        ));
        return;
    }
    let by = |author: &str| format!("by {author}");
    // Decisions first: they change how the remaining news is read.
    for d in arrivals.docs.iter().filter(|d| d.kind == "adr") {
        let applies = if d.applies_to.is_empty() {
            String::new()
        } else {
            format!(" — applies to {}", d.applies_to.join(", "))
        };
        say(format_args!(
            "decision added: {} ({} by {}){applies}",
            d.title, d.path, d.author
        ));
    }
    for c in &arrivals.finished {
        say(format_args!(
            "{} {} — {} {}",
            handle(&c.issue, c.number),
            c.title,
            c.new_value.as_deref().unwrap_or(""),
            by(&c.author)
        ));
    }
    for c in &arrivals.created {
        say(format_args!(
            "{} {} — new, {}",
            handle(&c.issue, c.number),
            c.title,
            by(&c.author)
        ));
    }
    for c in &arrivals.claims {
        let what = match c.new_value.as_deref() {
            Some(who) if !who.is_empty() => format!("claimed by {who}"),
            _ => format!("released {}", by(&c.author)),
        };
        say(format_args!(
            "{} {} — {what}",
            handle(&c.issue, c.number),
            c.title
        ));
    }
    for c in &arrivals.changes {
        say(format_args!(
            "{} {} — {}: {} {}",
            handle(&c.issue, c.number),
            c.title,
            c.field,
            change(
                &c.field,
                c.old_value.as_deref(),
                c.new_value.as_deref(),
                "→",
                "(none)"
            ),
            by(&c.author)
        ));
    }
    for c in &arrivals.comments {
        let first: String = c
            .body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(72)
            .collect();
        say(format_args!(
            "{} {} — comment {}: {first}",
            handle(&c.issue, c.number),
            c.title,
            by(&c.author)
        ));
    }
    for d in arrivals.docs.iter().filter(|d| d.kind != "adr") {
        say(format_args!(
            "{} added: {} (by {})",
            d.kind, d.title, d.author
        ));
    }
    for s in &arrivals.stale_digests {
        say(format_args!(
            "digest {} is stale — {} changed since it was written",
            s.page, s.source
        ));
    }
    if !arrivals.now_ready.is_empty() {
        println!("ready now:");
        for r in &arrivals.now_ready {
            let issue = &r.issue.issue;
            say(format_args!(
                "  {} {}",
                handle(&issue.id, issue.number),
                issue.title
            ));
        }
    }
}

/// The condition that was met, in the words of the command that answers it.
fn print_met(dit: &dit_core::Dit, what: &WaitFor) -> Result<(), DitError> {
    match what {
        WaitFor::Ready { lane } => {
            println!("ready:");
            for hit in dit.ready(lane.as_deref(), None)? {
                let issue = &hit.issue.issue;
                say(format_args!(
                    "  {} {} ({})",
                    handle(&issue.id, issue.number),
                    issue.title,
                    issue.lane.as_deref().unwrap_or("unlaned")
                ));
            }
        }
        WaitFor::Inbox { lane } => {
            println!("waiting on you:");
            for item in dit.inbox(lane.as_deref())? {
                let issue = &item.issue.issue;
                say(format_args!(
                    "  {} {} — last {}",
                    handle(&issue.id, issue.number),
                    issue.title,
                    item.last_author
                ));
            }
        }
        WaitFor::Issue { id, .. } => {
            if let Some(indexed) = dit.get(id.as_str())? {
                say(format_args!(
                    "{} {} is {}",
                    handle(id, indexed.issue.number),
                    indexed.issue.title,
                    indexed.issue.status
                ));
            }
        }
    }
    Ok(())
}
