# Risk register

Changes to sign-in, permissions, identity or data safety, and what proves each one. The weekly full run checks these
lines first, then removes the ones it has cleared.

| Date | What changed | Proof |
| --- | --- | --- |
| 2026-12-29 | On a team server git's author is the signed-in person; typed names are cleaned before git sees them | `dit-server/tests/team.rs`: `git_names_the_signed_in_person_as_the_author_and_the_server_as_the_committer`, `a_strange_name_or_no_email_still_makes_an_honest_commit`; `dit-vcs/tests/vcs.rs`: `a_typed_name_cannot_write_into_the_commit` |
