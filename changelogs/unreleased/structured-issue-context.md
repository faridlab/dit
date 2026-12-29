# The context page for programs: `dit ai page --format json`

- `dit ai page <ref> --format json` prints the context page as one line of JSON in a versioned
  shape (`dit.issue-context`, version 1); text stays the default. Both name the commit they
  describe, and a page is refused with exit code 3 rather than answered from an older state.
- A blocker that is missing, unreadable, cancelled or has no number yet is named as such, by its permanent
  id. Before, a missing or cancelled one was left out, and one without a number had no reference.
- Decisions say whether they stand: superseded pages name what replaced them, and records that
  contradict each other, at any distance, are shown as a conflict for a person to settle. One
  that an unread page may have replaced is `unknown`, never `active`. `[[docs/adr/<name>]]`
  links count with or without `.md`.
- The page now carries open questions, the newest comments, related issues and pages, the
  `dit-map` entries of linked pages, and which code roots could not be searched.
- What could not be read is said and never passes for empty: comment, issue and map files that do
  not parse, pages past the read limit, code roots that were not searched.
- In the text page every line of the body starts with `|`, so a body cannot imitate a section or
  a command.
- `dit ready` and `dit claim` treat a deleted blocker as broken in every workflow. One without a
  `*` transition to `cancelled` counted it as finished.
- Everything left out is counted beside the command that reads it, and those commands work from
  any folder. `--budget` takes 0 to 20000.
- `dit ready` and every other read that looks at claims no longer crash on a claim dated at the
  end of year 9999.
