# Risk register

Changes to sign-in, permissions, identity or data safety, and what proves each one. The weekly full run checks these
lines first, then removes the ones it has cleared.

| Date | What changed | Proof |
| --- | --- | --- |
| 2026-12-29 | On a team server git's author is the signed-in person; typed names are cleaned before git sees them | `dit-server/tests/team.rs`: `git_names_the_signed_in_person_as_the_author_and_the_server_as_the_committer`, `a_strange_name_or_no_email_still_makes_an_honest_commit`; `dit-vcs/tests/vcs.rs`: `a_typed_name_cannot_write_into_the_commit` |
| 2026-12-29 | `dit doctor` reports team files with the wrong permissions or owner | `dit-core/tests/team.rs`: `doctor_reports_team_files_with_the_wrong_permissions`; `dit-cli/tests/cli.rs`: `doctor_reports_an_accounts_file_other_users_can_read` |
| 2026-12-29 | Password reset links: made by an admin, single use, 24 hours, ending the person's sessions; bad links are rate-limited | `dit-server/tests/team.rs`: `a_reset_link_sets_a_new_password_once_and_ends_the_old_sessions`, `a_bad_reset_link_says_nothing_and_too_many_are_held_back`, `only_an_admin_makes_a_reset_link_and_losing_the_role_ends_it`; `dit-core/tests/team.rs`: `a_reset_link_is_for_one_person_once_and_runs_out` |
| 2026-12-29 | Sign-in refuses a password that was replaced while it was being checked | `dit-core/tests/team.rs`: `a_replaced_password_is_noticed_by_whoever_checked_the_old_one` |
| 2026-12-29 | `dit serve --reset-password <alias>`: the server's operator makes a link for a locked-out admin | `dit-cli/tests/cli.rs`: `serve_reset_password_prints_a_link_the_running_server_accepts_and_exits` |
| 2026-12-29 | A team server undoes a sync that collides with the forge, sends its commits to a `dit-held/…` branch, and deletes that branch after recovery only when nobody else's commits are on it | `dit-vcs/tests/vcs.rs`: `a_held_sync_leaves_the_clone_clean_and_keeps_its_commits`, `merging_the_held_branch_into_main_frees_the_clone`, `a_held_branch_with_someone_elses_commits_is_never_deleted`, `a_remote_branch_is_deleted_only_at_the_tip_that_was_checked`, `the_guard_is_held_until_the_rebase_is_undone`, `a_save_on_top_of_a_stopped_rebase_is_kept`; `dit-core/tests/core/sync_loop.rs`: `a_holding_loop_keeps_the_workspace_writable_after_a_conflict`, `a_loop_leaves_a_conflict_alone` |
