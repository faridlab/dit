//! Release plans on the wire.

use dit_core::{IndexedRelease, ReleasePatch, ReleaseStatus};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A release plan (DESIGN.md §15.2, ADR 0014) as the roadmap reads it. Every
/// field is what the file says — `includes` is the release's *claim*, not a
/// verified fact; nothing here has asked git.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ReleaseDto {
    pub version: String,
    /// `planned | in_dev | in_uat | released | rolled_back`.
    pub status: String,
    pub target_ref: Option<String>,
    pub repo: Option<String>,
    /// The planned date, `YYYY-MM-DD` — where the roadmap draws the milestone.
    pub target: Option<String>,
    /// Full ids of the issues the plan claims, in the file's order.
    pub includes: Vec<String>,
    /// Repo-relative path of the plan file, for opening it.
    pub path: String,
}

/// The release patch: `{ status?, target? }`. Absent fields are untouched.
/// Only these two are editable here — the scope (`includes`) is filled by
/// `dit release plan` (v0.9), and the version is the file's identity.
#[derive(Debug, Deserialize, Default, TS)]
#[ts(export)]
pub struct ReleasePatchDto {
    #[serde(default)]
    #[ts(optional)]
    pub status: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub target: Option<String>,
}

pub fn release_dto(hit: &IndexedRelease) -> ReleaseDto {
    ReleaseDto {
        version: hit.release.version.clone(),
        status: hit.release.status.as_str().to_owned(),
        target_ref: hit.release.target_ref.clone(),
        repo: hit.release.repo.clone(),
        target: hit.release.target.clone(),
        includes: hit
            .release
            .includes
            .iter()
            .map(|i| i.as_str().to_owned())
            .collect(),
        path: hit.path.clone(),
    }
}

/// Wire patch → domain patch. Both values are validated here so the error a
/// user sees names the field, and nothing reaches the transaction that the
/// parser would refuse.
pub fn to_release_patch(dto: ReleasePatchDto) -> Result<ReleasePatch, String> {
    let status = match &dto.status {
        Some(text) => Some(ReleaseStatus::parse(text).ok_or_else(|| {
            format!(
                "`{text}` is not a release status (planned, in_dev, in_uat, released, rolled_back)"
            )
        })?),
        None => None,
    };
    if let Some(date) = &dto.target {
        dit_core::validate_date(date).map_err(|e| e.to_string())?;
    }
    Ok(ReleasePatch {
        status,
        target: dto.target,
    })
}
