//! Issue relations on the wire (ADR 0033): the relations list and the
//! neighbourhood graph the issue panel and page draw.

use dit_core::{
    IssueBrief, IssueNeighbourhood, IssueRelations, LinkIn, LinkOut, LinkSource, RelationKind,
};
use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct IssueBriefDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub status: String,
    pub finished: bool,
    pub gone: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LinkOutDto {
    /// "issue" (the body) or "comment".
    pub from: String,
    pub target: String,
    pub issue: Option<IssueBriefDto>,
    pub page: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LinkInDto {
    /// "issue", "comment" or "doc".
    pub from: String,
    pub issue: Option<IssueBriefDto>,
    pub comment: Option<String>,
    pub page: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct IssueRelationsDto {
    pub epic: Option<IssueBriefDto>,
    pub children: Vec<IssueBriefDto>,
    pub blocked_by: Vec<IssueBriefDto>,
    pub blocks: Vec<IssueBriefDto>,
    pub fed_by: Vec<IssueBriefDto>,
    pub feeds: Vec<IssueBriefDto>,
    pub flows: Vec<String>,
    pub links_out: Vec<LinkOutDto>,
    pub links_in: Vec<LinkInDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RelationEdgeDto {
    pub from: String,
    pub to: String,
    /// "blocked_by", "fed_by", "epic" or "link", read from `from` to `to`.
    pub kind: String,
}

/// One issue's relations and the graph around it, in one answer.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct IssueRelatedDto {
    pub center: String,
    pub depth: usize,
    pub relations: IssueRelationsDto,
    pub nodes: Vec<IssueBriefDto>,
    pub edges: Vec<RelationEdgeDto>,
    pub truncated: bool,
}

pub fn issue_brief_dto(b: &IssueBrief) -> IssueBriefDto {
    IssueBriefDto {
        id: b.id.as_str().to_owned(),
        short_ref: b.short_ref.clone(),
        number: b.number,
        title: b.title.clone(),
        status: b.status.clone(),
        finished: b.finished,
        gone: b.gone,
    }
}

fn source_str(s: LinkSource) -> String {
    s.as_str().to_owned()
}

fn link_out_dto(l: &LinkOut) -> LinkOutDto {
    LinkOutDto {
        from: source_str(l.from),
        target: l.target.clone(),
        issue: l.issue.as_ref().map(issue_brief_dto),
        page: l.page.clone(),
    }
}

fn link_in_dto(l: &LinkIn) -> LinkInDto {
    LinkInDto {
        from: source_str(l.from),
        issue: l.issue.as_ref().map(issue_brief_dto),
        comment: l.comment.map(|c| c.as_str().to_owned()),
        page: l.page.clone(),
    }
}

fn briefs(list: &[IssueBrief]) -> Vec<IssueBriefDto> {
    list.iter().map(issue_brief_dto).collect()
}

pub fn issue_related_dto(r: &IssueRelations, n: &IssueNeighbourhood) -> IssueRelatedDto {
    IssueRelatedDto {
        center: n.center.as_str().to_owned(),
        depth: n.depth,
        relations: IssueRelationsDto {
            epic: r.epic.as_ref().map(issue_brief_dto),
            children: briefs(&r.children),
            blocked_by: briefs(&r.blocked_by),
            blocks: briefs(&r.blocks),
            fed_by: briefs(&r.fed_by),
            feeds: briefs(&r.feeds),
            flows: r.flows.clone(),
            links_out: r.links_out.iter().map(link_out_dto).collect(),
            links_in: r.links_in.iter().map(link_in_dto).collect(),
        },
        nodes: briefs(&n.nodes),
        edges: n
            .edges
            .iter()
            .map(|e| RelationEdgeDto {
                from: e.from.as_str().to_owned(),
                to: e.to.as_str().to_owned(),
                kind: match e.kind {
                    RelationKind::BlockedBy => "blocked_by",
                    RelationKind::FedBy => "fed_by",
                    RelationKind::Epic => "epic",
                    RelationKind::Link => "link",
                }
                .to_owned(),
            })
            .collect(),
        truncated: n.truncated,
    }
}
