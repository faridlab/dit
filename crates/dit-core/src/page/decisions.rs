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
    clip, ConflictKind, DecisionConflict, DecisionItem, DecisionState, LinkedBy, Unreachable,
    NAME_CHARS, TITLE_CHARS,
};
use crate::{Dit, DitError, IssueRelations};

/// The most pages one answer reads.
const MAX_PAGES_READ: usize = 128;
/// Linked pages are read this many at a time, and what supersedes the
/// decisions among them before the next ones: whether a decision stands
/// matters more than what one more note is called.
const PAGES_AT_A_TIME: usize = 16;
/// The most conflicts one answer lists, and the most pages one names; every
/// page in a conflict is still marked.
const MAX_CONFLICTS: usize = 8;
const MAX_CONFLICT_PATHS: usize = 16;
/// The most unread pages one decision names.
const MAX_UNREAD_LINKS: usize = 8;

/// What a page says about itself.
pub(super) struct PageHead {
    pub kind: Option<String>,
    pub title: Option<String>,
    status: Option<String>,
    supersedes: BTreeSet<String>,
    applies_to: Vec<String>,
}

enum PageRead {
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
    left: usize,
}

impl<'a> Pages<'a> {
    /// No page read yet; `None` when nothing is committed to read from.
    pub fn at(dit: &'a Dit, revision: Option<&'a str>) -> Pages<'a> {
        Pages {
            dit,
            revision,
            read: BTreeMap::new(),
            left: MAX_PAGES_READ,
        }
    }

    /// Read the ones not read before, in this order, up to the limit. A git
    /// failure is an error: it must not pass for a page that is not there.
    pub fn read(&mut self, wanted: &[String]) -> Result<(), DitError> {
        let mut fresh: Vec<String> = Vec::new();
        for page in wanted {
            if self.read.contains_key(page) {
                continue;
            }
            // Until it is read, this is what is known of it.
            let read = match self.revision {
                Some(_) => PageRead::NotRead,
                None => PageRead::Unreadable,
            };
            self.read.insert(page.clone(), read);
            fresh.push(page.clone());
        }
        let Some(revision) = self.revision else {
            return Ok(());
        };
        fresh.truncate(self.left);
        self.left -= fresh.len();
        let prefix = self.dit.layout().content_prefix();
        let paths: Vec<String> = fresh.iter().map(|p| format!("{prefix}{p}")).collect();
        let texts = self.dit.repo.texts_at(revision, &paths)?;
        for (page, text) in fresh.into_iter().zip(texts) {
            let read = text.map_or(PageRead::Missing, |text| parse_head(&text));
            self.read.insert(page, read);
        }
        Ok(())
    }

    /// What is known of a page.
    fn get(&self, page: &str) -> &PageRead {
        self.read.get(page).unwrap_or(&PageRead::NotRead)
    }

    /// Why a page cannot be read, and what it says of itself; neither, when
    /// it was past the limit.
    pub fn look(&self, page: &str) -> (Option<Unreachable>, Option<&PageHead>) {
        match self.get(page) {
            PageRead::Read(head) => (None, Some(head)),
            PageRead::NotRead => (None, None),
            PageRead::Missing => (Some(Unreachable::Missing), None),
            PageRead::Unreadable => (Some(Unreachable::Unreadable), None),
        }
    }

    /// The page, when it was read and is a decision.
    fn decision(&self, page: &str) -> Option<&PageHead> {
        match self.get(page) {
            PageRead::Read(head) if head.kind.as_deref() == Some("adr") => Some(head),
            _ => None,
        }
    }

    /// Whether the page exists and nothing is known of what it says.
    fn is_unread(&self, page: &str) -> bool {
        matches!(self.get(page), PageRead::NotRead | PageRead::Unreadable)
    }

    /// How many pages were asked for past the limit.
    pub fn not_read(&self) -> usize {
        self.count(|p| matches!(p, PageRead::NotRead))
    }

    /// How many pages do not parse.
    pub fn unreadable(&self) -> usize {
        self.count(|p| matches!(p, PageRead::Unreadable))
    }

    fn count(&self, of: impl Fn(&PageRead) -> bool) -> usize {
        self.read.values().filter(|p| of(p)).count()
    }
}

fn parse_head(text: &str) -> PageRead {
    let Ok(doc) = dit_parse::Document::parse(text) else {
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
    pub conflicts_omitted: usize,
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
        for link in relations.links_out.iter().filter(|l| l.issue.is_none()) {
            if let Some(page) = page_path(&link.target) {
                linked.entry(page).or_default().insert(LinkedBy::FromIssue);
            }
        }
        for source in relations.links_in.iter().filter_map(|l| l.page.as_ref()) {
            if let Some(page) = self.page_at(source) {
                linked.entry(page).or_default().insert(LinkedBy::FromPage);
            }
        }

        // Every decision found, with the pages linking to it. Whoever
        // supersedes one governs in its place, and may be superseded in turn.
        let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let in_order: Vec<String> = linked.keys().cloned().collect();
        for some in in_order.chunks(PAGES_AT_A_TIME) {
            pages.read(some)?;
            let mut fresh: Vec<String> = some.to_vec();
            while !fresh.is_empty() {
                let mut asked: BTreeSet<String> = BTreeSet::new();
                for page in fresh {
                    if pages.decision(&page).is_some() && !found.contains_key(&page) {
                        let linking = self.pages_linking(&page)?;
                        asked.extend(linking.iter().cloned());
                        found.insert(page, linking);
                    }
                }
                fresh = asked.into_iter().collect();
                pages.read(&fresh)?;
                fresh.retain(|page| {
                    pages
                        .decision(page)
                        .is_some_and(|head| head.supersedes.iter().any(|p| found.contains_key(p)))
                });
                fresh.retain(|page| !found.contains_key(page));
            }
        }

        let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for page in found.keys() {
            graph.entry(page).or_default();
            for old in pages.decision(page).iter().flat_map(|h| &h.supersedes) {
                if found.contains_key(old) {
                    graph.entry(old).or_default().insert(page);
                }
            }
        }
        let (states, mut conflicts) = judge(&graph);
        let conflicts_omitted = conflicts.len().saturating_sub(MAX_CONFLICTS);
        conflicts.truncate(MAX_CONFLICTS);

        let short_ref = id.short_ref();
        let mut items = Vec::new();
        for (page, linking) in &found {
            let Some(head) = pages.decision(page) else {
                continue;
            };
            let unread: Vec<&String> = linking.iter().filter(|p| pages.is_unread(p)).collect();
            let state = match states.get(page.as_str()) {
                Some(state) => *state,
                // Any of these may say it has been replaced.
                None if !unread.is_empty() => DecisionState::Unknown,
                None => DecisionState::Active,
            };
            items.push(DecisionItem {
                path: page.clone(),
                title: head.title.clone().unwrap_or_else(|| page.clone()),
                authored_status: head.status.clone(),
                linked: linked.get(page).map_or_else(
                    || vec![LinkedBy::Successor],
                    |how| how.iter().copied().collect(),
                ),
                applies_to: head.applies_to.iter().any(|t| t == short_ref.as_str()),
                state,
                supersedes: head.supersedes.iter().cloned().collect(),
                superseded_by: graph
                    .get(page.as_str())
                    .map(|by| by.iter().map(|p| (*p).to_owned()).collect())
                    .unwrap_or_default(),
                unread_links_omitted: unread.len().saturating_sub(MAX_UNREAD_LINKS),
                unread_links: unread.into_iter().take(MAX_UNREAD_LINKS).cloned().collect(),
            });
        }
        items.sort_by(|a, b| (a.state, &a.path).cmp(&(b.state, &b.path)));
        Ok(Decisions {
            items,
            conflicts,
            conflicts_omitted,
        })
    }

    /// The other pages that link to `page`, under either spelling.
    fn pages_linking(&self, page: &str) -> Result<BTreeSet<String>, DitError> {
        let mut out = BTreeSet::new();
        for spelling in [page, page.trim_end_matches(".md")] {
            for link in self.index.links_to(spelling)? {
                if link.source_kind == LinkSource::Doc {
                    out.extend(self.page_at(&link.source).filter(|p| p != page));
                }
            }
        }
        Ok(out)
    }
}

/// Judge a supersession graph, given as each page and the pages that supersede
/// it. A page nothing is said against has no state here.
fn judge<'a>(
    superseded_by: &BTreeMap<&'a str, BTreeSet<&'a str>>,
) -> (BTreeMap<&'a str, DecisionState>, Vec<DecisionConflict>) {
    // Everything that supersedes a page, directly or through others.
    let above: BTreeMap<&str, BTreeSet<&str>> = superseded_by
        .keys()
        .map(|page| {
            let direct = |p: &str| superseded_by.get(p).into_iter().flatten().copied();
            let mut seen = BTreeSet::new();
            let mut stack: Vec<&str> = direct(page).collect();
            while let Some(at) = stack.pop() {
                if seen.insert(at) {
                    stack.extend(direct(at));
                }
            }
            (*page, seen)
        })
        .collect();
    let leads = |from: &str, to: &str| above.get(from).is_some_and(|up| up.contains(to));
    // The pages that go round in a cycle with this one, itself included.
    let round = |page: &'a str| -> BTreeSet<&'a str> {
        above
            .get(page)
            .into_iter()
            .flatten()
            .filter(|p| leads(p, page))
            .copied()
            .collect()
    };
    // Where the trail above a page ends: a page nothing supersedes, or a
    // cycle nothing outside it supersedes. More than one end is a conflict,
    // however many steps away each is.
    let is_end = |page: &str| {
        above
            .get(page)
            .is_some_and(|up| up.iter().all(|p| leads(p, page)))
    };
    let ends: BTreeMap<&str, BTreeSet<BTreeSet<&str>>> = above
        .iter()
        .map(|(page, up)| {
            let ends = up.iter().filter(|p| is_end(p));
            let ends = ends.map(|end| match round(end) {
                alone if alone.is_empty() => BTreeSet::from([*end]),
                cycle => cycle,
            });
            (*page, ends.collect())
        })
        .collect();

    let mut states = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for (page, up) in &above {
        if !up.is_empty() {
            states.entry(*page).or_insert(DecisionState::Superseded);
        }
        let cycle = round(page);
        if !cycle.is_empty() {
            states.insert(page, DecisionState::Conflict);
            conflicts.insert(conflict(ConflictKind::Cycle, &cycle, None));
        }
        let Some(rivals) = ends.get(page).filter(|ends| ends.len() > 1) else {
            continue;
        };
        // A page further up with the same ends says it closer to where the
        // trail splits.
        let said_closer = |p: &&str| !leads(p, page) && ends.get(*p) == Some(rivals);
        if !up.iter().any(said_closer) {
            let pages: BTreeSet<&str> = rivals.iter().flatten().copied().collect();
            for page in &pages {
                states.insert(page, DecisionState::Conflict);
            }
            conflicts.insert(conflict(
                ConflictKind::CompetingSuccessors,
                &pages,
                Some((*page).to_owned()),
            ));
        }
    }
    (states, conflicts.into_iter().collect())
}

fn conflict(kind: ConflictKind, pages: &BTreeSet<&str>, over: Option<String>) -> DecisionConflict {
    DecisionConflict {
        kind,
        paths: pages
            .iter()
            .take(MAX_CONFLICT_PATHS)
            .map(|p| (*p).to_owned())
            .collect(),
        paths_omitted: pages.len().saturating_sub(MAX_CONFLICT_PATHS),
        over,
    }
}
