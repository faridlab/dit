//! The workbench (ADR 0023): reading one scenario for editing and the
//! edits that rewrite its fence — steps, requests, names — plus the JSON
//! shape a request body takes in the browser.

use dit_model::{MorseScenario, MorseStep, MorseValue, StepTarget};

use crate::{Dit, DitError};

/// One scenario in full, for a form to edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MorseScenarioDetail {
    pub scenario: MorseScenario,
    pub path: String,
    pub line: usize,
    /// The fence's text as the document holds it.
    pub fence: String,
    /// False when the fence carries a `#` comment: re-serialising it would
    /// drop a person's words, so it is edited in its document instead.
    pub editable: bool,
}

/// One change the Morse screen makes to a scenario (ADR 0027).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScenarioEdit {
    Rename {
        to: String,
    },
    /// `None` clears `env:`.
    SetEnv(Option<String>),
    SetRequires(Vec<String>),
    DeleteStep {
        step: String,
    },
    /// Move a step to position `to` (clamped to the end).
    MoveStep {
        step: String,
        to: usize,
    },
    DuplicateStep {
        step: String,
        as_id: String,
    },
    RenameStep {
        step: String,
        to: String,
    },
}

/// The largest file a body may send (ADR 0027).
pub const MORSE_FILE_MAX_BYTES: usize = 10 * 1024 * 1024;

/// Add a request to `requests:`, or replace the one with its id. The method
/// is stored upper-case, as people write it in a request line.
/// Saving from one step must not redefine a request another step calls:
/// that would change the other step without anyone looking at it.
fn upsert_request(
    s: &mut MorseScenario,
    mut request: dit_model::InlineRequest,
    for_step: Option<&str>,
) -> Result<(), DitError> {
    check_step_id(&request.id)?;
    if let Some(problem) = dit_parse::inline_request_problem(&request.method, &request.path) {
        return Err(DitError::Refuse(format!(
            "request `{}`: {problem}",
            request.id
        )));
    }
    request.method = request.method.trim().to_ascii_uppercase();
    request.path = request.path.trim().to_owned();
    let others: Vec<String> = s
        .steps
        .iter()
        .filter(|st| Some(st.id.as_str()) != for_step)
        .filter(|st| st.operation == StepTarget::Inline(request.id.clone()))
        .map(|st| st.id.clone())
        .collect();
    match s.requests.iter_mut().find(|r| r.id == request.id) {
        Some(existing) if *existing == request => {}
        Some(_) if !others.is_empty() => {
            return Err(DitError::Refuse(format!(
                "request `{}` is also called by step {} — changing it here would change that step too; \
                 give this request another id",
                request.id,
                others.iter().map(|o| format!("`{o}`")).collect::<Vec<_>>().join(", ")
            )))
        }
        Some(existing) => *existing = request,
        None => s.requests.push(request),
    }
    Ok(())
}

/// A scenario name: a lowercase letter, then letters, digits, `_` or `-`.
fn check_scenario_name(name: &str) -> Result<(), DitError> {
    let mut chars = name.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(DitError::Refuse(format!(
            "`{name}` is not a scenario name — start with a lowercase letter, then letters, digits, `-` or `_`"
        )))
    }
}

/// A step id is one word.
fn check_step_id(id: &str) -> Result<(), DitError> {
    if id.is_empty()
        || id
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ',' | '{' | '}' | '[' | ']' | ':' | '#'))
    {
        return Err(DitError::Refuse(format!(
            "`{id}` is not a step id — one word, like `login`"
        )));
    }
    Ok(())
}

/// Refuse a scenario carrying a literal that looks like a real credential —
/// the same judgement `dit doctor`'s `morse-secrets` makes, applied before
/// the commit rather than after it, because git history does not forget.
pub(super) fn refuse_secrets(scenario: &MorseScenario) -> Result<(), DitError> {
    match scenario.suspected_secrets().first() {
        None => Ok(()),
        Some(found) => Err(DitError::Refuse(format!(
            "step `{}`, `{}`: this looks like {} — put the value in {} and write \
             `{{{{name}}}}` here instead",
            found.step,
            found.field,
            found.reason,
            crate::MORSE_LOCAL_PATH
        ))),
    }
}

/// Add to `requires:` every name the chain reads that nothing provides and
/// no step captures anywhere. A name captured by a *later* step is left
/// alone: that is a chain in the wrong order, which `check` reports, and
/// papering over it with an environment variable would hide the mistake.
pub(super) fn require_unbound(scenario: &mut MorseScenario) {
    for unbound in scenario.unbound_variables() {
        if !unbound.captured_later && !scenario.requires.contains(&unbound.name) {
            scenario.requires.push(unbound.name);
        }
    }
}

/// A JSON body, as the Body tab holds it, in the shape a fence stores. Every
/// scalar becomes text, exactly as the fence reader does; which ones go out
/// as numbers is decided when the request is built (`template::to_json`).
pub fn morse_value_from_json(text: &str) -> Result<MorseValue, DitError> {
    dit_parse::parse_json(text)
        .map(|tree| dit_parse::morse_value(&tree))
        .map_err(|e| DitError::Refuse(format!("the body is not JSON: {e}")))
}

/// A fence value as indented JSON for the Body tab. Leaves go through the
/// same rule the sender uses, so what the tab shows as a number is what
/// would be sent as one; a `{{name}}` is shown as written, never filled.
pub fn morse_value_to_json(value: &MorseValue) -> String {
    let mut out = String::new();
    pretty(value, 0, &mut out);
    out
}

fn pretty(value: &MorseValue, depth: usize, out: &mut String) {
    let pad = |n: usize| "  ".repeat(n);
    match value {
        MorseValue::Str(text) => {
            let as_written: dit_morse::template::Vars = dit_model::variables_in(text)
                .into_iter()
                .map(|name| (name.clone(), format!("{{{{{name}}}}}")))
                .collect();
            let leaf = dit_morse::template::to_json(value, &as_written)
                .unwrap_or_else(|_| dit_morse::template::json_string(text));
            out.push_str(&leaf);
        }
        MorseValue::Seq(items) if items.is_empty() => out.push_str("[]"),
        MorseValue::Map(entries) if entries.is_empty() => out.push_str("{}"),
        MorseValue::Seq(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad(depth + 1));
                pretty(item, depth + 1, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            out.push_str(&pad(depth));
            out.push(']');
        }
        MorseValue::Map(entries) => {
            out.push_str("{\n");
            for (i, (key, item)) in entries.iter().enumerate() {
                out.push_str(&pad(depth + 1));
                out.push_str(&dit_morse::template::json_string(key));
                out.push_str(": ");
                pretty(item, depth + 1, out);
                out.push_str(if i + 1 < entries.len() { ",\n" } else { "\n" });
            }
            out.push_str(&pad(depth));
            out.push('}');
        }
    }
}

/// A capture's source as the Capture tab writes it: `$.path`,
/// `header:Name`, or `status`.
pub fn morse_selector(text: &str) -> Option<dit_model::Selector> {
    dit_parse::parse_selector(text)
}

impl Dit {
    /// One scenario, parsed, from the index — the body the indexer stored.
    pub fn morse_scenario(&self, scenario: &str) -> Result<MorseScenarioDetail, DitError> {
        let stored = self.stored_scenario(scenario)?;
        if let Some(problem) = &stored.problem {
            return Err(DitError::Refuse(format!(
                "scenario `{scenario}` does not parse ({}:{}): {problem}",
                stored.path, stored.line
            )));
        }
        let parsed = dit_parse::parse_morse_scenario(&stored.body)
            .map_err(|e| DitError::Refuse(format!("scenario `{scenario}`: {e}")))?;
        Ok(MorseScenarioDetail {
            scenario: parsed,
            editable: !dit_parse::has_comments(&stored.body),
            fence: stored.body,
            path: stored.path,
            line: stored.line,
        })
    }

    /// Save one step: replace the step with the same id, or append it. Any
    /// name the chain now reads that nothing provides is added to
    /// `requires:` — a name, never a value.
    pub fn morse_save_step(
        &mut self,
        scenario: &str,
        step: MorseStep,
        request: Option<dit_model::InlineRequest>,
        author: &str,
    ) -> Result<(), DitError> {
        let id = step.id.clone();
        self.rewrite_scenario(
            scenario,
            author,
            &format!("dit morse: save step {id} of {scenario}"),
            |s| {
                // A request the page typed travels with the step that calls
                // it, so the two land in one commit (ADR 0027).
                if let Some(request) = request {
                    upsert_request(s, request, Some(&id))?;
                }
                match s.steps.iter_mut().find(|x| x.id == id) {
                    Some(existing) => *existing = step,
                    None => s.steps.push(step),
                }
                require_unbound(s);
                Ok(())
            },
        )?;
        Ok(())
    }

    /// One change to a scenario from the screen (ADR 0027), written back
    /// through the fence writer as one commit. Returns the scenario's name
    /// afterwards, which a rename changes.
    pub fn morse_edit_scenario(
        &mut self,
        scenario: &str,
        edit: ScenarioEdit,
        author: &str,
    ) -> Result<String, DitError> {
        let (message, renamed) = match &edit {
            ScenarioEdit::Rename { to } => {
                check_scenario_name(to)?;
                if to != scenario && self.stored_scenario(to).is_ok() {
                    return Err(DitError::Refuse(format!(
                        "a scenario called `{to}` already exists"
                    )));
                }
                self.refuse_if_named(scenario, "renamed")?;
                (
                    format!("dit morse: rename scenario {scenario} to {to}"),
                    Some(to.clone()),
                )
            }
            ScenarioEdit::SetEnv(_) | ScenarioEdit::SetRequires(_) => {
                (format!("dit morse: edit scenario {scenario}"), None)
            }
            ScenarioEdit::DeleteStep { step } => {
                (format!("dit morse: delete step {step} of {scenario}"), None)
            }
            ScenarioEdit::MoveStep { step, .. } => {
                (format!("dit morse: move step {step} of {scenario}"), None)
            }
            ScenarioEdit::DuplicateStep { step, as_id } => (
                format!("dit morse: copy step {step} of {scenario} as {as_id}"),
                None,
            ),
            ScenarioEdit::RenameStep { step, to } => (
                format!("dit morse: rename step {step} of {scenario} to {to}"),
                None,
            ),
        };
        self.rewrite_scenario(scenario, author, &message, move |s| {
            let index_of = |s: &MorseScenario, id: &str| {
                s.steps.iter().position(|x| x.id == id).ok_or_else(|| {
                    DitError::Missing(format!("step `{id}` of scenario `{}`", s.scenario))
                })
            };
            let free = |s: &MorseScenario, id: &str| -> Result<(), DitError> {
                check_step_id(id)?;
                if s.steps.iter().any(|x| x.id == id) {
                    return Err(DitError::Refuse(format!(
                        "a step called `{id}` is already in this scenario"
                    )));
                }
                Ok(())
            };
            match edit {
                ScenarioEdit::Rename { to } => s.scenario = to,
                ScenarioEdit::SetEnv(env) => s.env = env.filter(|e| !e.trim().is_empty()),
                ScenarioEdit::SetRequires(names) => {
                    let mut kept: Vec<String> = Vec::new();
                    for name in names
                        .into_iter()
                        .map(|n| n.trim().to_owned())
                        .filter(|n| !n.is_empty())
                    {
                        if !kept.contains(&name) {
                            kept.push(name);
                        }
                    }
                    s.requires = kept;
                }
                ScenarioEdit::DeleteStep { step } => {
                    let at = index_of(s, &step)?;
                    s.steps.remove(at);
                }
                ScenarioEdit::MoveStep { step, to } => {
                    let at = index_of(s, &step)?;
                    let moved = s.steps.remove(at);
                    let to = to.min(s.steps.len());
                    s.steps.insert(to, moved);
                }
                ScenarioEdit::DuplicateStep { step, as_id } => {
                    let at = index_of(s, &step)?;
                    free(s, &as_id)?;
                    let mut copy = s.steps[at].clone();
                    copy.id = as_id;
                    s.steps.insert(at + 1, copy);
                }
                ScenarioEdit::RenameStep { step, to } => {
                    let at = index_of(s, &step)?;
                    if to != step {
                        free(s, &to)?;
                    }
                    s.steps[at].id = to;
                }
            }
            Ok(())
        })?;
        Ok(renamed.unwrap_or_else(|| scenario.to_owned()))
    }

    /// Take a scenario's fence out of its document, prose left as it was —
    /// unless an issue still names it, whose gate would silently go.
    pub fn morse_delete_scenario(&mut self, scenario: &str, author: &str) -> Result<(), DitError> {
        let detail = self.morse_scenario(scenario)?;
        self.refuse_if_named(scenario, "deleted")?;
        let document = self.read_doc(&detail.path)?;
        let written = dit_parse::remove_morse_fence(&document, scenario).ok_or_else(|| {
            DitError::Refuse(format!(
                "the fence for `{scenario}` is no longer in {}",
                detail.path
            ))
        })?;
        let mut tx = self.transaction(author)?;
        tx.write_doc(&detail.path, &written)?;
        tx.commit(&format!("dit morse: delete scenario {scenario}"))?;
        Ok(())
    }

    /// Issues whose `needs_scenarios` or `proves` names this scenario. A
    /// rename or a delete would leave them pointing at nothing, so both are
    /// refused with the list, not quietly applied.
    fn refuse_if_named(&self, scenario: &str, verb: &str) -> Result<(), DitError> {
        let naming: Vec<String> = self
            .query("", None)?
            .into_iter()
            .filter(|hit| {
                hit.issue.needs_scenarios.iter().any(|n| n == scenario)
                    || hit.issue.proves.iter().any(|n| n == scenario)
            })
            .map(|hit| {
                format!(
                    "{} ({})",
                    hit.issue.title,
                    hit.issue.id.short_ref().as_str()
                )
            })
            .collect();
        if naming.is_empty() {
            return Ok(());
        }
        Err(DitError::Refuse(format!(
            "`{scenario}` cannot be {verb}: {} name{} it in `needs_scenarios` or `proves` — {}",
            naming.len(),
            if naming.len() == 1 { "s" } else { "" },
            naming.join(", ")
        )))
    }

    /// Read a scenario, change it, write its fence back as one commit. The
    /// fence must be editable (no `#` comments) and the result must still be
    /// free of literal secrets.
    fn rewrite_scenario(
        &mut self,
        scenario: &str,
        author: &str,
        message: &str,
        change: impl FnOnce(&mut MorseScenario) -> Result<(), DitError>,
    ) -> Result<(), DitError> {
        let detail = self.morse_scenario(scenario)?;
        if !detail.editable {
            return Err(DitError::Refuse(format!(
                "scenario `{scenario}` carries a comment in its fence ({}:{}); a form would drop \
                 it, so edit this one in the document",
                detail.path, detail.line
            )));
        }
        let mut updated = detail.scenario;
        change(&mut updated)?;
        refuse_secrets(&updated)?;
        let fence = dit_parse::write_morse_scenario(&updated)
            .map_err(|e| DitError::Refuse(format!("scenario `{scenario}`: {e}")))?;
        let document = self.read_doc(&detail.path)?;
        let written =
            dit_parse::replace_morse_fence(&document, scenario, &fence).ok_or_else(|| {
                DitError::Refuse(format!(
                    "the fence for `{scenario}` is no longer in {}",
                    detail.path
                ))
            })?;
        let mut tx = self.transaction(author)?;
        tx.write_doc(&detail.path, &written)?;
        tx.commit(message)?;
        Ok(())
    }

    /// Start a scenario with one step, as a new fence at the end of a
    /// document (created if it does not exist). It is pinned where the spec
    /// stands now, which is what the pin of something just written means.
    #[allow(clippy::too_many_arguments)]
    pub fn morse_create_scenario(
        &mut self,
        doc: &str,
        name: &str,
        spec_id: &str,
        env: Option<&str>,
        step: MorseStep,
        requests: Vec<dit_model::InlineRequest>,
        author: &str,
    ) -> Result<MorseScenario, DitError> {
        if self
            .index
            .morse_scenarios()?
            .iter()
            .any(|s| s.scenario == name)
        {
            return Err(DitError::Refuse(format!(
                "a scenario called `{name}` already exists — scenario names are unique in a workspace"
            )));
        }
        let entry = self.spec_entry(spec_id)?;
        let head = self
            .spec_repo(&entry)
            .map_err(DitError::Refuse)?
            .get()
            .head()
            .map_err(|e| DitError::Refuse(format!("the spec's repo has no HEAD: {e}")))?;
        let mut scenario = MorseScenario {
            scenario: name.to_owned(),
            spec: dit_model::SpecPin {
                id: spec_id.to_owned(),
                commit: head,
            },
            env: env.map(str::to_owned),
            requires: Vec::new(),
            requests: Vec::new(),
            steps: vec![step],
            proven: Vec::new(),
        };
        for request in requests {
            upsert_request(&mut scenario, request, None)?;
        }
        require_unbound(&mut scenario);
        refuse_secrets(&scenario)?;
        let fence = dit_parse::write_morse_scenario(&scenario)
            .map_err(|e| DitError::Refuse(format!("scenario `{name}`: {e}")))?;
        let document = match self.read_doc(doc) {
            Ok(text) => text,
            Err(DitError::Missing(_)) => format!("# {name}\n"),
            Err(other) => return Err(other),
        };
        let mut tx = self.transaction(author)?;
        tx.write_doc(doc, &dit_parse::append_morse_fence(&document, &fence))?;
        tx.commit(&format!("dit morse: new scenario {name}"))?;
        Ok(scenario)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod body_json_tests {
    use super::*;

    #[test]
    fn a_body_survives_the_tab_and_keeps_its_references() {
        let text = "{\n  \"name\": \"Acme, QA\",\n  \"age\": 30,\n  \"id\": \"{{party_id}}\",\n  \"tags\": [\n    \"a\"\n  ],\n  \"meta\": {}\n}";
        let value = morse_value_from_json(text).unwrap();
        assert_eq!(morse_value_to_json(&value), text);
        assert!(morse_value_from_json("{ nope").is_err());
    }
}
