# An issue may carry an AI context

- An issue can hold a short text for AI sessions: a one-sentence summary of what is true when the
  work is done, acceptance criteria, what is out of scope, and the pages and code to start from.
  It is saved in the issue's own file, under `ai_context`, and is optional: nothing changes for an
  issue without one, and it never decides whether an issue is ready or can be claimed.
- `dit issue context set <issue> --file <path|->` writes it, `show` prints it, `clear` removes it,
  and `check --lane <lane>` lists the lane's open issues with what each one holds and which of the
  places it names cannot be found. A text that breaks a rule is refused, naming the field.
- `dit ai page` and its JSON form show it first, whole or not at all, with whether each page exists
  and each decision still stands. One that cannot be read is shown as its problems.
- When two people change the same AI context, merging stops with a conflict; the two are never mixed.
- Comments written by hand in the block are kept when it is set again. One that stands on the same
  line as a text you remove or reword goes with it, and the command prints it.
- On the context page, characters that break or reorder a line are shown as spaces, also in titles
  and comments.
- The browser does not show it yet. Editing the issue there keeps it.
- Older versions of DIT keep the text when they change the issue. **The index is rebuilt once**, on
  the first command after the upgrade.
- In a file edited by hand, a blank line inside the block makes the whole issue unreadable, in this
  version and in older ones. `dit reindex` names such a file.
