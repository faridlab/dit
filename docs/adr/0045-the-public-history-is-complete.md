---
id: 0045
title: "faridlab/dit carries the full development history"
status: accepted
date: 2026-12-30
supersedes: null
---

## Context

ADR 0044 published the source as one commit and left the earlier history in the archived private
repository. A new contributor could read what DIT is, but not how or why it became that way.

## Decision

- `faridlab/dit` carries every commit since the first one on 2026-08-17, with its author and dates.
  This replaces the part of ADR 0044 that starts the public repository with a single commit.
- The history was prepared for publishing: example names in older files were made generic, and commit
  messages were rewritten as a short subject and a plain explanation. The files of the newest
  version did not change.
- From here on history is not rewritten.

## Consequences

- `git log` and `git blame` explain the code from its beginning.
- Commit ids differ from those in the archived repository. A document written before 2026-12-30
  that names a commit id means an id of that repository.

Invariant check: none is touched.
