//! Activity and time travel on the wire.

use dit_core::{ActivitySummary, Arrivals, ArrivedChange, Issue, StoredFieldEvent};
use serde::Serialize;
use ts_rs::TS;

/// One row of the workspace activity feed: a field change, plus enough of
/// the issue to render it without a second request per row.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ActivityEventDto {
    pub seq: i64,
    pub issue_id: String,
    /// The issue's permanent handle, for opening it from the feed.
    pub short_ref: String,
    /// `Some(12)` displays as `#12`; absent until the issue is numbered.
    pub number: Option<u32>,
    /// Empty when the issue no longer exists — history outlives its subject.
    pub title: String,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub author: String,
    pub ts: String,
    pub commit_sha: String,
}

/// A page of the feed. `next_before_seq` is the cursor for the next page,
/// or absent at the end of history.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ActivityPageDto {
    pub events: Vec<ActivityEventDto>,
    pub next_before_seq: Option<i64>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CategoryCountsDto {
    pub todo: usize,
    pub doing: usize,
    pub done: usize,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DayCountDto {
    /// `YYYY-MM-DD`, UTC.
    pub day: String,
    pub count: usize,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChangeSummaryDto {
    pub touched: usize,
    pub created: usize,
    pub finished: usize,
    pub reprioritized: usize,
}

/// The workspace then, the workspace now, and what happened in between —
/// all recomputed from `field_events` on read (invariant 5).
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ActivitySummaryDto {
    /// The cutoff this summary was taken at, as a position in the commit
    /// graph. Dates map to one only through an author's clock; a `seq` is
    /// exact.
    pub seq: i64,
    /// The end of recorded history: the `seq` that means "now".
    pub max_seq: i64,
    pub days: Vec<DayCountDto>,
    pub at_cutoff: CategoryCountsDto,
    pub now: CategoryCountsDto,
    pub since: ChangeSummaryDto,
}

pub fn activity_event_dto(e: &StoredFieldEvent, issue: Option<&Issue>) -> ActivityEventDto {
    ActivityEventDto {
        seq: e.seq,
        issue_id: e.issue_id.clone(),
        short_ref: issue
            .map(|i| i.id.short_ref().as_str().to_owned())
            .unwrap_or_else(|| e.issue_id.clone()),
        number: issue.and_then(|i| i.number),
        title: issue.map(|i| i.title.clone()).unwrap_or_default(),
        field: e.field.clone(),
        old_value: e.old_value.clone(),
        new_value: e.new_value.clone(),
        author: e.author.clone(),
        ts: e.ts.clone(),
        commit_sha: e.commit_sha.clone(),
    }
}

pub fn activity_summary_dto(summary: &ActivitySummary) -> ActivitySummaryDto {
    let counts = |c: &dit_core::CategoryCounts| CategoryCountsDto {
        todo: c.todo,
        doing: c.doing,
        done: c.done,
    };
    ActivitySummaryDto {
        seq: summary.seq,
        max_seq: summary.max_seq,
        days: summary
            .days
            .iter()
            .map(|d| DayCountDto {
                day: d.day.clone(),
                count: d.count,
            })
            .collect(),
        at_cutoff: counts(&summary.at_cutoff),
        now: counts(&summary.now),
        since: ChangeSummaryDto {
            touched: summary.since.touched,
            created: summary.since.created,
            finished: summary.since.finished,
            reprioritized: summary.since.reprioritized,
        },
    }
}

/// One field another actor changed since a commit (ADR 0036), folded from
/// where it was to where it is now.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ArrivedChangeDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub author: String,
    pub commit_sha: String,
}

/// A comment another actor added since a commit.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ArrivedCommentDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub author: String,
    pub body: String,
}

/// An issue that became ready because a blocker finished.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ArrivedReadyDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
}

/// What arrived between `since` and `head`. `reset` means `since` is not in
/// this history: show nothing from it, refetch, and start again from `head`.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ArrivalsDto {
    pub since: String,
    pub head: String,
    pub commits: usize,
    pub reset: bool,
    pub truncated: bool,
    pub created: Vec<ArrivedChangeDto>,
    pub finished: Vec<ArrivedChangeDto>,
    pub claims: Vec<ArrivedChangeDto>,
    pub changes: Vec<ArrivedChangeDto>,
    pub comments: Vec<ArrivedCommentDto>,
    pub now_ready: Vec<ArrivedReadyDto>,
}

fn change_dto(c: &ArrivedChange) -> ArrivedChangeDto {
    ArrivedChangeDto {
        id: c.issue.as_str().to_owned(),
        short_ref: c.issue.short_ref().as_str().to_owned(),
        number: c.number,
        title: c.title.clone(),
        field: c.field.clone(),
        old_value: c.old_value.clone(),
        new_value: c.new_value.clone(),
        author: c.author.clone(),
        commit_sha: c.commit.clone(),
    }
}

pub fn arrivals_dto(a: &Arrivals) -> ArrivalsDto {
    let changes = |list: &[ArrivedChange]| list.iter().map(change_dto).collect();
    ArrivalsDto {
        since: a.since.clone(),
        head: a.head.clone(),
        commits: a.commits,
        reset: a.reset,
        truncated: a.truncated,
        created: changes(&a.created),
        finished: changes(&a.finished),
        claims: changes(&a.claims),
        changes: changes(&a.changes),
        comments: a
            .comments
            .iter()
            .map(|c| ArrivedCommentDto {
                id: c.issue.as_str().to_owned(),
                short_ref: c.issue.short_ref().as_str().to_owned(),
                number: c.number,
                title: c.title.clone(),
                author: c.author.clone(),
                body: c.body.clone(),
            })
            .collect(),
        now_ready: a
            .now_ready
            .iter()
            .map(|r| {
                let issue = &r.issue.issue;
                ArrivedReadyDto {
                    id: issue.id.as_str().to_owned(),
                    short_ref: issue.id.short_ref().as_str().to_owned(),
                    number: issue.number,
                    title: issue.title.clone(),
                }
            })
            .collect(),
    }
}
