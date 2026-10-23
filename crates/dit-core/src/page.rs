//! The context page (proposal Part 2, N4.6): one budgeted read per task —
//! the issue, what waits on it, the decisions that apply, its body, and the
//! code map's best answers for its words. Every cut is said out loud: a
//! budgeted answer that drops something silently is the truncation that made
//! a previous code graph look complete, and exactly what this must not
//! repeat.

use dit_model::LinkSource;

use crate::{Dit, DitError};

/// Tokens are estimated as bytes / 4, the benchmark's rule of thumb — an
/// estimate, the same for every reader, so the budget means the same thing
/// wherever it is spent.
fn tokens(text: &str) -> usize {
    text.len() / 4
}

impl Dit {
    /// The one read a task starts with (proposal Part 2, N4.6): the issue,
    /// its open blockers, the decisions and digests around it, its body, and
    /// the code to read — each section filling `budget` tokens in that
    /// order, and every dropped thing named in the closing line.
    pub fn ai_page(&self, reference: &str, budget: usize) -> Result<String, DitError> {
        let Some(hit) = self.get(reference)? else {
            return Err(DitError::Missing(format!("issue `{reference}`")));
        };
        let issue = &hit.issue;
        let mut page = String::new();
        let mut used = 0;
        let mut cuts: Vec<String> = Vec::new();

        // The header is the one section that always spends first: without
        // the issue's own shape, the rest has nothing to hang on.
        let lane = issue
            .lane
            .as_ref()
            .map(|l| format!(", lane {l}"))
            .unwrap_or_default();
        let people = if issue.assignees.is_empty() {
            String::new()
        } else {
            format!(", {}", issue.assignees.join(", "))
        };
        let header = format!(
            "#{} {} — {}{lane}{people}\n",
            issue.number.map(|n| n.to_string()).unwrap_or_default(),
            issue.title,
            issue.status,
        );
        used += tokens(&header);
        page.push_str(&header);

        // What it waits on — its open questions, the answerer named.
        let exits = self.workflow.exit_statuses();
        let mut blockers = Vec::new();
        for blocker in &issue.blocked_by {
            let Some(other) = self.get(blocker.as_str())? else {
                continue;
            };
            if !exits.contains(&other.issue.status.as_str()) {
                blockers.push(format!(
                    "  {} {} — {}{}\n",
                    other
                        .issue
                        .number
                        .map(|n| format!("#{n}"))
                        .unwrap_or_default(),
                    other.issue.title,
                    other.issue.status,
                    other
                        .issue
                        .lane
                        .as_ref()
                        .map(|l| format!(", lane {l}"))
                        .unwrap_or_default(),
                ));
            }
        }

        // The decisions that apply — ADR pages linking to this issue — and
        // the decisions and digests its own body names.
        let mut decisions = Vec::new();
        let mut digests = Vec::new();
        for link in self.index.links_to(issue.id.short_ref().as_str())? {
            if link.source_kind == LinkSource::Doc {
                if let Some((kind, title)) = self.page_of(&link.source) {
                    if kind == "adr" {
                        decisions.push(format!("  {} — {}\n", link.source, title));
                    }
                }
            }
        }
        for link in self.index.links_from_issue(&issue.id)? {
            // A wiki link names an issue by short ref or a page by its path;
            // only a path is a page.
            if !link.target.contains('/') {
                continue;
            }
            let page_path = &link.target;
            if let Some((kind, title)) = self.page_of(page_path) {
                if kind == "adr" {
                    decisions.push(format!("  {page_path} — {title}\n"));
                } else if kind == "digest" {
                    digests.push(format!("  {page_path} — {title}\n"));
                }
            }
        }

        // The code to read: the map's best answers for the title's words.
        let words: String = issue
            .title
            .split_whitespace()
            .filter(|w| w.len() > 3)
            .collect::<Vec<_>>()
            .join(" ");
        let hits = if words.is_empty() {
            Vec::new()
        } else {
            self.code_where(&words, 5)?
        };
        let mut code = Vec::new();
        for hit in &hits {
            let defines = if hit.symbols.is_empty() {
                String::new()
            } else {
                format!(
                    " (defines {}; {} users)",
                    hit.symbols
                        .iter()
                        .map(|(n, _)| n.as_str())
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(", "),
                    hit.users
                )
            };
            code.push(format!("  {}:{}{}\n", hit.root, hit.path, defines));
        }

        // Sections fill the budget in reading order; one that does not fit
        // is cut whole and counted, never hidden.
        let section = |page: &mut String,
                       used: &mut usize,
                       cuts: &mut Vec<String>,
                       label: &str,
                       items: Vec<String>| {
            if items.is_empty() {
                return;
            }
            let text = format!("{label}:\n{}", items.join(""));
            if *used + tokens(&text) <= budget {
                *used += tokens(&text);
                page.push('\n');
                page.push_str(&text);
            } else {
                cuts.push(format!("{} {label}", items.len()));
            }
        };
        section(&mut page, &mut used, &mut cuts, "waits on", blockers);
        section(
            &mut page,
            &mut used,
            &mut cuts,
            "decisions that apply",
            decisions,
        );
        section(&mut page, &mut used, &mut cuts, "digests", digests);

        // The body fills what remains, line by line — it is the task's own
        // brief, so it gets the leftover budget rather than a whole-or-nothing
        // cut. Whatever does not fit is counted.
        let mut body_lines = Vec::new();
        for line in issue.body.lines() {
            let cost = tokens(line) + tokens("\n");
            if used + cost > budget {
                break;
            }
            used += cost;
            body_lines.push(line.to_owned());
        }
        let body_cut = issue.body.lines().count().saturating_sub(body_lines.len());
        if !body_lines.is_empty() {
            page.push('\n');
            page.push_str(&body_lines.join("\n"));
            page.push('\n');
        }
        if body_cut > 0 {
            cuts.push(format!("{body_cut} body lines"));
        }
        section(&mut page, &mut used, &mut cuts, "code to read", code);

        // Never cut silently: whatever the budget dropped is named, with the
        // command that fits it.
        if !cuts.is_empty() {
            page.push_str(&format!(
                "+{} cut: run `dit ai page {reference} --budget {}`\n",
                cuts.join(", "),
                budget * 2
            ));
        }
        Ok(page)
    }

    /// A page's `kind:` and `title:`, when it is a page at all.
    fn page_of(&self, path: &str) -> Option<(String, String)> {
        let text = self.read_doc(path).ok()?;
        let page = dit_parse::Document::parse(&text).ok()?;
        let kind = page.get_str("kind").flatten()?;
        let title = page
            .get_str("title")
            .flatten()
            .unwrap_or_else(|| path.to_owned());
        Some((kind, title))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_is_spent_in_bytes_quarters() {
        assert_eq!(tokens("abcd"), 1);
        assert_eq!(tokens("abc"), 0);
    }
}
