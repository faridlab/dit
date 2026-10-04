//! `dit status`, `doctor`, `reindex`, `install-driver`, `migrate-layout`, `renumber`, `upgrade` and
//! the merge driver entry point.

use std::path::PathBuf;
use std::process::ExitCode;

use dit_core::{DataLayout, DiagnosticLevel, DitError, ReindexMode};

use super::open;
use crate::cli::{LayoutArg, Mode};
use crate::output::print_status;
use crate::upgrade;

pub(crate) fn status() -> Result<ExitCode, DitError> {
    let dit = open()?;
    print_status(&dit);
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn reindex(mode: Mode) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let r = dit.reindex(match mode {
        Mode::All => ReindexMode::All,
        Mode::State => ReindexMode::State,
        Mode::Events => ReindexMode::Events,
    })?;
    println!(
        "indexed {} issues, {} comments, {} events at {} ({} file{} skipped)",
        r.issues,
        r.comments,
        r.events,
        &r.head[..7.min(r.head.len())],
        r.skipped,
        if r.skipped == 1 { "" } else { "s" },
    );
    // Name what was passed over: a committed issue that no command
    // can find is worse than an error, because nothing says it exists.
    for f in &r.skipped_files {
        println!("  skipped {}: {}", f.path, f.reason);
    }
    // The code map (ADR 0025) rides an explicit reindex — never the
    // one every command runs on open, which a first parse would stall.
    if !dit.config().code.is_empty() {
        let code = dit.refresh_code()?;
        println!(
            "code map: {} file(s) in {} root(s), {} parsed",
            code.files, code.roots, code.parsed
        );
        for problem in &code.problems {
            println!("  {problem}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn doctor() -> Result<ExitCode, DitError> {
    let dit = open()?;
    let mut failed = false;
    for d in dit.doctor() {
        let tag = match d.level {
            DiagnosticLevel::Ok => " ok  ",
            DiagnosticLevel::Warn => "WARN ",
            DiagnosticLevel::Error => {
                failed = true;
                "ERROR"
            }
        };
        println!("[{tag}] {}: {}", d.code, d.message);
    }
    // The one diagnostic that is about this binary, not the workspace.
    // Freshness is a warning (never a failure) and an unreachable
    // check is a note — doctor must stay useful offline.
    match upgrade::freshness() {
        upgrade::Freshness::Current { latest } => {
            println!(
                "[ ok  ] version: {} (latest is {latest})",
                env!("CARGO_PKG_VERSION")
            );
        }
        upgrade::Freshness::Behind { current, latest } => {
            println!("[WARN ] version: {current} — latest is {latest}; run 'dit upgrade'");
        }
        upgrade::Freshness::Unknown { current, reason } => {
            println!("[ ok  ] version: {current} (freshness check skipped: {reason})");
        }
    }
    if failed {
        Ok(ExitCode::from(1))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

pub(crate) fn install_driver() -> Result<ExitCode, DitError> {
    let dit = open()?;
    let exe = std::env::current_exe()?;
    dit.install_merge_driver(&exe)?;
    println!("merge driver registered: {}", exe.display());
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn migrate_layout(to: LayoutArg) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let from = dit.layout();
    let target = DataLayout::from(to);
    let report = dit.migrate_layout(target)?;
    println!("layout: {} -> {}", from.as_str(), target.as_str());
    println!(
        "moved {} content root{}, renamed {} legacy issue.md file{}",
        report.roots_moved,
        if report.roots_moved == 1 { "" } else { "s" },
        report.bodies_renamed,
        if report.bodies_renamed == 1 { "" } else { "s" },
    );
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn renumber() -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    match dit.renumber()? {
        0 => println!("every issue already has a number — nothing to do"),
        n => println!(
            "assigned {n} number(s) in creation order, one commit; existing numbers untouched"
        ),
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn merge_driver(
    base: PathBuf,
    ours: PathBuf,
    theirs: PathBuf,
    marker_size: String,
    label: String,
) -> Result<ExitCode, DitError> {
    let args = vec![
        base.to_string_lossy().into_owned(),
        ours.to_string_lossy().into_owned(),
        theirs.to_string_lossy().into_owned(),
        marker_size,
        label,
    ];
    Ok(ExitCode::from(
        u8::try_from(dit_core::run_merge_driver(&args)).unwrap_or(1),
    ))
}

pub(crate) fn upgrade(version: Option<String>, check: bool) -> Result<ExitCode, DitError> {
    if check {
        return match upgrade::check() {
            Ok(line) => {
                println!("{line}");
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("dit upgrade --check: {e}");
                Ok(ExitCode::from(1))
            }
        };
    }
    // No workspace needed: this command is about the binary itself.
    // Its failures are download/verify problems, not workspace
    // errors, so they print and fail the exit code directly.
    match upgrade::upgrade(version.as_deref()) {
        Ok(line) => {
            println!("{line}");
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("dit upgrade: {e}");
            Ok(ExitCode::FAILURE)
        }
    }
}
