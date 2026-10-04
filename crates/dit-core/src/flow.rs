//! The flow diagram (ADR 0019): an orchestration rendered as a graph —
//! issues as nodes, `blocked_by` as edges, stages computed by longest-path
//! layering so every dependency points rightward, lanes as the horizontal
//! bands. Everything here is derived at read time from the index; membership
//! (`flows:` in the frontmatter) is the only authored fact.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use dit_index::IndexedIssue;
use dit_model::{
    ClaimLiveness, FlowGroup, FlowPhase, FlowShape, IssueId, Priority, Readiness, StatusCategory,
};
use time::OffsetDateTime;

use crate::{Dit, DitError};

/// One known flow, by name, with how many issues carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowSummary {
    pub name: String,
    pub issues: usize,
}

/// The whole diagram for one flow (or the union of all of them).
#[derive(Debug, Clone, PartialEq)]
pub struct FlowBoard {
    /// The flow this board renders; None = every flow's members together.
    pub name: Option<String>,
    /// Horizontal bands in draw order; the trailing band is Unlaned.
    pub lanes: Vec<FlowLane>,
    /// The authored columns (ADR 0020), empty when this flow has no fence —
    /// in which case `stage` is the computed longest-path rank, as before.
    pub phases: Vec<FlowPhase>,
    /// Frames inside a lane, spanning a run of phases.
    pub groups: Vec<FlowGroup>,
    /// True when at least one member claims no phase and a trailing
    /// "Unphased" column is therefore drawn.
    pub unphased: bool,
    /// Why the fence could not be used, when there is one and it could not.
    /// The diagram still draws; this is what the screen reports over it.
    pub shape_problem: Option<FlowShapeProblem>,
    /// Number of columns.
    pub stages: usize,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    /// The longest chain (by edge count), root first — the critical path.
    pub main_path: Vec<IssueId>,
}

/// A fence that is there but unreadable. Named rather than swallowed: a
/// typo in one document must never cost someone their diagram, and it must
/// never silently look like "this flow has no phases".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowShapeProblem {
    /// The document the fence lives in.
    pub path: String,
    /// The fence's opening line.
    pub line: usize,
    pub detail: String,
}

/// One horizontal band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowLane {
    /// `None` = the Unlaned band.
    pub id: Option<String>,
    pub label: String,
}

/// One node: the issue's authored facts plus its derived placement and
/// coordination state.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowNode {
    pub id: IssueId,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    /// The issue's type (`task` | `bug` | …) — one of the dimensions the
    /// screen can paint by without any new authored data.
    pub kind: dit_model::IssueKind,
    pub status: String,
    pub status_label: String,
    pub category: Option<StatusCategory>,
    pub priority: Option<Priority>,
    pub lane: Option<String>,
    /// The column this node draws in: the authored phase when the flow has a
    /// fence, otherwise the computed longest-path rank.
    pub stage: usize,
    /// Every phase this issue's labels claim, in label order. More than one
    /// is legal — a merge of two branches produces exactly that — and the
    /// node still draws once, in the earliest.
    pub phases: Vec<String>,
    /// Order within (lane, stage), priority-then-id — the draw row.
    pub row: usize,
    pub readiness: Readiness,
    /// Blockers that are not members of this board. They still gate the
    /// node, but no arrow can draw them, so they are named instead — the
    /// diagram would otherwise show a ready node that nothing can start.
    pub outside_blockers: Vec<FlowOutsideBlocker>,
    pub claim: Option<FlowClaim>,
    /// How many commits have touched this issue. Derived from the recorded
    /// history, never authored: the diagram can show which nodes have real
    /// work behind them without anyone maintaining a link.
    pub commits: usize,
}

/// A blocker the board cannot draw, named so the reader can follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowOutsideBlocker {
    pub id: IssueId,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub status_label: String,
    /// Through the gate already — it no longer holds the node.
    pub satisfied: bool,
    /// Not in the index at all: a dangling reference that needs a human.
    pub gone: bool,
}

/// A claim as the diagram shows it: who holds it and whether it is still
/// worth respecting. The age is computed, never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowClaim {
    pub claimed_by: String,
    pub claimed_at: String,
    pub stale: bool,
}

/// One edge: `from` blocks `to` (the arrow of the flow, left to right).
#[derive(Debug, Clone, PartialEq)]
pub struct FlowEdge {
    pub from: IssueId,
    pub to: IssueId,
    pub disposition: EdgeDisposition,
    /// True for `blocked_by`, false for `fed_by`. A non-gating arrow draws
    /// and may carry a caption, and touches nothing derived — not readiness,
    /// not the stage layering, not the critical path.
    pub gating: bool,
    /// The blocker sits in a *strictly* later column than the issue it
    /// blocks, so the arrow runs against the authored order. Reported, never
    /// refused: both facts are human assertions and the contradiction is the
    /// finding. A dependency inside one phase is not a contradiction.
    pub backward: bool,
    /// What the fence says this arrow means, if it says anything.
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeDisposition {
    /// The blocker is through the gate — work can flow.
    Satisfied,
    /// The blocker is still in flight.
    Unsatisfied,
    /// Cancelled or gone from the index — needs a human, never auto-clears.
    Broken,
}

impl Dit {
    /// Every flow in the workspace, most-populated first. A flow exists
    /// exactly while at least one issue carries its name.
    pub fn flows(&self) -> Result<Vec<FlowSummary>, DitError> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for hit in self.query("", None)? {
            for flow in &hit.issue.flows {
                *counts.entry(flow.clone()).or_default() += 1;
            }
        }
        let mut out: Vec<FlowSummary> = counts
            .into_iter()
            .map(|(name, issues)| FlowSummary { name, issues })
            .collect();
        out.sort_by(|a, b| b.issues.cmp(&a.issues).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// The diagram for one flow, or for the union of every flow when `name`
    /// is None. Terminal issues stay on the board — a diagram tells the whole
    /// story of the orchestration, including what already finished; the UI
    /// dims them.
    pub fn flow_board(&self, name: Option<&str>) -> Result<FlowBoard, DitError> {
        let all = self.query("", None)?;
        let by_id: HashMap<IssueId, &IndexedIssue> = all.iter().map(|h| (h.issue.id, h)).collect();

        // Members of this board.
        let members: Vec<&IndexedIssue> = all
            .iter()
            .filter(|h| match name {
                Some(want) => h.issue.flows.iter().any(|f| f == want),
                None => !h.issue.flows.is_empty(),
            })
            .collect();
        let member_ids: BTreeSet<IssueId> = members.iter().map(|h| h.issue.id).collect();

        let lanes = self.flow_lanes(&members);
        let (mut edges, preds) = self.flow_edges(&members, &member_ids, &by_id);

        let mut ordered: Vec<IssueId> = members.iter().map(|h| h.issue.id).collect();
        ordered.sort();
        let stage = longest_path_stages(&ordered, &preds);
        let computed_stages = stage.values().copied().max().unwrap_or(0).saturating_add(1);

        // The authored shape (ADR 0020). The union of every flow has none by
        // definition — it spans flows, and a column named by one of them
        // would be a claim about the others.
        let shaped = match name {
            Some(name) => self.flow_shape(name)?,
            None => None,
        };
        let shape = shaped.as_ref().and_then(|s| s.shape.clone());
        let shape_problem = shaped.as_ref().and_then(|s| {
            s.problem.as_ref().map(|detail| FlowShapeProblem {
                path: s.path.clone(),
                line: s.line,
                detail: detail.clone(),
            })
        });

        let board = BoardMembers {
            by_id: &by_id,
            member_ids: &member_ids,
        };
        let mut nodes = self.flow_nodes(&members, &board, shape.as_ref(), &stage)?;
        order_rows(&mut nodes, &lanes, &preds);
        mark_backward_edges(&mut edges, &nodes);
        if let Some(shape) = &shape {
            self.caption_edges(&mut edges, shape);
        }
        let main_path = self.main_path(&ordered, &preds, &by_id);

        // With a fence, the columns are the phases plus a trailing Unphased
        // band for members nobody has placed yet — the same courtesy the
        // Unlaned band already extends, and the reason a workspace's first
        // fence does not make most of its issues disappear.
        let unphased = shape
            .as_ref()
            .map(|shape| nodes.iter().any(|n| n.stage >= shape.phases.len()))
            .unwrap_or(false);
        let stages = match &shape {
            Some(shape) => shape.phases.len() + usize::from(unphased),
            None => computed_stages,
        };

        Ok(FlowBoard {
            name: name.map(str::to_owned),
            lanes,
            phases: shape.as_ref().map(|s| s.phases.clone()).unwrap_or_default(),
            groups: shape.as_ref().map(|s| s.groups.clone()).unwrap_or_default(),
            unphased,
            shape_problem,
            stages,
            nodes,
            edges,
            main_path,
        })
    }

    /// Lanes: registry order first (the hint), then any lanes the data
    /// carries that the registry never mentioned, Unlaned always last.
    fn flow_lanes(&self, members: &[&IndexedIssue]) -> Vec<FlowLane> {
        let mut lanes: Vec<FlowLane> = self
            .workflow
            .lanes
            .iter()
            .map(|l| FlowLane {
                id: Some(l.id.clone()),
                label: l.label.clone(),
            })
            .collect();
        let mut data_lanes: BTreeSet<String> = members
            .iter()
            .filter_map(|h| h.issue.lane.clone())
            .collect();
        for lane in &lanes {
            if let Some(id) = &lane.id {
                data_lanes.remove(id);
            }
        }
        for extra in data_lanes {
            lanes.push(FlowLane {
                label: extra.clone(),
                id: Some(extra),
            });
        }
        if members
            .iter()
            .any(|h| h.issue.lane.as_deref().is_none_or(str::is_empty))
        {
            lanes.push(FlowLane {
                id: None,
                label: "Unlaned".into(),
            });
        }
        lanes
    }

    /// The arrows inside the board, and each member's gating predecessors.
    /// A dependency on a non-member is outside: it still gates readiness,
    /// but it does not draw here.
    fn flow_edges(
        &self,
        members: &[&IndexedIssue],
        member_ids: &BTreeSet<IssueId>,
        by_id: &HashMap<IssueId, &IndexedIssue>,
    ) -> (Vec<FlowEdge>, Preds) {
        let satisfying = self
            .workflow
            .gate_statuses(&self.workflow.coordination.readiness.gate);
        let exits = self.workflow.exit_statuses();
        let mut edges = Vec::new();
        let mut preds: Preds = BTreeMap::new();
        for hit in members {
            for blocker in hit
                .issue
                .blocked_by
                .iter()
                .filter(|b| member_ids.contains(b))
            {
                let disposition = match by_id.get(blocker) {
                    Some(blocker) => {
                        let status = blocker.issue.status.as_str();
                        if satisfying.contains(&status) {
                            EdgeDisposition::Satisfied
                        } else if exits.contains(&status) {
                            EdgeDisposition::Broken
                        } else {
                            EdgeDisposition::Unsatisfied
                        }
                    }
                    None => EdgeDisposition::Broken,
                };
                preds.entry(hit.issue.id).or_default().insert(*blocker);
                edges.push(FlowEdge {
                    from: *blocker,
                    to: hit.issue.id,
                    disposition,
                    gating: true,
                    // Both filled in once the columns are known.
                    backward: false,
                    label: None,
                });
            }
        }

        // Non-gating arrows (ADR 0020). They are added after the predecessor
        // map is built, and deliberately never enter it: `preds` is what the
        // stage layering and the critical path read, and a `fed_by` must not
        // move either of them.
        for hit in members {
            for feeder in hit.issue.fed_by.iter().filter(|f| member_ids.contains(f)) {
                edges.push(FlowEdge {
                    from: *feeder,
                    to: hit.issue.id,
                    disposition: EdgeDisposition::Unsatisfied,
                    gating: false,
                    backward: false,
                    label: None,
                });
            }
        }
        (edges, preds)
    }

    /// The nodes, ordered urgent-first. Each one's `row` is left at 0 for
    /// [`order_rows`] to fill once every node's cell is known.
    fn flow_nodes(
        &self,
        members: &[&IndexedIssue],
        board: &BoardMembers<'_>,
        shape: Option<&FlowShape>,
        stage: &HashMap<IssueId, usize>,
    ) -> Result<Vec<FlowNode>, DitError> {
        let commits = self.index.commit_counts()?;
        let now = OffsetDateTime::now_utc();
        let mut members_sorted = members.to_vec();
        members_sorted.sort_by_key(|h| h.issue.priority);
        let mut nodes = Vec::with_capacity(members_sorted.len());
        for hit in &members_sorted {
            let issue = &hit.issue;
            // A fence turns the columns into authored phases; without one
            // the computed rank stands, exactly as it did before ADR 0020.
            let claims: Vec<String> = dit_model::phases_of(&issue.labels)
                .into_iter()
                .map(str::to_owned)
                .collect();
            let st = match shape {
                Some(shape) => shape.column_of(&issue.labels).unwrap_or(shape.phases.len()),
                None => *stage.get(&issue.id).unwrap_or(&0),
            };
            let (readiness, outside) = self.node_readiness(issue, board);
            nodes.push(FlowNode {
                id: issue.id,
                short_ref: issue.id.short_ref().as_str().to_owned(),
                number: issue.number,
                title: issue.title.clone(),
                kind: issue.kind,
                status: issue.status.clone(),
                status_label: self
                    .workflow
                    .status(&issue.status)
                    .map(|s| s.label.clone())
                    .unwrap_or_else(|| issue.status.clone()),
                category: self.workflow.status(&issue.status).map(|s| s.category),
                priority: issue.priority,
                lane: issue.lane.clone(),
                stage: st,
                phases: claims,
                // Filled in by `order_rows`, once every node's cell is known.
                row: 0,
                readiness,
                outside_blockers: outside,
                commits: commits.get(issue.id.as_str()).copied().unwrap_or(0),
                claim: self.flow_claim(issue, now),
            });
        }
        Ok(nodes)
    }

    /// Whether an issue can be picked up, and the blockers that sit outside
    /// the board — which cannot draw an arrow here, so the node carries them
    /// as named context.
    fn node_readiness(
        &self,
        issue: &dit_model::Issue,
        board: &BoardMembers<'_>,
    ) -> (Readiness, Vec<FlowOutsideBlocker>) {
        let satisfying = self
            .workflow
            .gate_statuses(&self.workflow.coordination.readiness.gate);
        let exits = self.workflow.exit_statuses();
        let mut unsatisfied = Vec::new();
        let mut broken = Vec::new();
        let mut outside = Vec::new();
        for blocker in &issue.blocked_by {
            let known = board.by_id.get(blocker);
            let satisfied = known
                .map(|b| satisfying.contains(&b.issue.status.as_str()))
                .unwrap_or(false);
            match known {
                Some(_) if satisfied => {
                    // through the gate
                }
                Some(b) if exits.contains(&b.issue.status.as_str()) => broken.push(*blocker),
                Some(_) => unsatisfied.push(*blocker),
                // A reference the index cannot resolve: it never clears
                // on its own, so it is broken, not merely unsatisfied.
                None => broken.push(*blocker),
            }
            if !board.member_ids.contains(blocker) {
                outside.push(FlowOutsideBlocker {
                    id: *blocker,
                    short_ref: blocker.short_ref().as_str().to_owned(),
                    number: known.and_then(|b| b.issue.number),
                    title: known
                        .map(|b| b.issue.title.clone())
                        .unwrap_or_else(|| blocker.short_ref().as_str().to_owned()),
                    status_label: known
                        .and_then(|b| self.workflow.status(&b.issue.status))
                        .map(|s| s.label.clone())
                        .unwrap_or_else(|| "gone".into()),
                    satisfied,
                    gone: known.is_none(),
                });
            }
        }
        let readiness = match (
            self.workflow
                .status(&issue.status)
                .map(|s| s.category)
                .unwrap_or(StatusCategory::Doing),
            unsatisfied.is_empty() && broken.is_empty(),
        ) {
            (StatusCategory::Todo, true) => Readiness::Ready,
            (StatusCategory::Todo, false) => Readiness::Blocked {
                unsatisfied,
                broken,
            },
            _ => Readiness::NotPickable,
        };
        (readiness, outside)
    }

    /// Who holds the issue, and whether that claim has gone stale.
    fn flow_claim(&self, issue: &dit_model::Issue, now: OffsetDateTime) -> Option<FlowClaim> {
        let ttl = self.workflow.coordination.claim_ttl_minutes;
        match (issue.claimed_by.as_deref(), issue.claimed_at.as_deref()) {
            (Some(by), Some(at)) => Some(FlowClaim {
                claimed_by: by.to_owned(),
                claimed_at: at.to_owned(),
                stale: matches!(
                    dit_model::claim_liveness(Some(by), Some(at), now, ttl),
                    ClaimLiveness::Stale
                ),
            }),
            _ => None,
        }
    }

    /// Arrow captions from the fence. Its two ends are written the way
    /// people write them — `#12` or a short ref — so they resolve through
    /// the same ambiguity-rejecting lookup everything else uses; a pair
    /// that does not resolve is simply not captioned.
    fn caption_edges(&self, edges: &mut [FlowEdge], shape: &FlowShape) {
        for label in &shape.labels {
            let (Ok(from), Ok(to)) = (self.resolve(&label.from), self.resolve(&label.to)) else {
                continue;
            };
            for edge in edges.iter_mut() {
                if edge.from == from && edge.to == to {
                    edge.label = Some(label.text.clone());
                }
            }
        }
    }

    /// Main path: the chain that still has the most work left in it.
    /// Depth alone would nominate a finished chain, which tells the
    /// reader nothing about when this flow lands; the count of nodes that
    /// are neither done nor abandoned does. Ties fall back to the longer
    /// chain, then to the id, so the answer is stable between reads.
    fn main_path(
        &self,
        ordered: &[IssueId],
        preds: &Preds,
        by_id: &HashMap<IssueId, &IndexedIssue>,
    ) -> Vec<IssueId> {
        let exits = self.workflow.exit_statuses();
        let unfinished = |id: &IssueId| -> usize {
            match by_id.get(id) {
                Some(hit) => {
                    let status = hit.issue.status.as_str();
                    let done = exits.contains(&status)
                        || self
                            .workflow
                            .status(status)
                            .map(|s| s.category == StatusCategory::Done)
                            .unwrap_or(false);
                    usize::from(!done)
                }
                None => 0,
            }
        };
        let mut memo: HashMap<IssueId, Chain> = HashMap::new();
        let mut tip: Option<(usize, usize, IssueId)> = None;
        for id in ordered {
            let (remaining, hops, _) = best_chain(*id, preds, &unfinished, &mut memo);
            let candidate = (remaining, hops, *id);
            if tip
                .map(|(r, h, t)| (remaining, hops, id.as_str()) > (r, h, t.as_str()))
                .unwrap_or(true)
            {
                tip = Some(candidate);
            }
        }
        let mut main_path: Vec<IssueId> = Vec::new();
        if let Some((_, _, tip)) = tip {
            let mut cursor = Some(tip);
            let mut guard = 0;
            while let Some(id) = cursor {
                guard += 1;
                if guard > 10_000 {
                    break;
                }
                main_path.push(id);
                cursor = memo.get(&id).and_then(|(_, _, from)| *from);
            }
            main_path.reverse();
        }
        main_path
    }
}

/// Each member's gating predecessors, the edges the layering and the main
/// path walk.
type Preds = BTreeMap<IssueId, BTreeSet<IssueId>>;

/// (remaining, hops, the predecessor that produced them).
type Chain = (usize, usize, Option<IssueId>);

/// The issues a board can see, and which of them are its members.
struct BoardMembers<'a> {
    by_id: &'a HashMap<IssueId, &'a IndexedIssue>,
    member_ids: &'a BTreeSet<IssueId>,
}

/// Stages: longest-path layering, cycle-safe by capping the walk.
fn longest_path_stages(ordered: &[IssueId], preds: &Preds) -> HashMap<IssueId, usize> {
    fn depth_of(id: IssueId, preds: &Preds, stage: &mut HashMap<IssueId, usize>) -> usize {
        if let Some(seen) = stage.get(&id) {
            return *seen;
        }
        // Guard against cycles: mark as visiting at depth 0 so a back
        // edge cannot recurse forever.
        stage.insert(id, 0);
        let d = preds
            .get(&id)
            .map(|ps| {
                ps.iter()
                    .map(|p| depth_of(*p, preds, stage).saturating_add(1))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        stage.insert(id, d);
        d
    }
    let mut stage: HashMap<IssueId, usize> = HashMap::new();
    for id in ordered {
        depth_of(*id, preds, &mut stage);
    }
    stage
}

/// Rows: the draw order inside a (lane, stage) cell. Priority alone
/// makes the arrows cross whenever a successor's priority disagrees
/// with its predecessor's row, so each stage is ordered by the mean
/// row of its predecessors (the barycenter heuristic) and priority
/// only breaks the tie. Stage 0 has no predecessors, so it stays
/// priority-ordered.
fn order_rows(nodes: &mut [FlowNode], lanes: &[FlowLane], preds: &Preds) {
    let lane_index = |lane: Option<&str>| -> usize {
        lanes
            .iter()
            .position(|l| l.id.as_deref() == lane)
            .unwrap_or(lanes.len().saturating_sub(1))
    };
    let node_ix: HashMap<IssueId, usize> =
        nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    let lane_of: Vec<usize> = nodes
        .iter()
        .map(|n| lane_index(n.lane.as_deref().filter(|l| !l.is_empty())))
        .collect();
    // However the columns were decided — computed rank or authored
    // phase — the rows are ordered column by column, left to right.
    let columns = nodes.iter().map(|n| n.stage).max().map_or(0, |m| m + 1);
    for s in 0..columns {
        let mut cells: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, n) in nodes.iter().enumerate() {
            if n.stage == s {
                cells.entry(lane_of[i]).or_default().push(i);
            }
        }
        for (_, cell) in cells {
            let mut ranked: Vec<(Option<f64>, usize)> = cell
                .iter()
                .map(|&i| (barycenter(nodes, i, s, preds, &node_ix, &lane_of), i))
                .collect();
            // `cell` already arrives in priority-then-creation order, so a
            // stable sort keeps that as the tie-break. Nodes the
            // barycenter cannot place (only reachable under a dependency
            // cycle) keep their priority order at the bottom of the cell.
            ranked.sort_by(|a, b| match (a.0, b.0) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            });
            for (row, (_, i)) in ranked.into_iter().enumerate() {
                nodes[i].row = row;
            }
        }
    }
}

/// The mean vertical place of a node's predecessors in earlier columns, or
/// None when it has none there.
fn barycenter(
    nodes: &[FlowNode],
    i: usize,
    column: usize,
    preds: &Preds,
    node_ix: &HashMap<IssueId, usize>,
    lane_of: &[usize],
) -> Option<f64> {
    // A node's vertical place, coarse enough that the lane dominates:
    // a cross-lane predecessor pulls toward its lane, not past it.
    let vpos = |lane_ix: usize, row: usize| (lane_ix * 1024 + row) as f64;
    let bars: Vec<f64> = preds
        .get(&nodes[i].id)
        .map(|ps| {
            ps.iter()
                .filter_map(|p| node_ix.get(p))
                .filter(|&&j| nodes[j].stage < column)
                .map(|&j| vpos(lane_of[j], nodes[j].row))
                .collect()
        })
        .unwrap_or_default();
    if bars.is_empty() {
        None
    } else {
        Some(bars.iter().sum::<f64>() / bars.len() as f64)
    }
}

/// Now that every node has a column, the arrows can be read against
/// it: a blocker sitting in a later column than what it blocks means
/// the authored order and the dependency disagree. That is a finding
/// for the reader, not an error for the writer, so it is marked.
fn mark_backward_edges(edges: &mut [FlowEdge], nodes: &[FlowNode]) {
    let column: HashMap<IssueId, usize> = nodes.iter().map(|n| (n.id, n.stage)).collect();
    for edge in edges {
        let (Some(from), Some(to)) = (column.get(&edge.from), column.get(&edge.to)) else {
            continue;
        };
        // Strictly later, not merely equal: two issues in the same phase
        // depending on each other is ordinary — a phase groups work, it
        // does not forbid an order inside the group. Flagging those would
        // bury the real contradictions in noise.
        edge.backward = edge.gating && from > to;
    }
}

/// The best chain ending at `id`, memoized.
fn best_chain(
    id: IssueId,
    preds: &Preds,
    unfinished: &dyn Fn(&IssueId) -> usize,
    memo: &mut HashMap<IssueId, Chain>,
) -> Chain {
    if let Some(seen) = memo.get(&id) {
        return *seen;
    }
    // Cycle guard, the same shape as the layering walk: claim the
    // node before recursing so a back edge terminates.
    memo.insert(id, (unfinished(&id), 0, None));
    let mut best: Chain = (unfinished(&id), 0, None);
    if let Some(ps) = preds.get(&id) {
        for p in ps {
            let (remaining, hops, _) = best_chain(*p, preds, unfinished, memo);
            let candidate = (remaining + unfinished(&id), hops + 1, Some(*p));
            let rank = |c: &Chain| {
                (
                    c.0,
                    c.1,
                    c.2.map(|from| from.as_str().to_owned()).unwrap_or_default(),
                )
            };
            if rank(&candidate) > rank(&best) {
                best = candidate;
            }
        }
    }
    memo.insert(id, best);
    best
}

/// A flow's authored shape as the workspace holds it, with where it came
/// from — so a fence that does not parse can be named rather than ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowShapeRef {
    /// The document the fence was found in.
    pub path: String,
    /// The fence's opening line.
    pub line: usize,
    /// Why the fence could not be used, if it could not.
    pub problem: Option<String>,
    /// The parsed shape; `None` exactly when `problem` is set.
    pub shape: Option<dit_model::FlowShape>,
}

/// Whether a path is a document page — the only files a `dit-flow` fence
/// can live in. Deliberately loose: a fence is found by its info string,
/// not by where someone filed the page.
pub(crate) fn is_doc_path(path: &str) -> bool {
    path.ends_with(".md")
        && dit_model::DOC_ROOTS
            .iter()
            .any(|root| path == *root || path.contains(&format!("{root}/")))
}

/// The flow a fence names, read without parsing the rest. A fence that fails
/// on line nine still knows which diagram it was shaping on line one, and
/// that is what lets the screen report the failure instead of swallowing it.
fn name_in_fence(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("flow:"))
        .map(|name| name.trim().trim_matches('"').trim_matches('\'').to_owned())
        .filter(|name| !name.is_empty())
}

impl Dit {
    /// One flow's authored shape, as stored at reindex (ADR 0020). `None`
    /// means the flow has no fence and the board falls back to computed
    /// stages; a shape carrying a `problem` means the fence is there but
    /// unreadable, and the screen says which document and line to fix.
    pub fn flow_shape(&self, flow: &str) -> Result<Option<FlowShapeRef>, DitError> {
        let Some(stored) = self.index.flow_shape(flow)? else {
            return Ok(None);
        };
        let shape = match &stored.problem {
            Some(_) => None,
            None => dit_parse::parse_flow_shape(&stored.shape).ok(),
        };
        Ok(Some(FlowShapeRef {
            path: stored.path,
            line: stored.line,
            problem: stored.problem,
            shape,
        }))
    }

    /// Read one document's `dit-flow` fences into the index. Returns how
    /// many were passed over: a fence too broken to even name its flow has
    /// nowhere to report itself, and a second fence for a flow another
    /// document already shapes is a warning, not a merge.
    pub(crate) fn absorb_flow_fences(&mut self, path: &str, text: &str) -> Result<usize, DitError> {
        let mut skipped = 0;
        for fence in dit_parse::flow_fences(text) {
            let (flow, problem) = match dit_parse::parse_flow_shape(&fence.body) {
                Ok(shape) => (shape.flow, None),
                Err(err) => match name_in_fence(&fence.body) {
                    Some(flow) => (flow, Some(err.to_string())),
                    None => {
                        skipped += 1;
                        continue;
                    }
                },
            };
            let kept = self.index.upsert_flow_shape(
                &flow,
                path,
                fence.line,
                &fence.body,
                problem.as_deref(),
            )?;
            if !kept {
                skipped += 1;
            }
        }
        Ok(skipped)
    }
}
