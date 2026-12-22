---
id: 0038
title: "Duplicated numbers are repaired by `dit renumber --duplicates`; the oldest holder keeps each"
status: accepted
date: 2026-12-22
amends: [0007, 0009]
---

## Context

Numbers under `numbering: local` were allocated as `max + 1` of the index. The index is a
cache shared by every process on the workspace: a rebuild emptied it and refilled it row by
row, and an outside commit left it behind until the next catch-up. A create in either window
took a number another issue already had. One workspace ended with dozens of shared numbers,
and ADR 0007's repair (edit the field by hand) had no command.

## Decision

- **Allocation reads the issue files**, under the write lock. The index is never the source
  of the next number. A rebuild of the state index is one SQLite transaction.
- **`dit renumber --duplicates`** repairs shared numbers. The oldest holder (lowest ULID)
  keeps the number; each later holder takes the next free one, in creation order. Ids, short
  refs and folders do not change. One commit, whose message records every `#old -> #new`.
  `--dry-run` prints the same plan and writes nothing.
- **Text is never rewritten.** A `#N` in a body, comment, page or release plan is listed with
  its file and line: nothing can know which holder the writer meant.
- This amends ADR 0009's "an existing number never moves" for one case only: a number that
  names several issues already points nowhere.

## Consequences

- `#N` written before the repair may have meant an issue that moved; the listing and the
  commit message are how a person finds out. Code repositories and commit messages are not
  searched.
- Two machines can still mint the same number offline (ADR 0007). The same command repairs it.
- `numbering: on-merge` workspaces are refused, as for the backfill.
