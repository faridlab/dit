//! Where in the code to read for an issue: what a person wrote down in a
//! `dit-map`, then what the title's words find. A code root that cannot answer
//! is named with the reason, so "nothing found" is never "nothing looked at".

use std::collections::{BTreeMap, BTreeSet};

use dit_model::MapPath;

use super::{
    clip, CodeItem, FollowUp, Locator, Pointer, Purse, Section, Unreachable, MAX_NAMES, NAME_CHARS,
    TITLE_CHARS,
};
use crate::{Dit, DitError, IssueRelations, MapEntryView, MapHealth};

/// The most items of each basis one answer lists.
const MAX_PINNED: usize = 5;
const MAX_TITLE_MATCHES: usize = 5;
/// The most places one map entry points at.
const MAX_LOCATORS: usize = 8;

/// A code root the workspace registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRootView {
    pub id: String,
    /// The linked repository holding it; `None` when it is in the workspace.
    pub repo: Option<String>,
    pub state: CodeRootState,
}

/// Whether the code map can answer for a root here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeRootState {
    Indexed,
    /// Never refreshed, or its checkout is not on this machine.
    NotIndexed,
    /// A team server reads only the workspace itself.
    Confined,
}

/// The code section: its items, and the roots they could have come from.
pub(super) struct CodeSection {
    pub items: Section<CodeItem>,
    pub roots: Vec<CodeRootView>,
    pub roots_omitted: usize,
    pub maps_unreadable: usize,
}

impl Dit {
    pub(super) fn code_section(
        &self,
        mut roots: Vec<CodeRootView>,
        title: &str,
        relations: &IssueRelations,
        purse: &mut Purse,
        command: impl Fn(&[&str]) -> FollowUp,
    ) -> Result<CodeSection, DitError> {
        let any = |state| roots.iter().any(|r| r.state == state);
        let linked = self.pages_around(relations);
        let maps_unreadable = self
            .code_map_problems()?
            .iter()
            .filter(|(_, path, _, _)| self.page_at(path).is_some_and(|p| linked.contains(&p)))
            .count();
        // What mends each gap: `check` names a map's problem.
        let mut mend = Vec::new();
        if maps_unreadable > 0 {
            mend.push(command(&["code", "check"]));
        }
        if any(CodeRootState::NotIndexed) {
            mend.push(command(&["code", "refresh"]));
        }
        let items = if roots.is_empty() {
            Section::unavailable("no_code_roots", mend)
        } else if !any(CodeRootState::Indexed) {
            Section::unavailable("no_indexed_roots", mend)
        } else {
            let words = title_words(title);
            let mut items = self.pinned_items(&linked, &roots)?;
            let mut matches = self.title_matches(&words)?;
            let total = items.len() + matches.len();
            items.truncate(MAX_PINNED);
            matches.truncate(MAX_TITLE_MATCHES);
            items.append(&mut matches);

            let listed = items.len();
            let mut section = purse.fill(items, listed, Vec::new());
            section.total = Some(total);
            section.omitted_limit = total - listed;
            if total > 0 && !words.is_empty() {
                let mut search = vec!["code", "where"];
                search.extend(words.iter().map(String::as_str));
                section.more.push(command(&search));
            }
            section.more.extend(mend);
            section.incomplete =
                maps_unreadable > 0 || roots.iter().any(|r| r.state != CodeRootState::Indexed);
            section
        };
        let roots_omitted = roots.len().saturating_sub(MAX_NAMES);
        roots.truncate(MAX_NAMES);
        for root in &mut roots {
            root.id = clip(&root.id, NAME_CHARS).0;
            root.repo = root.repo.as_deref().map(|r| clip(r, NAME_CHARS).0);
        }
        Ok(CodeSection {
            items,
            roots,
            roots_omitted,
            maps_unreadable,
        })
    }

    /// The pages the issue links, and those that link it.
    fn pages_around(&self, relations: &IssueRelations) -> BTreeSet<String> {
        let out = relations.links_out.iter().filter(|l| l.issue.is_none());
        let named = out.filter_map(|l| super::decisions::page_path(&l.target));
        let back = relations.links_in.iter().filter_map(|l| l.page.as_ref());
        named
            .chain(back.filter_map(|path| self.page_at(path)))
            .collect()
    }

    /// Every registered root and whether it can answer, by id.
    pub(crate) fn code_root_views(&self) -> Result<Vec<CodeRootView>, DitError> {
        let indexed = self.index.code_roots()?;
        let mut roots: Vec<CodeRootView> = self
            .config
            .code
            .iter()
            .map(|root| CodeRootView {
                id: root.id.clone(),
                repo: root.repo.clone(),
                state: if self.confined && root.repo.is_some() {
                    CodeRootState::Confined
                } else if indexed.contains(&root.id) {
                    CodeRootState::Indexed
                } else {
                    CodeRootState::NotIndexed
                },
            })
            .collect();
        roots.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(roots)
    }

    /// The map entries written in a page the issue links, or that links it.
    fn pinned_items(
        &self,
        linked: &BTreeSet<String>,
        roots: &[CodeRootView],
    ) -> Result<Vec<CodeItem>, DitError> {
        let states = root_states(roots);
        let mut items = Vec::new();
        for entry in self.code_map_report()? {
            let Some(page) = self.page_at(&entry.path).filter(|p| linked.contains(p)) else {
                continue;
            };
            items.push(pinned_item(entry, page, &states));
        }
        Ok(items)
    }

    /// The files answering the title's words, best first.
    fn title_matches(&self, words: &[String]) -> Result<Vec<CodeItem>, DitError> {
        Ok(self
            .code_where(&words.join(" "), usize::MAX)?
            .into_iter()
            .map(|hit| {
                let (symbol, line) = hit.symbols.into_iter().next().unzip();
                CodeItem::TitleMatch {
                    target: Pointer::to(Locator::Code {
                        root: hit.root,
                        path: hit.path,
                        symbol,
                        line,
                    }),
                    terms: hit.terms,
                    users: hit.users,
                    generated: hit.generated,
                }
            })
            .collect())
    }
}

/// The state of each root, by its id.
pub(crate) fn root_states(roots: &[CodeRootView]) -> BTreeMap<&str, CodeRootState> {
    roots.iter().map(|r| (r.id.as_str(), r.state)).collect()
}

/// A place somebody named in a code root. It is as reachable as its root:
/// whether a file matches is not looked up.
pub(crate) fn code_pointer(at: &MapPath, states: &BTreeMap<&str, CodeRootState>) -> Pointer {
    Pointer {
        unreachable: match states.get(at.root.as_str()) {
            None => Some(Unreachable::NotRegistered),
            Some(CodeRootState::Indexed) => None,
            Some(CodeRootState::NotIndexed) => Some(Unreachable::NotIndexed),
            Some(CodeRootState::Confined) => Some(Unreachable::Confined),
        },
        locator: Locator::Code {
            root: at.root.clone(),
            path: at.glob.clone(),
            symbol: None,
            line: None,
        },
    }
}

fn pinned_item(
    entry: MapEntryView,
    page: String,
    states: &BTreeMap<&str, CodeRootState>,
) -> CodeItem {
    let named = entry.example.iter().chain(&entry.change);
    let total = named.clone().count();
    let targets: Vec<Pointer> = named
        .filter_map(|written| MapPath::parse(written))
        .take(MAX_LOCATORS)
        .map(|at| code_pointer(&at, states))
        .collect();
    CodeItem::Pinned {
        targets_omitted: total - targets.len(),
        targets,
        never: entry.never,
        why: entry.why,
        map: clip(&entry.map, NAME_CHARS).0,
        task: clip(&entry.task, TITLE_CHARS).0,
        health: match entry.health {
            MapHealth::Holds => "holds",
            MapHealth::Unconfirmed => "unconfirmed",
            MapHealth::Stale { .. } => "stale",
            MapHealth::Broken { .. } => "broken",
        },
        source: Locator::Doc { path: page },
    }
}

/// The words of a title worth searching code for. A leading dash is dropped:
/// the words also go on a command line, where it would make one an option.
fn title_words(title: &str) -> Vec<String> {
    clip(title, TITLE_CHARS)
        .0
        .split_whitespace()
        .map(|w| w.trim_start_matches('-'))
        .filter(|w| w.len() > 3)
        .map(str::to_owned)
        .collect()
}
