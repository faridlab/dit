//! `dit issue`, `list`, `board` and `templates`: reading and changing issues, and parsing the
//! `field=value` patches the CLI takes.

use std::process::ExitCode;

use dit_core::{Dit, DitError, FieldPatch, IssueDraft, IssueKind, Priority};

use super::{me_for, open, read_body_file, resolve};
use crate::cli::{Issue, Templates};
use crate::output::{change, print_board, print_issue, print_list, print_relations, say};

pub(crate) fn list(query: Vec<String>, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    let dit = open()?;
    let me = me_for(&dit, explicit);
    let dql = query.join(" ");
    let hits = dit.query(&dql, Some(&me))?;
    let total = dit.count(&dql, Some(&me))?;
    print_list(&hits);
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    if hits.len() < total {
        println!("{} of {total} issue{}", hits.len(), plural(total));
        // The listing's own page, not a LIMIT the query asked for: say how
        // to see what it left out.
        if !dql.to_ascii_lowercase().contains("limit") {
            println!(
                "a listing shows {} at most — narrow the query, or order it: `dit list ORDER BY updated DESC`",
                hits.len()
            );
        }
    } else {
        println!("{} issue{}", hits.len(), plural(hits.len()));
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn board() -> Result<ExitCode, DitError> {
    let dit = open()?;
    print_board(&dit.board()?);
    Ok(ExitCode::SUCCESS)
}
pub(crate) fn issue(cmd: Issue, explicit: Option<&str>) -> Result<ExitCode, DitError> {
    match cmd {
        Issue::New {
            title,
            kind,
            status,
            priority,
            assignee,
            label,
            estimate,
            body,
            body_file,
            template,
            lane,
            flows,
        } => {
            let title = title.join(" ");
            if title.trim().is_empty() {
                eprintln!("dit: a title is required");
                return Ok(ExitCode::from(2));
            }
            if body.is_some() && body_file.is_some() {
                eprintln!("dit: pass either --body or --body-file, not both");
                return Ok(ExitCode::from(2));
            }
            // A file (or stdin) is the agent's body source: multi-paragraph
            // text without shell quoting, a filled template without an editor.
            let body = match (&body_file, &body) {
                (Some(source), _) => Some(read_body_file(source)?),
                (None, Some(text)) => Some(text.clone()),
                (None, None) => None,
            };
            let mut dit = open()?;
            let me = me_for(&dit, explicit);
            let mut tx = dit.transaction(&me)?;
            let draft = IssueDraft {
                title: title.clone(),
                kind: kind.into(),
                status,
                priority: priority.map(Into::into),
                reporter: Some(me.to_owned()),
                assignees: assignee,
                labels: label,
                epic: None,
                estimate,
                sprint: None,
                due: None,
                start: None,
                blocked_by: vec![],
                fed_by: vec![],
                lane,
                flows,
                body: body.unwrap_or_default(),
                // The number is facade-owned (ADR 0007): numbering policy
                // assigns it inside the transaction, never the caller.
                number: None,
            };
            let id = match template {
                Some(name) => tx.create_issue_from_template(draft, &name)?,
                None => tx.create_issue(draft)?,
            };
            tx.commit(&format!("create {title}"))?;
            // Read the stored issue back for the number the facade assigned;
            // `#N` is the handle a human reads, the short ref the one a
            // script can rely on forever.
            let stored = dit.get(id.as_str())?;
            let short = id.short_ref().as_str().to_owned();
            match stored.and_then(|hit| hit.issue.number) {
                Some(n) => println!("#{n} {short} {title}"),
                None => println!("{short} {title}"),
            }
            Ok(ExitCode::SUCCESS)
        }
        Issue::Related { reference, depth } => super::relations::related(&reference, depth),
        Issue::Path { from, to } => super::relations::path(&from, &to),
        Issue::Hubs { limit } => super::relations::hubs(limit),
        Issue::Context { command } => super::issue_context::context(command, explicit),
        Issue::Show { reference } => {
            let dit = open()?;
            let Some(hit) = dit.get(&reference)? else {
                eprintln!("dit: no issue matches `{reference}`");
                return Ok(ExitCode::from(2));
            };
            let id = hit.issue.id;
            print_issue(&hit);
            print_relations(&dit.relations(&id)?);
            super::issue_context::print_ai_context(&dit, &id)?;
            let comments = dit.comments(&id)?;
            if !comments.is_empty() {
                println!("\n-- comments --");
                for c in &comments {
                    // The id prefix is what `--reply` takes, so it belongs in
                    // the listing — a thread you cannot reference you cannot
                    // answer (§4.4).
                    let handle = &c.id.as_str()[..10];
                    match c.reply_to {
                        Some(parent) => {
                            let parent = &parent.as_str()[..10];
                            println!(
                                "{} {} ({} -> {}):\n  {}",
                                c.author,
                                c.created,
                                handle,
                                parent,
                                c.body.replace('\n', "\n  ")
                            );
                        }
                        None => {
                            println!(
                                "{} {} ({}):\n  {}",
                                c.author,
                                c.created,
                                handle,
                                c.body.replace('\n', "\n  ")
                            );
                        }
                    }
                }
            }
            let history = dit.history(&id, None)?;
            if !history.is_empty() {
                println!("\n-- history --");
                for e in history.iter().rev().take(15).rev() {
                    let (old, new) = (e.old_value.as_deref(), e.new_value.as_deref());
                    say(format_args!(
                        "  {} {}: {}  ({})",
                        &e.ts[..10.min(e.ts.len())],
                        e.field,
                        change(&e.field, old, new, "->", "-"),
                        e.author,
                    ));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Issue::Set {
            reference,
            fields,
            force,
        } => {
            let (mut patch, refs) = match parse_patch(&fields) {
                Ok(p) => p,
                Err(msg) => {
                    eprintln!("dit: {msg}");
                    return Ok(ExitCode::from(2));
                }
            };
            if patch.is_empty() && refs.is_empty() {
                eprintln!("dit: nothing to set");
                return Ok(ExitCode::from(2));
            }
            let mut dit = open()?;
            // Reference-typed values (`epic=`, `blocked_by=`) resolve through
            // the workspace's index after open: `#N` and short refs work, and
            // an ambiguous number is refused naming its candidates (ADR 0018).
            if let Err(msg) = resolve_reference_fields(&dit, &mut patch, refs) {
                eprintln!("dit: {msg}");
                return Ok(ExitCode::from(2));
            }
            let id = resolve(&dit, &reference)?;
            let me = me_for(&dit, explicit);
            let mut tx = dit.transaction(&me)?;
            tx.set_fields_opts(&id, patch, force)?;
            tx.commit(&format!("update {reference}"))?;
            println!("updated {}", id.short_ref().as_str());
            Ok(ExitCode::SUCCESS)
        }
        Issue::Comment {
            reference,
            text,
            reply,
            template,
            body_file,
        } => {
            if !text.is_empty() && body_file.is_some() {
                eprintln!("dit: pass either text or --body-file, not both");
                return Ok(ExitCode::from(2));
            }
            let mut body = text.join(" ");
            if let Some(source) = &body_file {
                // The non-interactive form of `--template`: the skeleton is
                // read with `dit templates show`, filled, and piped back —
                // still refused if it comes back untouched, for the same
                // reason the editor form is.
                let dit = open()?;
                body = read_body_file(source)?;
                if let Some(name) = &template {
                    let Some(path) = dit.template_path(name) else {
                        return Err(DitError::TemplateMissing(name.clone()));
                    };
                    let skeleton = std::fs::read_to_string(&path)?;
                    if body.trim() == skeleton.trim() {
                        eprintln!(
                            "dit: the `{name}` template came back untouched — fill it in, or drop \
                             --template to write freely"
                        );
                        return Ok(ExitCode::from(2));
                    }
                }
            } else if let Some(name) = &template {
                // An evidence report (or any templated comment) is drafted in
                // the editor and posted from what comes back; posting the
                // untouched skeleton would be noise wearing a report's shape.
                if !body.trim().is_empty() {
                    eprintln!("dit: pass either text or --template, not both");
                    return Ok(ExitCode::from(2));
                }
                let dit = open()?;
                let Some(path) = dit.template_path(name) else {
                    return Err(DitError::TemplateMissing(name.clone()));
                };
                let skeleton = std::fs::read_to_string(&path)?;
                let draft = edit_temp_draft(&skeleton)?;
                if draft.trim() == skeleton.trim() {
                    eprintln!(
                        "dit: the `{name}` template came back untouched — fill it in, or drop \
                         --template to write freely"
                    );
                    return Ok(ExitCode::from(2));
                }
                body = draft;
            }
            if body.trim().is_empty() {
                eprintln!("dit: a comment needs text");
                return Ok(ExitCode::from(2));
            }
            let mut dit = open()?;
            let id = resolve(&dit, &reference)?;
            // A reply must name a comment on this very issue — the thread
            // lives on the issue under discussion, nowhere else.
            let parent = match &reply {
                Some(needle) => {
                    let comments = dit.comments(&id)?;
                    let hits: Vec<_> = comments
                        .iter()
                        .filter(|c| {
                            c.id.as_str() == needle || c.id.as_str().starts_with(needle.as_str())
                        })
                        .collect();
                    match hits.as_slice() {
                        [one] => Some(one.id),
                        [] => {
                            eprintln!("dit: no comment on this issue matches `{needle}`");
                            return Ok(ExitCode::from(2));
                        }
                        many => {
                            eprintln!(
                                "dit: `{needle}` matches {} comments — use more of the id",
                                many.len()
                            );
                            return Ok(ExitCode::from(2));
                        }
                    }
                }
                None => None,
            };
            let me = me_for(&dit, explicit);
            let mut tx = dit.transaction(&me)?;
            tx.comment(&id, &me, parent.as_ref(), &body)?;
            tx.commit(&format!("comment on {reference}"))?;
            println!("commented on {}", id.short_ref().as_str());
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Draft a comment in $EDITOR: write `seed` to a temp file, hand it to the
/// editor, return what survives. The file lives in the system temp dir — a
/// draft is scratch, never workspace content — and is written through the
/// sanctioned atomic writer like everything else (invariant I1).
fn edit_temp_draft(seed: &str) -> Result<String, DitError> {
    let path = std::env::temp_dir().join(format!("dit-comment-{}.md", std::process::id()));
    dit_core::atomic::write(&path, seed)?;
    let editor = std::env::var("EDITOR")
        .or_else(|_| std::env::var("VISUAL"))
        .unwrap_or_else(|_| "vi".to_owned());
    let status = std::process::Command::new(&editor).arg(&path).status()?;
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    if !status.success() {
        return Err(DitError::Refuse(format!("editor ({editor}) failed")));
    }
    Ok(text)
}

/// The `templates` subcommand. Templates are plain files: `list` reads the
/// directory the facade seeds, `edit` hands one to $EDITOR. The edit lands
/// as an uncommitted working-tree change the user reviews — same as any
/// other file they edit.
pub(crate) fn templates(cmd: Templates) -> Result<ExitCode, DitError> {
    match cmd {
        Templates::List => {
            let dit = open()?;
            let names = dit.templates();
            if names.is_empty() {
                println!("(no templates in .dit/templates/)");
            } else {
                for name in names {
                    println!("{name}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Templates::Show { name } => {
            // The read side of `edit`: an agent reads the skeleton, fills it,
            // and posts it non-interactively with `--body-file`.
            let dit = open()?;
            let Some(path) = dit.template_path(&name) else {
                return Err(DitError::TemplateMissing(name));
            };
            if !path.is_file() {
                return Err(DitError::TemplateMissing(name));
            }
            print!("{}", std::fs::read_to_string(&path)?);
            Ok(ExitCode::SUCCESS)
        }
        Templates::Edit { name } => {
            let dit = open()?;
            let Some(path) = dit.template_path(&name) else {
                return Err(DitError::TemplateMissing(name));
            };
            let editor = std::env::var("EDITOR")
                .or_else(|_| std::env::var("VISUAL"))
                .unwrap_or_else(|_| "vi".to_owned());
            let status = std::process::Command::new(&editor).arg(&path).status()?;
            if !status.success() {
                eprintln!("dit: editor ({editor}) failed");
                return Ok(ExitCode::from(1));
            }
            println!(
                "edited {} — commit it to share the template",
                path.display()
            );
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Turn `field=value` strings into a patch plus the reference-typed values
/// that still need the workspace to resolve (`epic=`, comma-separated
/// `blocked_by=`, `fed_by=`): `#N` and short refs are accepted there, and an ambiguous
/// number is refused naming its candidates (ADR 0018). Values are validated
/// here so the user gets the name of the offending field, not a store error
/// from deep inside the write path.
/// A reference-typed field value awaiting workspace resolution.
type RefValue = (&'static str, String);

fn parse_patch(fields: &[String]) -> Result<(FieldPatch, Vec<RefValue>), String> {
    let mut patch = FieldPatch::default();
    let mut refs: Vec<(&'static str, String)> = Vec::new();
    for f in fields {
        let (key, value) = f
            .split_once('=')
            .ok_or_else(|| format!("`{f}` is not field=value"))?;
        // `due=` with nothing after it clears an optional field — the same
        // three states the API offers, spelled the shell's way.
        if value.is_empty() {
            let field = match key {
                "priority" => dit_core::ClearableField::Priority,
                "epic" => dit_core::ClearableField::Epic,
                "estimate" => dit_core::ClearableField::Estimate,
                "sprint" => dit_core::ClearableField::Sprint,
                "due" => dit_core::ClearableField::Due,
                "start" => dit_core::ClearableField::Start,
                "lane" => dit_core::ClearableField::Lane,
                "env" => dit_core::ClearableField::Env,
                other => return Err(format!("`{other}` cannot be cleared — give it a value")),
            };
            patch.clear.push(field);
            continue;
        }
        match key {
            "title" => patch.title = Some(value.to_owned()),
            "type" | "kind" => {
                patch.kind = Some(match value {
                    "task" => IssueKind::Task,
                    "bug" => IssueKind::Bug,
                    "story" => IssueKind::Story,
                    "spike" => IssueKind::Spike,
                    "chore" => IssueKind::Chore,
                    other => return Err(format!("`{other}` is not a type")),
                });
            }
            "status" => patch.status = Some(value.to_owned()),
            "priority" => {
                patch.priority = Some(match value {
                    "p0" => Priority::P0,
                    "p1" => Priority::P1,
                    "p2" => Priority::P2,
                    "p3" => Priority::P3,
                    "p4" => Priority::P4,
                    other => return Err(format!("`{other}` is not a priority")),
                });
            }
            "reporter" => patch.reporter = Some(value.to_owned()),
            // Reference-typed: resolve against the index after open.
            "epic" => refs.push(("epic", value.to_owned())),
            "blocked_by" => refs.push(("blocked_by", value.to_owned())),
            "fed_by" => refs.push(("fed_by", value.to_owned())),
            "assignees" => patch.assignees = Some(split_list(value)),
            "flows" => patch.flows = Some(split_list(value)),
            "needs_scenarios" => patch.needs_scenarios = Some(split_list(value)),
            "proves" => patch.proves = Some(split_list(value)),
            "env" => patch.env = Some(value.to_owned()),
            "labels" => patch.labels = Some(split_list(value)),
            "sprint" => patch.sprint = Some(value.to_owned()),
            "due" => patch.due = Some(value.to_owned()),
            "start" => patch.start = Some(value.to_owned()),
            "lane" => patch.lane = Some(value.to_owned()),
            "estimate" => {
                patch.estimate = Some(
                    value
                        .parse()
                        .map_err(|_| format!("`{value}` is not a number"))?,
                );
            }
            other => return Err(format!("unknown field `{other}`")),
        }
    }
    Ok((patch, refs))
}

/// Fill the reference-typed patch fields from their raw `field=value`
/// strings: each `#N`/short-ref/full-id resolves through the workspace.
fn resolve_reference_fields(
    dit: &Dit,
    patch: &mut FieldPatch,
    refs: Vec<(&'static str, String)>,
) -> Result<(), String> {
    for (key, raw) in refs {
        match key {
            "epic" => match dit.resolve(&raw) {
                Ok(id) => patch.epic = Some(id),
                Err(e) => return Err(e.to_string()),
            },
            "blocked_by" | "fed_by" => {
                let mut ids = Vec::new();
                for one in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    match dit.resolve(one) {
                        Ok(id) => ids.push(id),
                        Err(e) => return Err(e.to_string()),
                    }
                }
                if key == "blocked_by" {
                    patch.blocked_by = Some(ids);
                } else {
                    patch.fed_by = Some(ids);
                }
            }
            _ => unreachable!("parse_patch only emits epic, blocked_by and fed_by refs"),
        }
    }
    Ok(())
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
