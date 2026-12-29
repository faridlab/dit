#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Conventions from CLAUDE.md and ARCHITECTURE.md that a machine can hold,
//! so a contributor learns them from a failing test rather than a review.

use std::fs;
use std::path::{Path, PathBuf};

/// The glossary (DESIGN.md Appendix D). Only the synonyms with no
/// legitimate second meaning in this codebase are refused. "Task",
/// "history", "project" and "index" all have one — a background task, git
/// history, a project document, the SQLite index — so they stay a matter for
/// review, not for a scan.
///
/// A word that must not appear, and the glossary term that replaces it.
const FORBIDDEN: &[(&str, &str)] = &[
    ("ticket", "issue"),
    ("slug_id", "short_ref"),
    ("slugid", "short_ref"),
    ("audit_log", "field_events"),
    ("auditlog", "field_events"),
];

/// Everything that ships: Rust sources and the templates and docs bundled
/// into the binaries, and the web app's sources.
const ROOTS: &[&str] = &["crates", "apps/web/src"];
const EXTENSIONS: &[&str] = &["rs", "md", "yaml", "yml", "ts", "tsx", "css", "html"];

fn shipped_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.filter_map(Result::ok) {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| EXTENSIONS.contains(&x))
            {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for root in ROOTS {
        walk(Path::new(root), &mut out);
    }
    out
}

#[test]
fn forbidden_synonyms_never_ship() {
    let mut bad = Vec::new();
    for path in shipped_files() {
        let text = fs::read_to_string(&path).unwrap_or_default();
        for (n, line) in text.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            for (word, term) in FORBIDDEN {
                if lower.contains(word) {
                    bad.push(format!(
                        "{}:{}: `{word}` — the glossary term is `{term}`",
                        path.display(),
                        n + 1
                    ));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "glossary terms only (DESIGN.md Appendix D):\n  {}",
        bad.join("\n  ")
    );
}

#[test]
fn the_scan_reaches_what_ships() {
    // A scan that silently finds nothing would pass forever.
    let files = shipped_files();
    for expected in [
        "crates/dit-core/src/lib.rs",
        "crates/dit-core/templates/default.md",
        "apps/web/src/lib/api.ts",
    ] {
        assert!(
            files.iter().any(|p| p == Path::new(expected)),
            "the glossary scan no longer reaches {expected}"
        );
    }
}

/// `dit-core` is the one public API every delivery crate builds on, so each
/// public function in it says what it does. Test code is exempt.
#[test]
fn every_public_function_in_dit_core_is_documented() {
    let mut files = Vec::new();
    collect_rs(Path::new("crates/dit-core/src"), &mut files);
    assert!(
        files.iter().any(|p| p.ends_with("lib.rs")),
        "the documentation scan no longer reaches dit-core"
    );
    let mut bad = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let production = match text.find("#[cfg(test)]") {
            Some(i) => &text[..i],
            None => &text[..],
        };
        let lines: Vec<&str> = production.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            if !is_public_fn(line) {
                continue;
            }
            // Step over attributes, including ones that span several lines.
            let above = lines[..n].iter().rev().map(|l| l.trim()).find(|l| {
                !(l.starts_with("#[") || l.ends_with(',') || *l == ")]") || l.starts_with("///")
            });
            if !above.is_some_and(|l| l.starts_with("///")) {
                bad.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "public functions in dit-core need a `///` doc comment:\n  {}",
        bad.join("\n  ")
    );
}

/// A save commits the paths it wrote (DESIGN.md §16.3). Committing all of
/// git's index would take in what somebody staged, or undo a commit the index
/// has not caught up with; only `migrate-layout` does it, on a clean tree.
#[test]
fn only_the_layout_migration_commits_the_whole_index() {
    let mut files = Vec::new();
    collect_rs(Path::new("crates/dit-core/src"), &mut files);
    let mut found = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let production = text.split("#[cfg(test)]").next().unwrap_or_default();
        for line in production.lines() {
            if line.contains("repo.commit(") || line.contains(".commit_by(") {
                found.push(format!("{}: {}", path.display(), line.trim()));
            }
        }
    }
    assert!(
        found.len() == 1 && found[0].contains("maintenance.rs"),
        "commit exact paths with `commit_paths` instead:\n  {}",
        found.join("\n  ")
    );
}

fn is_public_fn(line: &str) -> bool {
    let l = line.trim_start();
    [
        "pub fn ",
        "pub const fn ",
        "pub async fn ",
        "pub unsafe fn ",
    ]
    .iter()
    .any(|p| l.starts_with(p))
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}
