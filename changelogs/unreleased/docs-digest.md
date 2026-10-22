# Digest pages for big sources

- `dit docs digest <file> --as <name>` writes a page under `docs/digests/` that records its
  source in a `dit-digest` fence: where the source is and its git blob sha at the time. The
  body is the digest itself — `--body-file <path|->` supplies it, or the page is seeded with
  the sections a digest wants.
- `dit doctor` recomputes each digest's source hash: a source that changed since it was
  digested is named as stale, and one that can no longer be read is named as gone. A digest
  nobody suspects of age is worse than none.
- A URL source is recorded verbatim and never fetched, carrying no hash — whether it moved
  is only the agent that read it can judge.
