//! The pages around an issue, and what the decisions among them say about
//! each other. Pages are read as committed at the answer's revision, never
//! from the working tree, so a half-written edit is not taken for a decision.
//!
//! Which decision governs comes from the records alone: one page naming
//! another under `## Supersedes`. Where the records do not settle it, that is
//! reported as a conflict for a person to answer — never guessed from dates,
//! file order or comments.

use std::collections::{BTreeMap, BTreeSet};

use dit_model::{DocPath, IssueId, LinkSource};

use super::{
    clip, ConflictKind, DecisionConflict, DecisionItem, DecisionState, LinkedBy, NAME_CHARS,
    TITLE_CHARS,
};
use crate::{Dit, DitError, IssueRelations};

/// Reading a page costs a git process, so one answer reads at most this many.
const MAX_PAGES_READ: usize = 32;
/// The most conflicts one answer lists; every page in one is still marked.
const MAX_CONFLICTS: usize = 8;

/// What a page says about itself.
pub(super) struct PageHead {
    pub kind: Option<String>,
    pub title: Option<String>,
    status: Option<String>,
    supersedes: BTreeSet<String>,
    applies_to: Vec<String>,
}

pub(super) enum PageRead {
    Read(PageHead),
    /// No such page at this revision.
    Missing,
    /// It exists, and its frontmatter does not parse.
    Unreadable,
    /// The limit was reached first, so nothing is known about it.
    NotRead,
}

/// The pages one answer has read, each once.
pub(super) struct Pages<'a> {
    dit: &'a Dit,
    revision: Option<&'a str>,
    read: BTreeMap<String, PageRead>,
}

impl<'a> Pages<'a> {
    /// No page read yet; `None` when nothing is committed to read from.
    pub fn at(dit: &'a Dit, revision: Option<&'a str>) -> Pages<'a> {
        Pages {
            dit,
            revision,
            read: BTreeMap::new(),
        }
    }

    /// The page at this path, read on first use.
    pub fn get(&mut self, page: &str) -> &PageRead {
        if !self.read.contains_key(page) {
            let read = if self.read.len() < MAX_PAGES_READ {
                self.fetch(page)
            } else {
                PageRead::NotRead
            };
            self.read.insert(page.to_owned(), read);
        }
        self.read.get(page).unwrap_or(&PageRead::NotRead)
    }

    /// The page, when it was read and is a decision.
    fn decision(&mut self, page: &str) -> Option<&PageHead> {
        match self.get(page) {
            PageRead::Read(head) if head.kind.as_deref() == Some("adr") => Some(head),
            _ => None,
        }
    }

    /// How many pages were asked for past the limit.
    pub fn not_read(&self) -> usize {
        self.read
            .values()
            .filter(|p| matches!(p, PageRead::NotRead))
            .count()
    }

    fn fetch(&self, page: &str) -> PageRead {
        let Some(revision) = self.revision else {
            return PageRead::Unreadable;
        };
        let prefix = self.dit.layout().content_prefix();
        let Some(text) = self
            .dit
            .repo
            .show_text(&format!("{revision}:{prefix}{page}"))
        else {
            return PageRead::Missing;
        };
        let Ok(doc) = dit_parse::Document::parse(&text) else {
            return PageRead::Unreadable;
        };
        let field = |key: &str, max: usize| doc.get_str(key).flatten().map(|v| clip(&v, max).0);
        PageRead::Read(PageHead {
            kind: field("kind", NAME_CHARS),
            title: field("title", TITLE_CHARS),
            status: field("status", NAME_CHARS),
            supersedes: dit_parse::links_under_heading(doc.body(), "Supersedes")
                .iter()
                .filter_map(|target| page_path(target))
                .collect(),
            applies_to: dit_parse::links_under_heading(doc.body(), "Applies to"),
        })
    }
}

/// The page a link target names. A page is written with or without `.md`; a
/// bare name with no folder is not a path, and names no page for certain.
pub(super) fn page_path(target: &str) -> Option<String> {
    if !target.contains('/') {
        return None;
    }
    let stem = target.strip_suffix(".md").unwrap_or(target);
    let page = DocPath::parse(&format!("{stem}.md")).ok()?;
    Some(page.as_str().to_owned())
}

/// The decisions around an issue, judged.
pub(super) struct Decisions {
    pub items: Vec<DecisionItem>,
    pub conflicts: Vec<DecisionConflict>,
}

impl Dit {
    /// The page a repository path holds. The index knows pages by where the
    /// layout keeps them; people and links name them from the content root.
    pub(super) fn page_at(&self, repo_path: &str) -> Option<String> {
        page_path(repo_path.strip_prefix(self.layout().content_prefix())?)
    }

    /// Every decision page the issue links, that links the issue, or that
    /// supersedes one of those, each once.
    pub(super) fn decisions_around(
        &self,
        id: &IssueId,
        relations: &IssueRelations,
        pages: &mut Pages<'_>,
    ) -> Result<Decisions, DitError> {
        let mut linked: BTreeMap<String, BTreeSet<LinkedBy>> = BTreeMap::new();
        for target in relations.links_out.iter().filter_map(|l| l.page.as_ref()) {
            if let Some(page) = page_path(target) {
                linked.entry(page).or_default().insert(LinkedBy::FromIssue);
            }
        }
        for source in relations.links_in.iter().filter_map(|l| l.page.as_ref()) {
            if let Some(page) = self.page_at(source) {
                linked.entry(page).or_default().insert(LinkedBy::FromPage);
            }
        }
        linked.retain(|page, _| pages.decision(page).is_some());

        // Whoever supersedes one of these governs in its place, and may be
        // superseded in turn.
        let mut to_check: Vec<String> = linked.keys().cloned().collect();
        while let Some(page) = to_check.pop() {
            for successor in self.successors(&page, pages)? {
                if !linked.contains_key(&successor) {
                    linked.insert(successor.clone(), BTreeSet::from([LinkedBy::Successor]));
                    to_check.push(successor);
                }
            }
        }

        let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for page in linked.keys() {
            graph.entry(page.clone()).or_default();
            if let Some(head) = pages.decision(page) {
                for old in head.supersedes.iter().filter(|p| linked.contains_key(*p)) {
                    graph.entry(old.clone()).or_default().insert(page.clone());
                }
            }
        }
        let (states, conflicts) = judge(&graph);

        let short_ref = id.short_ref();
        let mut items = Vec::new();
        for (page, linked) in linked {
            let Some(head) = pages.decision(&page) else {
                continue;
            };
            items.push(DecisionItem {
                title: head.title.clone().unwrap_or_else(|| page.clone()),
                authored_status: head.status.clone(),
                linked: linked.into_iter().collect(),
                applies_to: head.applies_to.iter().any(|t| t == short_ref.as_str()),
                state: states.get(&page).copied().unwrap_or(DecisionState::Active),
                supersedes: head.supersedes.iter().cloned().collect(),
                superseded_by: graph
                    .get(&page)
                    .map(|by| by.iter().cloned().collect())
                    .unwrap_or_default(),
                path: page,
            });
        }
        items.sort_by(|a, b| (a.state, &a.path).cmp(&(b.state, &b.path)));
        Ok(Decisions { items, conflicts })
    }

    /// The decision pages naming `page` under `## Supersedes`.
    fn successors(&self, page: &str, pages: &mut Pages<'_>) -> Result<Vec<String>, DitError> {
        let mut out = Vec::new();
        for spelling in [page, page.trim_end_matches(".md")] {
            for link in self.index.links_to(spelling)? {
                if link.source_kind != LinkSource::Doc {
                    continue;
                }
                let Some(source) = self.page_at(&link.source) else {
                    continue;
                };
                if pages
                    .decision(&source)
                    .is_some_and(|head| head.supersedes.contains(page))
                {
                    out.push(source);
                }
            }
        }
        Ok(out)
    }
}

/// Judge every page of a supersession graph, given as each page and the pages
/// that supersede it.
fn judge(
    superseded_by: &BTreeMap<String, BTreeSet<String>>,
) -> (BTreeMap<String, DecisionState>, Vec<DecisionConflict>) {
    let direct = |page: &str| superseded_by.get(page).into_iter().flatten();
    // Everything that supersedes a page, directly or through others.
    let above = |page: &str| {
        let mut seen: BTreeSet<&String> = BTreeSet::new();
        let mut stack: Vec<&String> = direct(page).collect();
        while let Some(at) = stack.pop() {
            if seen.insert(at) {
                stack.extend(direct(at));
            }
        }
        seen
    };
    let mut states = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for (page, by) in superseded_by {
        let above_page = above(page);
        if above_page.contains(page) {
            states.insert(page.clone(), DecisionState::Conflict);
            conflicts.insert(DecisionConflict {
                kind: ConflictKind::Cycle,
                paths: above_page
                    .into_iter()
                    .filter(|other| above(other).contains(page))
                    .cloned()
                    .collect(),
                over: None,
            });
        } else if !by.is_empty() {
            states.insert(page.clone(), DecisionState::Superseded);
        }
        // Two records replacing the same one, neither replaced itself.
        let standing: Vec<String> = by
            .iter()
            .filter(|p| direct(p).next().is_none())
            .cloned()
            .collect();
        if standing.len() > 1 {
            for page in &standing {
                states.insert(page.clone(), DecisionState::Conflict);
            }
            conflicts.insert(DecisionConflict {
                kind: ConflictKind::CompetingSuccessors,
                paths: standing,
                over: Some(page.clone()),
            });
        }
    }
    (states, conflicts.into_iter().take(MAX_CONFLICTS).collect())
}
