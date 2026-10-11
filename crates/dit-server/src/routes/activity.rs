//! Activity and time travel: events per day and the as-of summary.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use dit_core::Issue;
use serde::Deserialize;

use super::read_dit;
use crate::dto;
use crate::dto::{ActivityPageDto, ActivitySummaryDto};
use crate::error::{ApiError, ServerError};
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/activity", get(get_activity))
        .route("/api/activity/summary", get(get_activity_summary))
        .route("/api/arrivals", get(get_arrivals))
}

#[derive(Deserialize)]
struct ArrivalsParams {
    /// The HEAD the page last rendered.
    since: String,
}

/// What other actors changed since `since` (ADR 0036) — what the page asks
/// when a live frame arrives, to tell the person without them looking. The
/// server's own actor is left out: its writes came from this page.
async fn get_arrivals(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Query(params): Query<ArrivalsParams>,
) -> Result<Json<dto::ArrivalsDto>, ApiError> {
    let me = who.alias.clone();
    let arrivals = read_dit(&state, move |dit| {
        let me = (!me.is_empty()).then_some(me.as_str());
        let arrivals = dit.arrivals(&params.since, me).map_err(ServerError::Dit)?;
        Ok(dto::arrivals_dto(&arrivals))
    })
    .await?;
    Ok(Json(arrivals))
}

#[derive(Deserialize)]
struct ActivityParams {
    /// Cursor: return rows older than this `seq`.
    before_seq: Option<i64>,
    limit: Option<usize>,
}

/// The workspace's field history, newest first. Each row carries enough of
/// its issue to render a feed line without a request per row.
async fn get_activity(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ActivityParams>,
) -> Result<Json<ActivityPageDto>, ApiError> {
    let limit = params.limit.unwrap_or(100).clamp(1, 500);
    let before = params.before_seq;
    let page = read_dit(&state, move |dit| {
        let events = dit.activity(before, limit).map_err(ServerError::Dit)?;
        // A page mentions far fewer issues than it has rows, so resolve each
        // issue once and reuse it.
        let mut seen: HashMap<String, Option<Issue>> = HashMap::new();
        for event in &events {
            if !seen.contains_key(&event.issue_id) {
                let found = dit
                    .get(&event.issue_id)
                    .map_err(ServerError::Dit)?
                    .map(|hit| hit.issue);
                seen.insert(event.issue_id.clone(), found);
            }
        }
        // Only a full page can have more behind it; a short one is the end.
        let next_before_seq = (events.len() == limit)
            .then(|| events.last().map(|e| e.seq))
            .flatten();
        Ok(ActivityPageDto {
            events: events
                .iter()
                .map(|e| dto::activity_event_dto(e, seen.get(&e.issue_id).and_then(Option::as_ref)))
                .collect(),
            next_before_seq,
        })
    })
    .await?;
    Ok(Json(page))
}

#[derive(Deserialize)]
struct SummaryParams {
    /// Where to stand in history. Absent means now.
    seq: Option<i64>,
    /// The first day (`YYYY-MM-DD`) of a date range to compare against, resolved
    /// to the last position before it. `seq` wins when both are given.
    since_day: Option<String>,
    /// How many days of the histogram to return, counting back from today.
    days: Option<u32>,
}

/// `day` when it is a real calendar date written `YYYY-MM-DD`.
fn valid_day(day: &str) -> Option<String> {
    let b = day.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let part = day.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, dom) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (1..=last).contains(&dom).then(|| day.to_owned())
}

/// The board then, the board now, and the difference — DESIGN.md §14.3.
async fn get_activity_summary(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SummaryParams>,
) -> Result<Json<ActivitySummaryDto>, ApiError> {
    let days = params.days.unwrap_or(56).clamp(1, 366);
    let since_day = match (params.seq, params.since_day) {
        (None, Some(day)) => Some(valid_day(&day).ok_or_else(|| {
            ApiError::bad_request(format!(
                "since_day must be a date as YYYY-MM-DD, got {day:?}"
            ))
        })?),
        _ => None,
    };
    let explicit = params.seq;
    let summary = read_dit(&state, move |dit| {
        let seq = match since_day {
            Some(day) => Some(dit.seq_before_day(&day).map_err(ServerError::Dit)?),
            None => explicit,
        };
        dit.activity_summary(seq, days)
            .map(|s| dto::activity_summary_dto(&s))
            .map_err(ServerError::Dit)
    })
    .await?;
    Ok(Json(summary))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    #[test]
    fn valid_day_accepts_calendar_dates_only() {
        for good in ["2026-10-02", "2024-02-29", "2000-02-29", "2026-12-31"] {
            assert_eq!(super::valid_day(good).as_deref(), Some(good), "{good}");
        }
        for bad in [
            "2026-02-29",
            "1900-02-29",
            "2026-13-01",
            "2026-04-31",
            "2026-00-10",
            "2026-8-1",
            "20261002",
            "2026-10-0a",
            "",
        ] {
            assert!(super::valid_day(bad).is_none(), "{bad}");
        }
    }
}
