//! DIT command-line interface. The CLI is not a second-class citizen: it and
//! the server share exactly the same `dit-core`, so anything doable in the
//! browser is doable in a terminal and vice versa.

use std::process::ExitCode;

use clap::Parser;
use dit_core::DitError;

use crate::cli::{Cli, Command};
use crate::commands::{ai, code, coordination, docs, flow, issues, maintenance, morse, workspace};

// In place of the standard macros, which panic when the reader of a pipe has
// closed it, as `dit list | head` does. Defined before the modules, so they
// use these.
macro_rules! print {
    ($($text:tt)*) => { $crate::output::to_stdout(format_args!($($text)*), "") };
}
macro_rules! println {
    () => { $crate::output::to_stdout(format_args!(""), "\n") };
    ($($text:tt)*) => { $crate::output::to_stdout(format_args!($($text)*), "\n") };
}
macro_rules! eprintln {
    ($($text:tt)*) => { $crate::output::to_stderr(format_args!($($text)*)) };
}

mod cli;
mod commands;
mod output;
mod upgrade;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("dit: {e}");
            // A busy lock is not an error in the work — it is a different
            // process holding it — and neither is a workspace that will not
            // hold still. Scripts want to tell "try again" apart.
            if matches!(e, DitError::Busy { .. } | DitError::NotCurrent { .. }) {
                ExitCode::from(3)
            // "You asked for something that isn't there" is its own code:
            // a script looping over refs can skip and continue on 2.
            } else if matches!(
                e,
                DitError::NotFound(_) | DitError::Missing(_) | DitError::TemplateMissing(_)
            ) {
                ExitCode::from(2)
            } else {
                ExitCode::from(1)
            }
        }
    }
}

/// Resolves the workspace a command acts on, then hands the command to
/// the module for its context.
fn run(cli: Cli) -> Result<ExitCode, DitError> {
    let explicit = alias(&cli);
    let env_workspace = std::env::var("DIT_WORKSPACE").ok();
    if cli.workspace.is_some()
        || env_workspace
            .as_deref()
            .is_some_and(|w| !w.trim().is_empty())
    {
        let registry = commands::registry()?;
        if let Some(entry) = registry.resolve(cli.workspace.as_deref(), env_workspace.as_deref())? {
            let _ = commands::NAMED_WORKSPACE.set(entry.path.clone());
        }
    }
    match cli.command {
        Command::Workspace { cmd } => workspace::workspace(cmd),
        Command::Init { layout, ai } => workspace::init(layout, ai),
        Command::Issue { cmd } => issues::issue(cmd, explicit.as_deref()),
        Command::List { query } => issues::list(query, explicit.as_deref()),
        Command::Board => issues::board(),
        Command::Status => maintenance::status(),
        Command::Sync {
            remote,
            branch,
            watch: false,
            ..
        } => coordination::sync(remote, branch),
        Command::Sync {
            remote,
            branch,
            watch: true,
            every,
        } => coordination::sync_watch(remote, branch, every),
        Command::Reindex { mode } => maintenance::reindex(mode),
        Command::Doctor => maintenance::doctor(),
        Command::Ui {
            host,
            port,
            all,
            stop_with_parent,
        } => workspace::ui(host, port, all, stop_with_parent, explicit.as_deref()),
        Command::Serve {
            public_url,
            root,
            port,
            init,
            reset_password,
        } => match reset_password {
            Some(alias) => workspace::reset_password(&public_url, &alias),
            None => workspace::serve(&public_url, &root, port, init),
        },
        Command::InstallDriver => maintenance::install_driver(),
        Command::Upgrade { version, check } => maintenance::upgrade(version, check),
        Command::Templates { cmd } => issues::templates(cmd),
        Command::Docs { cmd } => docs::docs(cmd, explicit.as_deref()),
        Command::MigrateLayout { to } => maintenance::migrate_layout(to),
        Command::Renumber {
            duplicates: false, ..
        } => maintenance::renumber(),
        Command::Renumber {
            duplicates: true,
            dry_run,
        } => maintenance::renumber_duplicates(dry_run),
        Command::Ai { cmd } => ai::ai(cmd, explicit.as_deref()),
        Command::Workflow { cmd } => coordination::workflow(cmd),
        Command::Claim {
            reference,
            renew,
            takeover,
            release,
            force,
        } => coordination::claim(
            reference,
            renew,
            takeover,
            release,
            force,
            explicit.as_deref(),
        ),
        Command::Ready {
            lane,
            until,
            format,
            limit,
        } => coordination::ready(lane, until, format, limit, explicit.as_deref()),
        Command::Inbox { lane } => coordination::inbox(lane),
        Command::Wait {
            target,
            lane,
            status,
            timeout,
            every,
            remote,
            branch,
        } => coordination::wait(
            coordination::WaitArgs {
                target,
                lane,
                status,
                timeout,
                every,
                remote,
                branch,
            },
            explicit.as_deref(),
        ),
        Command::Code { cmd } => code::code(cmd, explicit.as_deref()),
        Command::Morse { cmd } => morse::morse(cmd, explicit.as_deref()),
        Command::Arrivals {
            since,
            include_mine,
            lane,
            issue,
        } => coordination::arrivals(
            &since,
            include_mine,
            lane.as_deref(),
            issue.as_deref(),
            explicit.as_deref(),
        ),
        Command::Flow { cmd } => flow::flow(cmd),
        Command::MergeDriver {
            base,
            ours,
            theirs,
            marker_size,
            label,
        } => maintenance::merge_driver(base, ours, theirs, marker_size, label),
    }
}

/// The alias the user named explicitly — the flag, then `$DIT_ME`. `None`
/// means "ask the workspace", which needs an open `Dit` (see [`me_for`]).
fn alias(cli: &Cli) -> Option<String> {
    cli.me.clone().or_else(|| std::env::var("DIT_ME").ok())
}
