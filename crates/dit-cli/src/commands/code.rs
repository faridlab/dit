//! `dit code`: the code map — refresh it to HEAD, then answer from the index.

use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;

use dit_core::{Dit, DitError};

use super::{me_for, workspace_dir};
use crate::cli::{CodeCmd, HookCmd, MapCmd};

/// `dit code …`: refresh the map to HEAD, then answer from the index.
pub(crate) fn code(cmd: CodeCmd, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    let cwd = workspace_dir()?;
    if let CodeCmd::Hook { cmd } = &cmd {
        return code_hooks(cmd, &cwd);
    }
    let mut dit = Dit::open_code(&cwd)?;
    if matches!(cmd, CodeCmd::Refresh { full: true }) {
        dit.invalidate_code_map()?;
    }
    let report = dit.refresh_code()?;
    for problem in &report.problems {
        eprintln!("{problem}");
    }
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    for note in &report.notes {
        println!("note: {note}");
    }
    if report.roots == 0 {
        println!(
            "no code roots registered — add one under `code:` in .dit/config.yaml, e.g.\n  code:\n    - {{ id: web, include: [\"src/**\"] }}"
        );
        return Ok(ExitCode::SUCCESS);
    }
    // One root: the prefix says nothing, and every line of every answer
    // would pay for it.
    let single = report.roots == 1;
    let at = |root: &str, path: &str| {
        if single {
            path.to_owned()
        } else {
            format!("{root}:{path}")
        }
    };
    match cmd {
        // Answered above, before the map is opened.
        CodeCmd::Hook { .. } => {}
        CodeCmd::Check => return code_check(&dit),
        CodeCmd::Api { all } => print_code_api(&dit.code_api()?, all),
        CodeCmd::Map {
            cmd: MapCmd::Confirm { map },
        } => {
            let me = me_for(&dit, explicit);
            let pins = dit.code_map_confirm(&map, &me)?;
            let said: Vec<String> = pins
                .iter()
                .map(|(root, c)| format!("{root} at {}", &c[..7.min(c.len())]))
                .collect();
            println!("confirmed map {map}: {}", said.join(", "));
        }
        CodeCmd::Refresh { .. } => {
            println!(
                "{} root(s), {} file(s): {} parsed, {} from cache, {} removed, {} unresolved import(s), {} package import(s)",
                report.roots,
                report.files,
                report.parsed,
                report.reused,
                report.removed,
                report.unresolved,
                report.packages
            );
        }
        CodeCmd::Uses {
            name,
            calls: show_calls,
        } => print_code_uses(&dit.code_uses(&name)?, show_calls, &at),
        CodeCmd::Users { name } => {
            let users = dit.code_users(&name)?;
            if users.is_empty() {
                println!("nothing indexed uses `{name}`");
            }
            for u in &users {
                let via = u
                    .via
                    .as_deref()
                    .map(|v| format!("  via {v}"))
                    .unwrap_or_default();
                println!("{}:{}{via}", at(&u.root, &u.path), u.line);
            }
            println!("{} user(s)", users.len());
        }
        CodeCmd::Path { from, to } => {
            let chain = dit.code_path(&from, &to)?;
            if chain.is_empty() {
                println!("no import chain from `{from}` to `{to}`");
            } else {
                println!("{}", chain.join("\n  → "));
            }
        }
        CodeCmd::Explain { name } => {
            let e = dit.code_explain(&name)?;
            let what = e
                .symbol
                .as_deref()
                .map(|s| format!("{s} in "))
                .unwrap_or_default();
            println!("{what}{}", at(&e.root, &e.path));
            if e.generated {
                println!("  GENERATED — never the place to edit; change its source and regenerate");
            }
            if !e.defines.is_empty() {
                println!("  exports {}", e.defines.join(", "));
            }
            println!(
                "  imports {} module(s); used by {} file(s)",
                e.imports,
                e.users.len()
            );
            for u in e.users.iter().take(10) {
                println!("    {}", at(&u.root, &u.path));
            }
        }
        CodeCmd::Hubs {
            root,
            limit,
            generated,
        } => {
            for h in dit.code_hubs(root.as_deref(), limit, generated)? {
                println!("{:>5}  {}", h.users, at(&h.root, &h.path));
            }
        }
        CodeCmd::Where { words, limit } => {
            let text = words.join(" ");
            let hits = dit.code_where(&text, limit)?;
            if hits.is_empty() {
                println!("nothing indexed matches `{text}`");
            }
            for h in &hits {
                let line = h
                    .symbols
                    .first()
                    .map_or(String::new(), |(_, l)| format!(":{l}"));
                let names: Vec<&str> = h.symbols.iter().take(4).map(|(n, _)| n.as_str()).collect();
                let more = h.symbols.len().saturating_sub(4);
                let tail = if more > 0 {
                    format!(" +{more}")
                } else {
                    String::new()
                };
                let generated = if h.generated { " [generated]" } else { "" };
                println!(
                    "{}{line}  {}{tail}{generated}",
                    at(&h.root, &h.path),
                    names.join(", ")
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// How many further calls `dit code uses` names before it counts the rest.
/// `dit code hook install|uninstall`: answered before the map is opened.
fn code_hooks(cmd: &HookCmd, cwd: &Path) -> Result<ExitCode, DitError> {
    let (verb, hooks) = match cmd {
        HookCmd::Install => ("installed in", dit_core::code::install_code_hooks(cwd)?),
        HookCmd::Uninstall => ("removed from", dit_core::code::uninstall_code_hooks(cwd)?),
    };
    if hooks.is_empty() {
        println!("nothing to change — the hooks are already as asked");
    } else {
        println!("background refresh {verb}: {}", hooks.join(", "));
    }
    Ok(ExitCode::SUCCESS)
}

/// `dit code uses`: what a file imports, grouped by where each import
/// lands, and — when asked — what it calls beyond those names.
fn print_code_uses(
    uses: &dit_core::code::CodeUses,
    show_calls: bool,
    at: &dyn Fn(&str, &str) -> String,
) {
    println!("{}", at(&uses.root, &uses.path));
    let braces = |names: &[String]| {
        if names.is_empty() {
            String::new()
        } else {
            format!(" {{{}}}", names.join(", "))
        }
    };
    // Resolved imports by the file they reach — the specifier is how
    // it was spelled, the target is what an agent opens.
    let mut external = Vec::new();
    let mut unresolved = Vec::new();
    for i in &uses.imports {
        let mark = if i.reexport { "re-exports " } else { "" };
        match (&i.target, i.external) {
            (Some(t), _) => println!("  {mark}{t}{}", braces(&i.names)),
            (None, true) => external.push(format!("{}{}", i.specifier, braces(&i.names))),
            (None, false) => unresolved.push(i.specifier.clone()),
        }
    }
    if !external.is_empty() {
        println!("  external: {}", external.join(", "));
    }
    if !unresolved.is_empty() {
        println!("  unresolved: {}", unresolved.join(", "));
    }
    // Calls beyond what the imports already name.
    let imported: HashSet<&str> = uses
        .imports
        .iter()
        .flat_map(|i| i.names.iter().map(String::as_str))
        .collect();
    let mut calls: Vec<&str> = Vec::new();
    for c in &uses.calls {
        if !imported.contains(c.as_str()) && !calls.contains(&c.as_str()) {
            calls.push(c);
        }
    }
    if show_calls && !calls.is_empty() {
        let shown: Vec<&str> = calls.iter().take(MAX_CALLS_SHOWN).copied().collect();
        let more = calls.len().saturating_sub(MAX_CALLS_SHOWN);
        let tail = if more > 0 {
            format!(" +{more} more")
        } else {
            String::new()
        };
        println!("  also calls: {}{tail}", shown.join(", "));
    }
}

const MAX_CALLS_SHOWN: usize = 12;

fn print_code_api(report: &dit_core::ApiReport, all: bool) {
    if report.operations == 0 {
        println!(
            "no spec operations to match against — register a spec under `specs:` and run `dit reindex`"
        );
        return;
    }
    let orphans: Vec<_> = report.orphans().collect();
    let unproven = report.unproven();
    let matched = report.calls.len() - orphans.len();
    println!(
        "{} literal call(s) into {}: {matched} matched, {} orphan; {} operation(s) called and proven nowhere; {} operation(s) with no handler at all",
        report.calls.len(),
        report.roots.iter().map(|r| format!("/{r}")).collect::<Vec<_>>().join(", "),
        orphans.len(),
        unproven.len(),
        report.handlerless.len()
    );
    if !orphans.is_empty() {
        println!("\norphan — no registered spec describes it:");
        for c in &orphans {
            println!("  {}:{}:{}  {}", c.root, c.path, c.line, c.resolved);
        }
    }
    if !report.handlerless.is_empty() {
        println!("\nno handler at all — the spec promises, nothing serves:");
        for o in &report.handlerless {
            println!("  {} {} {} ({})", o.method, o.path, o.operation_id, o.spec);
        }
    }
    if !unproven.is_empty() {
        println!("\ncalled, proven nowhere:");
        // One line per path: the methods sharing it are one seam to prove.
        let mut paths: Vec<(String, String, Vec<String>)> = Vec::new();
        for o in &unproven {
            match paths
                .iter_mut()
                .find(|(s, p, _)| s == &o.spec && p == &o.path)
            {
                Some(entry) => entry.2.push(o.method.clone()),
                None => paths.push((o.spec.clone(), o.path.clone(), vec![o.method.clone()])),
            }
        }
        for (spec, path, methods) in paths {
            println!("  {:<24} {path}  ({spec})", methods.join(","));
        }
    }
    if all {
        println!("\nevery call:");
        for c in &report.calls {
            let ops: Vec<String> = c
                .operations
                .iter()
                .map(|o| {
                    let proven = if o.proven.is_empty() {
                        "unproven".to_owned()
                    } else {
                        format!("proven on {}", o.proven.join(", "))
                    };
                    format!("{} {} ({proven})", o.method, o.path)
                })
                .collect();
            let target = if ops.is_empty() {
                "orphan".to_owned()
            } else {
                ops.join("; ")
            };
            println!(
                "  {}:{}:{}  {}  → {target}",
                c.root, c.path, c.line, c.resolved
            );
        }
    }
    println!(
        "\nread from literals: a path assembled at runtime from variables is not seen, a call is matched by path, not method, and {} literal(s) too generic to name one path were left out",
        report.generic
    );
}

fn code_check(dit: &dit_core::Dit) -> Result<ExitCode, DitError> {
    use dit_core::MapHealth;
    let problems = dit.code_map_problems()?;
    let entries = dit.code_map_report()?;
    if problems.is_empty() && entries.is_empty() {
        println!("no `dit-map` fences yet — see `dit ai spec code`");
        return Ok(ExitCode::SUCCESS);
    }
    let mut failed = false;
    for (map, path, line, problem) in &problems {
        failed = true;
        println!("unreadable  {map}  {path}:{line}\n    {problem}");
    }
    for e in &entries {
        let verdict = match &e.health {
            MapHealth::Holds => "holds".to_owned(),
            MapHealth::Unconfirmed => "unconfirmed".to_owned(),
            MapHealth::Stale { commits } => format!("stale ({commits} commit(s) to the example)"),
            MapHealth::Broken { .. } => {
                failed = true;
                "broken".to_owned()
            }
        };
        println!(
            "{verdict:<11} {}  {}  ({}:{})",
            e.map, e.task, e.path, e.line
        );
        if let MapHealth::Broken { reasons } = &e.health {
            for r in reasons {
                println!("    {r}");
            }
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
