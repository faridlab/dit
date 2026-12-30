# What is in DIT

[Flows](flow.md), [Morse](morse.md) and the [code map](../code-map.md) have their own pages.

**Work**
- A board with one column per status; drag a card and a commit lands.
- Home: what changed, what waits on you, and a one-line capture bar.
- Search in words or DQL (`status != done AND lane = frontend`), saved as views.
- Relations both ways, drawn as a graph: what an issue waits on, what waits on
  it, its epic, and every `[[#6]]` link.
- Epics with progress derived from their children.

**Plan**
- Timeline: every change from git history, and the board as it stood on any
  date or release.
- Roadmap of epics and releases.
- Gantt: drag a bar and the dates change in the file, as a commit, with the
  critical path drawn.

**Docs**
- Pages from 11 templates: BRD, PRD, SRS, FSD, business flow, TSD, data
  model, API contract, ADR, test plan and release notes.
- Edited in place in the browser, saved as Markdown commits, linked to issues.
- Images attached in plain git.

**Git-native**
- A merge driver that merges two edits to one issue field by field. Both
  changes land; only a real clash asks a person.
- `dit sync` fetches, rebases and pushes. Switch on background sync and every
  machine you work from stays current on its own.
- `dit doctor` checks everything that silently breaks a workspace.
- Works offline. Every clone is the whole workspace.

**One binary**
- The terminal and the browser work on the same workspace at once.
- `dit ui --all` serves every workspace on your machine; on macOS a menu bar
  app starts it, on Linux you run it from a terminal.
- The browser UI stays on `127.0.0.1` and opens with a per-session token.
