//! The `field_events` backfill: walk every commit, diff every issue file
//! against every parent, and report each frontmatter change as an event.
//!
//! The obvious shortcuts here are all wrong in ways that fail silently, which
//! is why this walker looks heavier than "read the log":
//!
//! - **No squashed diffs.** One `git diff old new` spanning N commits turns
//!   three status changes into one event, and every cycle-time number built
//!   on top becomes fiction. So the walk is per commit.
//! - **Merge commits diff against *every* parent.** A merge's tree equals
//!   each parent's tree plus that side's resolutions; diffing only against
//!   the first parent would attribute the other side's work to nobody, and
//!   the merge driver's decisions — the changes most worth auditing — would
//!   produce zero events. Per-parent diffs can describe the same change
//!   twice; the event table's uniqueness key includes `parent_sha`, so a
//!   re-run never doubles anything.
//! - **Events key to the issue id, never the path.** Folders move (`dit
//!   archive`, refactors), and a path-keyed history loses everything before
//!   the move.
//! - **The root commit diffs against the empty tree**, so file creation is
//!   an event like any other, with an empty `parent_sha`.
//!
//! Events come back oldest-first in topological commit order; the index
//! stamps them with `seq` in exactly the order received, which is what makes
//! a rebuild reproduce the same numbering.

use dit_model::{looks_like_issue_body, DataLayout, EventSource, FieldEvent};
use dit_parse::frontmatter::{Document, Value};

use crate::git::{Repo, VcsError};

/// The empty tree object's sha is a fixed constant for structural reasons
/// (every git computes it the same way), which makes it a usable "diff from
/// nothing" base for root commits.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Walk commits reachable from HEAD (optionally only those after `since`,
/// exclusive — pass the previously recorded watermark) and produce one event
/// per changed frontmatter field per parent diff.
///
/// `layout` decides which paths are DIT data (ADR 0005): it narrows the diff
/// to the roots this workspace actually uses and classifies issue bodies by
/// shape, so `README.md` bodies under `issues/` are read and doc pages are
/// not. The layout is injected — this crate never reads config itself.
pub fn walk_field_events(
    repo: &Repo,
    since: Option<&str>,
    layout: DataLayout,
) -> Result<Vec<FieldEvent>, VcsError> {
    let range = match since {
        Some(watermark) => format!("{watermark}..HEAD"),
        None => "HEAD".to_owned(),
    };
    // %x00 separates fields: shas and dates never contain it, and an author
    // name with spaces stays one field. The last field is the Dit-Author
    // trailer — the DIT alias the transaction stamped into the commit message
    // — preferred over %an because git's configured identity is machine-level
    // ("DIT Test", "farid@laptop") and tells you nothing about who clicked.
    // Topo order (not date order) makes the sequence deterministic regardless
    // of clock skew; --reverse turns newest-first into oldest-first so seq
    // counts up through history.
    let out = repo.git(&[
        "log",
        "--topo-order",
        "--reverse",
        "--format=%H%x00%P%x00%an%x00%aI%x00%(trailers:key=Dit-Author,valueonly)",
        "--end-of-options",
        &range,
    ])?;
    let commits: Vec<&str> = out.lines().collect();

    // One entry per parent diff, in the order the events must come out.
    let mut diffs = Vec::new();
    for line in commits {
        // The trailer field ends with its own newline, so a commit without
        // one simply leaves the field empty. Splitting on all separators is
        // safe: nothing before the trailer ever contains %x00.
        let parts: Vec<&str> = line.split('\u{0}').collect();
        if parts.len() < 5 {
            continue;
        }
        let sha = parts[0];
        let parents = parts[1].trim();
        let trailer = parts[4].trim();
        let author = if trailer.is_empty() {
            parts[2]
        } else {
            trailer
        };
        let date = parts[3];
        let bases: Vec<&str> = if parents.is_empty() {
            vec![EMPTY_TREE]
        } else {
            parents.split_whitespace().collect()
        };
        for base in bases {
            diffs.push(ParentDiff {
                sha,
                base,
                author,
                date,
            });
        }
    }

    let mut events = Vec::new();
    for batch in diffs.chunks(DIFFS_PER_BATCH) {
        walk_batch(repo, batch, &mut events, layout)?;
    }
    Ok(events)
}

/// How many parent diffs are asked of git at once: few processes, without
/// holding every revision of every file in memory together.
const DIFFS_PER_BATCH: usize = 500;

/// One commit to diff against one of its parents, and who and when to
/// attribute what is found.
struct ParentDiff<'a> {
    sha: &'a str,
    base: &'a str,
    author: &'a str,
    date: &'a str,
}

/// One issue file that a parent diff touched, by the blob on each side;
/// `None` for a side the file does not exist on.
struct Change {
    diff: usize,
    old: Option<String>,
    new: Option<String>,
}

/// Diff a batch in one `git diff-tree`, read every revision it names in one
/// `git cat-file`, and append the events in the order of the batch.
fn walk_batch(
    repo: &Repo,
    batch: &[ParentDiff<'_>],
    events: &mut Vec<FieldEvent>,
    layout: DataLayout,
) -> Result<(), VcsError> {
    let changes = changed_issues(repo, batch, layout)?;
    let mut shas: Vec<String> = changes
        .iter()
        .flat_map(|c| [&c.old, &c.new])
        .flatten()
        .cloned()
        .collect();
    shas.sort_unstable();
    shas.dedup();
    let texts = repo.show_texts(&shas)?;
    let text_of = |sha: &Option<String>| {
        let at = shas.binary_search(sha.as_ref()?).ok()?;
        texts.get(at)?.as_deref()
    };
    for change in &changes {
        let of = &batch[change.diff];
        push_field_diff(
            text_of(&change.old),
            text_of(&change.new),
            of.sha,
            base_if_real(of.base),
            of.author,
            of.date,
            events,
        );
    }
    Ok(())
}

/// The issue files each diff of the batch touched.
fn changed_issues(
    repo: &Repo,
    batch: &[ParentDiff<'_>],
    layout: DataLayout,
) -> Result<Vec<Change>, VcsError> {
    // -M notices folder moves and reports them as renames. `--always` answers
    // every input line with its commit id, changed or not, which is what ties
    // each block of output to its place in the batch. The pathspec keeps
    // code-repo commits (Mode C) out of the walk.
    let mut argv = vec![
        "diff-tree",
        "--stdin",
        "--always",
        "--root",
        "-r",
        "-M",
        "--raw",
        "-z",
        "--no-abbrev",
        "--",
    ];
    argv.extend(layout.diff_pathspecs());
    // A commit alone is diffed from nothing (`--root`); a named parent
    // replaces the commit's own, so a merge diffs against one side at a time.
    let input = batch
        .iter()
        .map(|d| match base_if_real(d.base) {
            "" => format!("{}\n", d.sha),
            base => format!("{} {base}\n", d.sha),
        })
        .collect();
    let out = repo.run_fed(&argv, input)?;

    let mut answered = 0usize;
    let mut changes = Vec::new();
    // NUL-separated, so no path arrives quoted: a commit id per diff, then per
    // file `:<old mode> <new mode> <old sha> <new sha> <status>`, its path, and
    // for a rename or copy the new path.
    let out = String::from_utf8_lossy(&out);
    let mut fields = out.split('\0').filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        let Some(raw) = field.strip_prefix(':') else {
            answered += 1;
            continue;
        };
        let meta: Vec<&str> = raw.split(' ').collect();
        let [_, _, old_sha, new_sha, status] = meta[..] else {
            continue;
        };
        let Some(old_path) = fields.next() else {
            continue;
        };
        let new_path = if status.starts_with('R') || status.starts_with('C') {
            fields.next().unwrap_or(old_path)
        } else {
            old_path
        };
        if !looks_like_issue_body(old_path, layout) && !looks_like_issue_body(new_path, layout) {
            continue;
        }
        // A file appearing or vanishing is handled by the same None-aware
        // field diff: absent → present is a creation event, present → absent
        // a removal.
        let side = |absent: bool, sha: &str| (!absent).then(|| sha.to_owned());
        let Some(diff) = answered.checked_sub(1) else {
            continue;
        };
        changes.push(Change {
            diff,
            old: side(status.starts_with('A') || status.starts_with('C'), old_sha),
            new: side(status.starts_with('D'), new_sha),
        });
    }
    if answered != batch.len() {
        return Err(VcsError::Git {
            args: argv.join(" "),
            stderr: format!("answered {answered} of {} diffs asked for", batch.len()),
        });
    }
    Ok(changes)
}

/// Root-commit diffs name the empty tree, but no such object is recorded in
/// the history — events carry `''` for "no parent", which is also the value
/// the event table's uniqueness contract expects.
fn base_if_real(base: &str) -> &str {
    if base == EMPTY_TREE {
        ""
    } else {
        base
    }
}

/// Compare two revisions of one issue file and append an event per changed
/// frontmatter key. A revision that fails to parse counts as absent; a pair
/// with no `id` on either side contributes nothing — a half-written
/// historical file has no identity to attribute events to.
fn push_field_diff(
    old_text: Option<&str>,
    new_text: Option<&str>,
    sha: &str,
    parent_sha: &str,
    author: &str,
    date: &str,
    events: &mut Vec<FieldEvent>,
) {
    let old = old_text.and_then(|t| Document::parse(t).ok());
    let new = new_text.and_then(|t| Document::parse(t).ok());
    // A missing side (file created or deleted) behaves as a document with no
    // keys: every field on the other side surfaces as a change to or from
    // nothing. The id may come from either side — a deleted file still owns
    // its history.
    let id = new
        .as_ref()
        .and_then(|d| d.get("id"))
        .or_else(|| old.as_ref().and_then(|d| d.get("id")));
    let Some(Value::Scalar(Some(id))) = id else {
        return;
    };

    let mut keys: Vec<&str> = old.as_ref().map(|d| d.keys()).unwrap_or_default();
    if let Some(new) = &new {
        for key in new.keys() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    for key in keys {
        if key == "id" {
            continue;
        }
        let before = old.as_ref().and_then(|d| d.get(key));
        let after = new.as_ref().and_then(|d| d.get(key));
        if before == after {
            continue;
        }
        events.push(FieldEvent {
            issue_id: id.clone(),
            field: key.to_owned(),
            old_value: before.as_ref().map(value_text),
            new_value: after.as_ref().map(value_text),
            author: author.to_owned(),
            commit_sha: sha.to_owned(),
            parent_sha: parent_sha.to_owned(),
            ts: date.to_owned(),
            source: EventSource::File,
        });
    }
}

/// A display form for a frontmatter value, shared by both sides of every
/// diff so equal values always compare equal.
fn value_text(v: &Value) -> String {
    match v {
        Value::Scalar(Some(s)) => s.clone(),
        Value::Scalar(None) => String::new(),
        Value::Seq(items) => format!("[{}]", items.join(", ")),
        Value::Map(lines) => format!("{{{}\n}}", lines.join("\n")),
    }
}
