# Issue numbers stay unique

- A new issue's `#number` is allocated from the issue files under the write lock, never from
  the index: an index that another process was rebuilding, or that lagged an outside commit,
  handed out numbers that were already taken.
- A rebuild of the index is published whole: while one runs, other sessions read the previous
  index instead of an empty or half-filled one, so a lookup by number no longer fails.
- `dit renumber --duplicates` repairs shared numbers: the oldest holder keeps it, the others
  get new ones, ids and short refs stay, one commit. `--dry-run` shows the plan first. Lines
  of text naming a shared number are listed for you to check and never rewritten.
- `dit docs digest` no longer hangs while hashing its source.
