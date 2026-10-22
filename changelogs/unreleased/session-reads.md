# The session reads: the context page, agent lines, scoped arrivals, the hook

- `dit ai page <ref> [--budget N]` is the one budgeted read a task starts with: the
  issue, what it waits on, the decisions that apply, the digests it names, its body, and
  the code map's best answers for its title's words — sections filling the budget
  (tokens are bytes/4) in that order, and every dropped thing named in the closing line
  with the command that fits it. Nothing is ever cut silently.
- `dit ai news [--since <version>]` prints the agent lines — what an agent can now do,
  and when it helps — newer than a version, or than this workspace's guide when no
  version is given: the session's last-seen DIT. The lines live in
  `changelogs/agent-news.md`, embedded in the binary; `unreleased` marks the next
  version, renamed at the release bump.
- `dit arrivals` and `dit ai brief` narrow with `--lane` or `--issue`; pages and digests
  belong to no lane and drop out of a scoped read.
- `dit ai hook install` adds the one agent hook DIT ships: a Claude Code `SessionStart`
  hook running `dit ai brief --remember`, which reads this machine's last end commit
  (`.dit-cache/brief.last`, ignored) and leaves the new one. It writes the personal
  `.claude/settings.local.json` — which DIT's own `.gitignore` keeps personal — and
  refuses when that file is committed: the team's settings are the team's.
