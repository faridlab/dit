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
| 2026-12-29 | A team server undoes a sync that collides with the forge, sends its commits to a `dit-held/…` branch, and deletes that branch after recovery only when every change on it is in `main` | `dit-vcs/tests/vcs.rs`: `a_held_sync_leaves_the_clone_clean_and_keeps_its_commits`, `merging_the_held_branch_into_main_frees_the_clone`, `a_held_branch_with_someone_elses_commits_is_never_deleted`, `a_held_branch_whose_changes_never_reached_main_is_kept`, `a_held_branch_whose_changes_are_all_in_main_is_deleted`, `a_remote_branch_is_deleted_only_at_the_tip_that_was_checked`, `the_guard_is_held_until_the_rebase_is_undone`, `a_save_on_top_of_a_stopped_rebase_is_kept`; `dit-core/tests/core/sync_loop.rs`: `a_holding_loop_keeps_the_workspace_writable_after_a_conflict`, `a_loop_leaves_a_conflict_alone` |
| 2026-12-29 | A write lock whose holder was killed is taken over, by one process, and never from an older DIT; what a killed git leaves in a server's clone is cleared | `dit-store/tests/store.rs`: `a_lock_whose_holder_was_killed_is_taken_over_by_exactly_one`, `a_lock_an_older_dit_left_or_holds_is_not_taken`, `a_lock_file_left_empty_is_taken_over_after_a_moment`; `dit-core/tests/core/sync_loop.rs`: `a_server_killed_in_the_middle_of_a_rebase_recovers_by_itself`, `a_lock_held_for_minutes_needs_attention`; `dit-vcs/tests/vcs.rs`: `only_what_a_killed_git_left_is_removed_and_only_where_nobody_works`; `dit-core/tests/core/sync_loop.rs`: `a_commit_with_an_open_editor_keeps_its_lock_and_its_change` |
| 2026-12-29 | A stopped rebase is undone only in clones under the server's `--root`, and refuses every write that commits | `dit-core/tests/core/sync_loop.rs`: `only_a_team_server_holds_and_only_under_its_own_folder`, `nothing_writes_during_a_stopped_rebase` |
| 2026-12-29 | The team files are locked against other processes, so `dit serve --reset-password` and the page cannot undo each other's links | `dit-server/src/team.rs`: `two_processes_making_links_at_once_keep_each_others` |
| 2026-12-29 | On a team server only an admin gets git's own message about a failed sync | `dit-server/tests/team.rs`: `only_an_admin_sees_gits_message_about_a_failed_sync` |
| 2026-12-29 | An invite or reset link opened in an open tab shows its form and leaves the address bar | `apps/web/src/App.test.tsx` |
| 2026-12-29 | The invites and reset links an admin made end when they are removed, demoted or get a new password | `dit-server/tests/team.rs`: `an_admin_who_is_removed_or_loses_the_role_leaves_no_working_invite`, `a_password_reset_ends_the_links_and_invites_the_account_made`; `dit-core/tests/team.rs`: `the_invites_one_admin_made_end_together_and_stay_ended` |
| 2026-12-29 | A change to people, invites or reset links asks again, once it holds the lock, whether its maker is still signed in and an admin | `dit-server/src/team.rs`: `a_change_that_waited_is_refused_when_its_maker_is_no_longer_an_admin` |

## Known and accepted

Risks that are open on purpose. The weekly run does not clear these; a fix does.

| Date | Risk | Why it stays, and what would close it |
| --- | --- | --- |
| 2026-12-29 | The write lock ends with its process through a lock of the operating system, which is per machine. A clone on a folder that two machines, or a Mac and a container on it, write to at the same time could see a live lock as abandoned. | Sharing one clone that way was never supported, and SQLite in the same folder does not allow it either. A lock on the network would be needed to close it. |
| 2026-12-29 | A save commits git's whole index. When the branch moved and the index did not, the next save silently reverts that commit: after a commit in a second worktree of the same branch (`git worktree add --force`), after a push into the clone with `receive.denyCurrentBranch=ignore`, or after the lock of a killed git was removed without `git reset`. Plain git commits in the clone itself are safe, also with the editor open. | Each needs unusual git use in the clone, and the runbook adds the `git reset`. Comparing the index with `HEAD` before a save, or committing only the save's own paths, would close it. |
