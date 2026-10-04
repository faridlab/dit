//! Issue relations (ADR 0033): every relation an issue has, in both
//! directions, as one read; the neighbourhood around it; and the dependency
//! graph — `blocked_by` and `fed_by` — that paths and hubs walk. Everything is
//! derived at read time from the index: frontmatter relations, and the wiki
//! links indexed from bodies, comments and pages.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use dit_index::DependencyEdge;
use dit_model::{DependencyKind, IssueId, LinkSource, ShortRef, StatusCategory};

use crate::{Dit, DitError};

/// The most issues a neighbourhood draws. Past this the picture stops being
/// a neighbourhood; the reader narrows it with a smaller depth.
const NEIGHBOURHOOD_CAP: usize = 80;

/// One issue as a relation names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueBrief {
    pub id: IssueId,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub status: String,
    /// Done, or ended in an exit status such as cancelled.
    pub finished: bool,
    /// Named by a relation but not in the index — deleted, or never existed.
    pub gone: bool,
}

/// A link the issue makes, from its body or one of its comments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkOut {
    pub from: LinkSource,
    /// The target as written.
    pub target: String,
    /// The issue a short-ref target names, when it names one.
    pub issue: Option<IssueBrief>,
    /// The page a path target names; never opened here.
    pub page: Option<String>,
}

/// A link made to the issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkIn {
    pub from: LinkSource,
    /// The issue whose body or comment holds the link.
    pub issue: Option<IssueBrief>,
    /// The comment holding it, when it is a comment.
    pub comment: Option<IssueId>,
    /// The page holding it, when it is a page.
    pub page: Option<String>,
}

/// Every relation one issue has, both ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRelations {
    pub issue: IssueBrief,
    pub epic: Option<IssueBrief>,
    /// The issues whose epic this is.
    pub children: Vec<IssueBrief>,
    pub blocked_by: Vec<IssueBrief>,
    /// The issues blocked by this one.
    pub blocks: Vec<IssueBrief>,
    pub fed_by: Vec<IssueBrief>,
    /// The issues fed by this one.
    pub feeds: Vec<IssueBrief>,
    pub flows: Vec<String>,
    pub links_out: Vec<LinkOut>,
    pub links_in: Vec<LinkIn>,
}

/// What an edge of the neighbourhood means, read from `from` to `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RelationKind {
    /// `from` is blocked by `to`.
    BlockedBy,
    /// `from` is fed by `to`.
    FedBy,
    /// `to` is `from`'s epic.
    Epic,
    /// `from` links to `to` in its body or a comment.
    Link,
}

/// One edge of the neighbourhood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationEdge {
    pub from: IssueId,
    pub to: IssueId,
    pub kind: RelationKind,
}

/// The issues around one issue, up to a depth, and how they relate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueNeighbourhood {
    pub center: IssueId,
    pub depth: usize,
    pub nodes: Vec<IssueBrief>,
    pub edges: Vec<RelationEdge>,
    /// True when the cap stopped the walk before the depth was reached.
    pub truncated: bool,
}

/// One step of a dependency path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyHop {
    pub issue: IssueBrief,
    /// How this step relates to the one before it; `None` on the first.
    pub kind: Option<DependencyKind>,
    /// True when the previous issue waits on (or is fed by) this one; false
    /// when this one waits on the previous.
    pub waits_on: bool,
}

/// An issue the open work waits on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyHub {
    pub issue: IssueBrief,
    /// Open issues waiting on it through `blocked_by`, directly or through
    /// other open issues.
    pub waiting: usize,
    /// Open issues blocked by it directly.
    pub direct: usize,
    /// Open issues it feeds — counted beside the rank, never in it, because
    /// `fed_by` does not gate (ADR 0020).
    pub feeds: usize,
}

impl Dit {
    /// Every relation `id` has, in both directions: epic and children,
    /// `blocked_by` and what it blocks, `fed_by` and what it feeds, its flows,
    /// and the wiki links it makes and that are made to it.
    pub fn relations(&self, id: &IssueId) -> Result<IssueRelations, DitError> {
        let hit = self
            .index
            .get_issue(id)?
            .ok_or_else(|| DitError::Missing(format!("issue {}", id.short_ref())))?;
        let issue = &hit.issue;
        let edges = self.index.dependency_edges()?;
        let reverse = |kind: DependencyKind| -> Vec<IssueId> {
            edges
                .iter()
                .filter(|e| e.kind == kind && e.on == id.as_str())
                .filter_map(|e| IssueId::parse(&e.issue).ok())
                .collect()
        };
        let briefs = |ids: &[IssueId]| -> Result<Vec<IssueBrief>, DitError> {
            ids.iter().map(|i| self.brief(i)).collect()
        };

        let links_out = self
            .index
            .links_from_issue(id)?
            .into_iter()
            .map(|l| {
                let issue = self.link_target(&l.target)?;
                let page = issue
                    .is_none()
                    .then(|| l.target.clone())
                    .filter(|_| !is_short_ref(&l.target));
                Ok(LinkOut {
                    from: l.source_kind,
                    target: l.target,
                    issue,
                    page,
                })
            })
            .collect::<Result<Vec<_>, DitError>>()?;
        let own = id.as_str();
        let links_in = self
            .index
            .links_to(id.short_ref().as_str())?
            .into_iter()
            .filter(|l| l.issue_id.as_deref() != Some(own))
            .map(|l| {
                let owner = match l.issue_id.as_deref().map(IssueId::parse) {
                    Some(Ok(owner)) => Some(self.brief(&owner)?),
                    _ => None,
                };
                Ok(LinkIn {
                    from: l.source_kind,
                    issue: owner,
                    comment: (l.source_kind == LinkSource::Comment)
                        .then(|| IssueId::parse(&l.source).ok())
                        .flatten(),
                    page: (l.source_kind == LinkSource::Doc).then_some(l.source),
                })
            })
            .collect::<Result<Vec<_>, DitError>>()?;

        Ok(IssueRelations {
            issue: self.brief(id)?,
            epic: issue.epic.as_ref().map(|e| self.brief(e)).transpose()?,
            children: briefs(&self.index.epic_children(id)?)?,
            blocked_by: briefs(&issue.blocked_by)?,
            blocks: briefs(&reverse(DependencyKind::BlockedBy))?,
            fed_by: briefs(&issue.fed_by)?,
            feeds: briefs(&reverse(DependencyKind::FedBy))?,
            flows: issue.flows.clone(),
            links_out,
            links_in,
        })
    }

    /// The issues around `id` out to `depth` hops (1 to 3), across every
    /// relation kind, with the edges between them. Pages are not nodes; a
    /// page's links show in [`Dit::relations`].
    pub fn related(&self, id: &IssueId, depth: usize) -> Result<IssueNeighbourhood, DitError> {
        let depth = depth.clamp(1, 3);
        let center = self.brief(id)?;
        if center.gone {
            return Err(DitError::Missing(format!("issue {}", id.short_ref())));
        }
        let mut seen: BTreeSet<IssueId> = BTreeSet::from([*id]);
        let mut nodes = vec![center];
        let mut edges: BTreeSet<(IssueId, IssueId, RelationKind)> = BTreeSet::new();
        let mut frontier = vec![*id];
        let mut truncated = false;
        for _ in 0..depth {
            let mut next = Vec::new();
            for at in &frontier {
                for (from, to, kind) in self.edges_around(at)? {
                    edges.insert((from, to, kind));
                    let other = if from == *at { to } else { from };
                    if seen.contains(&other) {
                        continue;
                    }
                    if seen.len() >= NEIGHBOURHOOD_CAP {
                        truncated = true;
                        continue;
                    }
                    seen.insert(other);
                    nodes.push(self.brief(&other)?);
                    next.push(other);
                }
            }
            frontier = next;
        }
        Ok(IssueNeighbourhood {
            center: *id,
            depth,
            nodes,
            edges: edges
                .into_iter()
                .filter(|(from, to, _)| seen.contains(from) && seen.contains(to))
                .map(|(from, to, kind)| RelationEdge { from, to, kind })
                .collect(),
            truncated,
        })
    }

    /// The shortest chain of dependencies between two issues, whichever way
    /// it runs, or `None` when they are not connected. Follows `blocked_by`
    /// and `fed_by` only — a link is a mention, not a dependency.
    pub fn dependency_path(
        &self,
        from: &IssueId,
        to: &IssueId,
    ) -> Result<Option<Vec<DependencyHop>>, DitError> {
        let edges = self.index.dependency_edges()?;
        // Undirected adjacency, each step remembering which way it ran.
        let mut adj: HashMap<&str, Vec<(&str, DependencyKind, bool)>> = HashMap::new();
        for e in &edges {
            adj.entry(e.issue.as_str())
                .or_default()
                .push((e.on.as_str(), e.kind, true));
            adj.entry(e.on.as_str())
                .or_default()
                .push((e.issue.as_str(), e.kind, false));
        }
        let start = from.as_str();
        let goal = to.as_str();
        let mut came: HashMap<&str, (&str, DependencyKind, bool)> = HashMap::new();
        let mut visited: HashSet<&str> = HashSet::from([start]);
        let mut queue = VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            if at == goal {
                break;
            }
            for &(next, kind, waits_on) in adj.get(at).map(Vec::as_slice).unwrap_or(&[]) {
                if visited.insert(next) {
                    came.insert(next, (at, kind, waits_on));
                    queue.push_back(next);
                }
            }
        }
        if !visited.contains(goal) {
            return Ok(None);
        }
        let mut chain: Vec<(&str, Option<(DependencyKind, bool)>)> = vec![(goal, None)];
        let mut at = goal;
        while let Some(&(prev, kind, waits_on)) = came.get(at) {
            if let Some(last) = chain.last_mut() {
                last.1 = Some((kind, waits_on));
            }
            chain.push((prev, None));
            at = prev;
        }
        chain.reverse();
        let mut hops = Vec::with_capacity(chain.len());
        for (raw, step) in chain {
            let id = parse_id(raw)?;
            hops.push(DependencyHop {
                issue: self.brief(&id)?,
                kind: step.map(|(kind, _)| kind),
                waits_on: step.is_some_and(|(_, waits_on)| waits_on),
            });
        }
        Ok(Some(hops))
    }

    /// The open issues the most open work waits on through `blocked_by`,
    /// most first, at most `limit`. A finished issue waits on nothing and
    /// blocks nothing, so it neither ranks nor carries a chain through it.
    pub fn dependency_hubs(&self, limit: usize) -> Result<Vec<DependencyHub>, DitError> {
        let finished: HashSet<String> = self
            .index
            .issue_statuses()?
            .into_iter()
            .filter(|(_, status)| self.is_finished(status))
            .map(|(id, _)| id.as_str().to_owned())
            .collect();
        let edges = self.index.dependency_edges()?;
        let open = |id: &str| !finished.contains(id);
        let mut waiters: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut feeds: HashMap<&str, usize> = HashMap::new();
        for e in &edges {
            if !open(&e.issue) {
                continue;
            }
            match e.kind {
                DependencyKind::BlockedBy => waiters.entry(&e.on).or_default().push(&e.issue),
                DependencyKind::FedBy => *feeds.entry(&e.on).or_default() += 1,
            }
        }
        let mut ranked: Vec<(usize, usize, usize, &str)> = Vec::new();
        for (&hub, direct) in &waiters {
            if !open(hub) {
                continue;
            }
            let mut reached: HashSet<&str> = HashSet::new();
            let mut stack: Vec<&str> = direct.clone();
            while let Some(at) = stack.pop() {
                if at != hub && reached.insert(at) {
                    if let Some(more) = waiters.get(at) {
                        stack.extend(more);
                    }
                }
            }
            ranked.push((
                reached.len(),
                direct.len(),
                feeds.get(hub).copied().unwrap_or(0),
                hub,
            ));
        }
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.3.cmp(b.3)));
        ranked
            .into_iter()
            .take(limit)
            .map(|(waiting, direct, feeds, hub)| {
                Ok(DependencyHub {
                    issue: self.brief(&parse_id(hub)?)?,
                    waiting,
                    direct,
                    feeds,
                })
            })
            .collect()
    }

    /// The edges touching one issue, as (from, to, kind).
    fn edges_around(
        &self,
        id: &IssueId,
    ) -> Result<Vec<(IssueId, IssueId, RelationKind)>, DitError> {
        let mut out = Vec::new();
        let Some(hit) = self.index.get_issue(id)? else {
            return Ok(out);
        };
        let issue = &hit.issue;
        for on in &issue.blocked_by {
            out.push((*id, *on, RelationKind::BlockedBy));
        }
        for on in &issue.fed_by {
            out.push((*id, *on, RelationKind::FedBy));
        }
        if let Some(epic) = issue.epic {
            out.push((*id, epic, RelationKind::Epic));
        }
        for child in self.index.epic_children(id)? {
            out.push((child, *id, RelationKind::Epic));
        }
        for DependencyEdge {
            issue: waiter,
            on,
            kind,
        } in self.index.dependency_edges()?
        {
            if on == id.as_str() {
                let kind = match kind {
                    DependencyKind::BlockedBy => RelationKind::BlockedBy,
                    DependencyKind::FedBy => RelationKind::FedBy,
                };
                out.push((parse_id(&waiter)?, *id, kind));
            }
        }
        for link in self.index.links_from_issue(id)? {
            if let Some(target) = self.link_target(&link.target)? {
                if target.id != *id {
                    out.push((*id, target.id, RelationKind::Link));
                }
            }
        }
        for link in self.index.links_to(id.short_ref().as_str())? {
            if let Some(owner) = link.issue_id.as_deref() {
                let owner = parse_id(owner)?;
                if owner != *id {
                    out.push((owner, *id, RelationKind::Link));
                }
            }
        }
        Ok(out)
    }

    /// One issue as a relation names it; `gone` when the index lacks it.
    fn brief(&self, id: &IssueId) -> Result<IssueBrief, DitError> {
        Ok(match self.index.get_issue(id)? {
            Some(hit) => IssueBrief {
                id: *id,
                short_ref: id.short_ref().as_str().to_owned(),
                number: hit.issue.number,
                finished: self.is_finished(&hit.issue.status),
                title: hit.issue.title,
                status: hit.issue.status,
                gone: false,
            },
            None => IssueBrief {
                id: *id,
                short_ref: id.short_ref().as_str().to_owned(),
                number: None,
                title: id.short_ref().as_str().to_owned(),
                status: String::new(),
                finished: false,
                gone: true,
            },
        })
    }

    /// The issue a link target names: a short ref written exactly, which
    /// resolves through the same lookup every reference uses.
    fn link_target(&self, target: &str) -> Result<Option<IssueBrief>, DitError> {
        if !is_short_ref(target) {
            return Ok(None);
        }
        match self.get(target)? {
            Some(hit) => Ok(Some(self.brief(&hit.issue.id)?)),
            None => Ok(None),
        }
    }

    /// Done, or ended in an exit status (cancelled and the like).
    fn is_finished(&self, status: &str) -> bool {
        self.workflow.exit_statuses().contains(&status)
            || self
                .workflow
                .status(status)
                .is_some_and(|s| s.category == StatusCategory::Done)
    }
}

/// A target spelled as a short ref: seven Crockford characters, upper case,
/// the way the editor writes them.
fn is_short_ref(target: &str) -> bool {
    ShortRef::parse(target).is_ok_and(|s| s.as_str() == target)
}

fn parse_id(raw: &str) -> Result<IssueId, DitError> {
    IssueId::parse(raw).map_err(|e| {
        DitError::Index(dit_index::IndexError::Corrupt(format!(
            "issue id `{raw}`: {e}"
        )))
    })
}
