//! The `dit-digest` fence (proposal Part 2, N4.2): a page's record of the
//! big source it digests — where the source is, the content hash it was
//! read at, and the day. Parsing and writing only; comparing the hash to
//! the source's current content is the facade's, at `dit doctor`. A URL is
//! recorded and never fetched: whether it moved is only the agent that
//! read it can judge.

use crate::flowshape::fences;

pub const DIGEST_FENCE: &str = "dit-digest";

/// What one digest fence records about its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digest {
    /// The source as recorded: a path (workspace-relative when it lives in
    /// the workspace, absolute otherwise) or a URL.
    pub source: String,
    /// The source's git blob sha when it was read — the content hash this
    /// system already speaks. `None` for a URL, which DIT never fetches.
    pub hash: Option<String>,
    /// The day it was digested, `YYYY-MM-DD`.
    pub digested: String,
}

/// The digest fences in a page, with the 1-based line each starts on. A
/// fence without a `source:` is not read back.
pub fn digests(body: &str) -> Vec<(usize, Digest)> {
    fences(body)
        .into_iter()
        .filter(|f| f.info == DIGEST_FENCE)
        .filter_map(|f| parse(&f.body).map(|d| (f.line, d)))
        .collect()
}

/// The fence text `dit docs digest` writes for a record.
pub fn fence(digest: &Digest) -> String {
    let hash = digest
        .hash
        .as_ref()
        .map(|h| format!("hash: {h}\n"))
        .unwrap_or_default();
    format!(
        "```{DIGEST_FENCE}\nsource: {}\n{hash}digested: {}\n```",
        digest.source, digest.digested
    )
}

fn parse(body: &str) -> Option<Digest> {
    let mut source = None;
    let mut hash = None;
    let mut digested = None;
    for line in body.lines() {
        let (key, value) = line.split_once(':')?;
        let value = value.trim();
        match key.trim() {
            "source" if !value.is_empty() => source = Some(value.to_owned()),
            "hash" if !value.is_empty() => hash = Some(value.to_owned()),
            "digested" if !value.is_empty() => digested = Some(value.to_owned()),
            _ => {}
        }
    }
    Some(Digest {
        source: source?,
        hash,
        digested: digested.unwrap_or_default(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_fence_round_trips() {
        let page = format!(
            "# Checkout redesign\n\n{}\n\n## What it says\n",
            fence(&Digest {
                source: "design/checkout.html".into(),
                hash: Some("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".into()),
                digested: "2026-10-23".into(),
            })
        );
        let read = digests(&page);
        assert_eq!(
            read,
            [(
                3,
                Digest {
                    source: "design/checkout.html".into(),
                    hash: Some("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".into()),
                    digested: "2026-10-23".into(),
                }
            )],
            "{page}"
        );
    }

    #[test]
    fn a_url_source_has_no_hash_and_is_never_a_command() {
        let fence = fence(&Digest {
            source: "https://example.com/spec".into(),
            hash: None,
            digested: "2026-10-23".into(),
        });
        assert!(!fence.contains("hash"), "{fence}");
        let page = format!("# Digest\n\n{fence}\n");
        assert_eq!(
            digests(&page)[0].1.source,
            "https://example.com/spec",
            "recorded verbatim"
        );
    }

    #[test]
    fn a_fence_without_a_source_is_not_a_digest() {
        assert!(digests("```dit-digest\ndigested: 2026-10-23\n```\n").is_empty());
        assert!(digests("no fence here\n").is_empty());
    }
}
