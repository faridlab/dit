//! `dit status`, `doctor`, `reindex`, `install-driver`, `migrate-layout`, `renumber`, `upgrade` and
//! the merge driver entry point.

use std::path::PathBuf;
use std::process::ExitCode;

use dit_core::{DataLayout, Diagnostic, DiagnosticLevel, Dit, DitError, ReindexMode};

use super::{ensure_workspace, open, workspace_dir};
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
    ensure_workspace()?;
    // A workspace DIT refuses to open for its cache folder: that is the
    // finding, and nothing else can be looked at until it is repaired.
    let findings = match Dit::cache_problem(&workspace_dir()?)? {
        Some(why) => vec![Diagnostic::error("cache-ignored", why)],
        None => open()?.doctor(),
    };
    let mut failed = false;
    // On a team server, its people's file as well (ADR 0037).
    let team = dit_core::config_dir().map(|dir| dit_core::team::doctor(&dir));
    for d in findings.into_iter().chain(team.unwrap_or_default()) {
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
    let report = dit.migrate_layout(target, "")?;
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

pub(crate) fn renumber_duplicates(dry_run: bool) -> Result<ExitCode, DitError> {
    let mut dit = open()?;
    let plan = if dry_run {
        dit.plan_duplicate_renumber()?
    } else {
        dit.renumber_duplicates()?
    };
    if plan.moves.is_empty() {
        println!("every number is held by one issue — nothing to do");
        return Ok(ExitCode::SUCCESS);
    }
    for m in &plan.moves {
        println!(
            "#{} -> #{}  {}  {}\n    #{} stays with {}  {}",
            m.from,
            m.to,
            m.id.short_ref().as_str(),
            m.title,
            m.from,
            m.keeper.short_ref().as_str(),
            m.keeper_title,
        );
    }
    if !plan.mentions.is_empty() {
        println!(
            "\n{} line(s) name a shared number. Which issue each means cannot be known, \
             so none is rewritten — check them by hand:",
            plan.mentions.len()
        );
        for m in &plan.mentions {
            let text: String = m.text.trim().chars().take(120).collect();
            println!("  {}:{}: {text}", m.path, m.line);
        }
    }
    println!(
        "\nCode repositories and commit messages that say `#N` are not searched.\n{} issue(s) {}",
        plan.moves.len(),
        if dry_run {
            "would get a new number — nothing was written"
        } else {
            "got a new number, one commit"
        }
    );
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

/// `dit upgrade` for a dit Homebrew installed: run `brew upgrade` for it,
/// in the open, and answer with Homebrew's own result.
fn upgrade_through_homebrew(
    who: upgrade::Manager,
    version: Option<&str>,
) -> Result<ExitCode, DitError> {
    let args = who.brew_args();
    let command = format!("brew {}", args.join(" "));
    if let Some(version) = version {
        eprintln!(
            "dit upgrade: Homebrew installs the latest release only, not {version} — run '{command}' for the latest"
        );
        return Ok(ExitCode::FAILURE);
    }
    let Some(brew) = upgrade::homebrew() else {
        eprintln!("dit upgrade: this dit is Homebrew's, but Homebrew is not where it installs itself — run '{command}'");
        return Ok(ExitCode::FAILURE);
    };
    let whose = match who {
        upgrade::Manager::App => "part of DIT.app",
        upgrade::Manager::Formula => "installed by Homebrew",
    };
    eprintln!("dit upgrade: this dit is {whose} — updating through Homebrew ({command})");
    let status = std::process::Command::new(&brew).args(args).status()?;
    Ok(match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    })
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
    // Homebrew installed this dit (DIT.app's, or a formula's): Homebrew
    // updates it, as the menu bar app's Update does (ADR 0032) — replacing
    // the file here would split the install.
    if let Some(who) = std::env::current_exe()
        .ok()
        .and_then(|exe| upgrade::manager(&exe))
    {
        return upgrade_through_homebrew(who, version.as_deref());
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
