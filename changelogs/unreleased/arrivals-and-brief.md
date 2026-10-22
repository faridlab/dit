# Stateless arrivals and the session brief

- `dit arrivals --since <commit>` prints what other actors changed since a commit — decisions
  and pages they added, issues moved and finished, claims, comments, digests gone stale, and
  what became ready — and ends with the commit it read up to, to pass back as `--since` next
  time. Nothing is stored: parallel sessions never fight over a last-seen marker.
  `--include-mine` adds your own writes to the news.
- Arrivals gained two kinds: pages another actor added (an ADR arrives as a decision, by its
  frontmatter title and kind), and digests whose source changed in the range — stale to
  everyone, including whoever moved the source, who may not know a page depends on it.
- `dit ai brief [--since <commit>] [--full]` is the session-start read: one line per stream —
  arrivals, and whether this binary moved past the agent guide the session learned from
  (`dit ai init` closes that gap). The agent guide now opens the working loop with the brief.
