# Plan: a team server holds colliding changes on a branch

**Status:** accepted 2026-12-29 · **Owner:** @faridlab ·
**Decision:** [ADR 0040](../adr/0040-a-team-server-holds-colliding-changes-on-a-branch.md)

On a team server, a background sync that collides with the forge no longer leaves the clone stopped
in a rebase. The server undoes the rebase, keeps working on its own commits, pushes them to a
`dit-held/…` branch on the forge and reports the state `held`. A developer merges that branch into
`main` from their clone, and the server's next sync succeeds with the code that exists today.
A developer's own `dit sync`, `dit sync --watch` and local `dit ui` behave as before.

A review of the finished code found ways to lose or block work; what changed is marked "after review"
below, and the reasons are in the decision record.

Line numbers are those of commit `38e508c`; the sync state `cannot sync` and the fetch and push
failure classes (`dit_vcs::RemoteFailure`) were added after it.

## Behaviour

`Hold` is the mode of a team server's loop; `Stop` is every other caller and is today's behaviour.

### One sync in `Hold` mode (`dit_vcs::sync_guarded`)

1. If a rebase is in progress: take the guard (the write lock), look again, `git rebase --abort`,
   release. If `HEAD` has changes that neither `main` nor `origin/main` has, a save may be among
   them, so `refs/dit/undone/<id>` keeps them first. An error here is returned; the next sync tries
   again. After review: an empty `index.lock` and git's `.merge_file_…` copies are removed when a DIT
   that was killed in this clone can have left them (point 9 of the decision), and every sync names what is under `refs/dit/undone/` in `report.notices` until the ref
   is gone or its changes are in `origin/main`.
2. Fetch. Count `behind` (`HEAD..origin/main`).
3. If `behind > 0`, after the merge driver check:
   - Find the oldest unpushed commit (`git rev-list --reverse origin/main..HEAD`, first line). The
     held branch name is `dit-held/` + its first 12 characters.
   - If `opts.last_held` names that same branch and `origin/main` is where it was then (after
     review): do not rebase. Go to step 5 with
     `last_held.paths`.
   - Otherwise take the guard and rebase. On `Conflicted(paths)`: `git rebase --abort` **before**
     the guard is dropped, then step 5. On an error that left the rebase stopped (for example a
     commit that could not be signed): abort it too, and return the error; that is not held. On
     `Clean`: continue as today.
4. Push `main` with today's retry loop (`sync.rs:139-153`). When the sync ends with nothing
   unpushed: step 6 for every local ref under `refs/dit/held/`. Return the report.
5. Publish and report:
   - Read `HEAD` once, as a commit id. If `refs/dit/held/<id>` is not that commit, or the branch is
     missing on the remote (`git ls-remote`): `git push origin <commit>:refs/heads/dit-held/<id>`.
     No `+`, no `--force`. A failure is kept as text, not returned.
   - Only after a push that succeeded: `git update-ref refs/dit/held/<id> <commit>`. The ref is the
     last commit successfully pushed, never `HEAD`, and a failed push does not move it.
   - `report.needs_human` = the paths; `report.held = Some(HeldCommits { .. })`; return `Ok`.
6. Deleting a held branch, never with someone else's commits on it. Ask `git ls-remote origin
   refs/heads/dit-held/<id>` for its tip:
   - no answer (offline): keep the local ref for the next sync;
   - no such branch: remove the local ref;
   - every change on it is in `origin/main` (after review): the tip is an ancestor, or
     `git cherry` finds each commit's patch there and no merge commit is missing:
     `git push --force-with-lease=refs/heads/dit-held/<id>:<tip> origin :refs/heads/dit-held/<id>`,
     then remove the local ref. If someone pushed in between, the forge refuses; the local ref
     stays and the next sync looks again;
   - any other tip: keep the branch and the local ref, and say so in `report.notices` at every sync
     until a developer merges or deletes the branch (after review).

   Never an `Err` for the sync.

### States

| The clone is | What the loop does | State reported | Saving |
| --- | --- | --- | --- |
| Level with the forge, or only ahead, or only behind | Today's fetch, rebase, push | `synced` | Works |
| Diverged, the rebase is clean | Today's path; then deletes its own held branches, if any | `synced` | Works |
| Diverged, the rebase collides (first time, or the oldest unpushed commit changed, or after a restart) | Rebase, abort under the lock, push the held branch | `held` | Works |
| Held, nothing merged on the forge yet | Fetch only; push the held branch if `HEAD` moved | `held` | Works; new commits join the held branch |
| Held, the forge refuses or cannot take the branch | As above; the push is tried at every sync | `held`, with the reason | Works; the commits are only on the server |
| Held, a developer pushed onto the held branch itself | The server's next push is refused (not a fast-forward) and is not forced | `held`, with the reason | Works |
| Held, and the held branch was deleted on the forge before it was merged | Pushes it again | `held` | Works |
| Level with the forge again, and the held branch has a commit that is not in `main` | The branch stays on the forge and is named at every sync | `set aside` | Works |
| Level with the forge, and `refs/dit/undone/` has changes that are not in `main` | They stay; the ref is named at every sync | `set aside` | Works |
| The write lock is older than five minutes and not recognised as abandoned | Names the holder and the file | `cannot sync` | Refused as busy |
| git's `index.lock` is older than a minute, and not shown to be a dead DIT's | Touches nothing, names the file | `cannot sync` | Refused |
| A registered clone outside the server's `--root` | `Stop` mode | as on a developer's machine | As there |
| The rebase fails without a conflict | Undoes it, returns git's error | `failed` | Works |
| Held, `main` on the forge now contains the held branch (a merge) | Rebase: a fast-forward, or a replay of only the later commits; push; delete the held branch | `synced` | Works |
| Held, a developer resolved by rebase, squash or cherry-pick | `main` moved, so one new attempt (after review). The same text: it succeeds, and the branch goes, or stays with a notice when its patches differ. Edited text: collides again | `synced`, `set aside` or `held` | Works. Cure: merge the held branch into `main` |
| Stopped in a rebase at start (crash, kill, or stuck before the upgrade) | Step 1, then as "diverged" | `held` or `synced` | Refused with 409 until the first sync has run (seconds; about a minute when git was killed too) |
| Stopped in a rebase and the abort fails | Returns the git error | `failed` | Refused with 409 |
| A stray file in the clone | Unchanged: no rebase | `dirty tree` | Works |
| Offline | Unchanged. `last_held` is kept in memory | `offline` | Works |
| `Stop` mode (a developer's machine), rebase collides | Unchanged: the rebase stays stopped | `needs a human` | Refused with the new message until the developer finishes or aborts |

Push race on `main` after a clean rebase: unchanged, the retry loop fetches and rebases again; a
collision in a retry goes to step 5 like any other.

### Texts

| Where | Text |
| --- | --- |
| `SyncState::label` | `held` |
| `SyncState::detail`, branch on the forge | {n} change(s) made on this server wait on the forge as branch {branch}. The same lines changed here and on the forge in: {paths}. A developer merges that branch into main from their own clone; this server then catches up by itself. |
| `SyncState::detail`, branch not on the forge | {n} change(s) made on this server could not be combined with the forge (the same lines changed in: {paths}) and could not be sent there as branch {branch}: {reason}. Nothing is lost and saving still works; the server tries again at every sync. |
| `ConflictInfo::detail` when held | `changed here and on the remote; this clone keeps its own version until the held branch is merged` |
| Settings → Workspaces (`ATTENTION_WORDS`) | `held`: `changes made here wait for a developer to combine them with the forge` |
| Settings → Workspaces, under a held workspace | The `detail` sentence as visible text (today it is only a tooltip) |
| `Dit::transaction` while a rebase is in progress (`DitError::Refuse`, HTTP 409) | ``nothing was saved: this workspace stopped halfway through a sync, and that has to be finished first. On a team server it clears by itself within a few minutes, so try again; in your own clone, `git status` shows what to finish.`` |

`{n} change(s)` is written out as "1 change" or "3 changes"; `{reason}` is the plain sentence for
the kind of failure (`RemoteFailure::explain`) or, when the branch moved on, that someone else added
changes to it. git's own message follows on the next lines, as for `cannot sync`, and the page shows
only the first line. None of the browser texts use the words commit, rebase or conflict (DESIGN §9, Risk #7).

## Code changes

### `dit-vcs` (test-first)

`crates/dit-vcs/src/git.rs`, beside `push` (`:737`) and `rebase` (`:783`):

```rust
/// Undo a stopped rebase: back on the branch, at the commit it had.
pub fn rebase_abort(&self) -> Result<(), VcsError>;               // git rebase --abort
/// The oldest commit HEAD has that `remote/branch` does not.
pub fn oldest_unpushed(&self, remote: &str, branch: &str) -> Result<Option<String>, VcsError>;
/// Push one commit to another branch of the remote. Never forced.
pub fn push_commit_to(&self, remote: &str, commit: &str, branch: &str) -> Result<(), VcsError>;
/// Record (or forget) the last commit this clone pushed to the held branch `id`.
pub fn mark_held(&self, id: &str, pushed: &str) -> Result<(), VcsError>; // update-ref refs/dit/held/<id>
pub fn unmark_held(&self, id: &str) -> Result<(), VcsError>;             // update-ref -d
pub fn held_marks(&self) -> Result<Vec<(String, String)>, VcsError>;     // for-each-ref refs/dit/held
/// The commit a branch of the remote is at now; `None` when there is no such branch.
pub fn remote_tip(&self, remote: &str, branch: &str) -> Result<Option<String>, VcsError>;
/// Delete a branch on the remote, only while it is still at `tip`.
pub fn delete_remote_branch_at(&self, remote: &str, branch: &str, tip: &str) -> Result<(), VcsError>;
```

`crates/dit-vcs/src/sync.rs`:

```rust
/// What a sync does when its rebase stops on a conflict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnConflict {
    /// Leave the rebase stopped for the person at this clone.
    #[default]
    Stop,
    /// Undo the rebase and publish the unpushed commits on a held branch.
    Hold,
}

/// The unpushed commits a `Hold` sync set aside on a branch of the remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCommits {
    pub branch: String,              // dit-held/abf65a564742
    pub commits: usize,              // remote/branch..HEAD
    pub paths: Vec<PathBuf>,         // the files the rebase stopped on
    pub push_error: Option<String>,  // None: the branch on the remote is at HEAD
}
```

- `SyncReport` (`:29`) gains `pub held: Option<HeldCommits>` and `pub notices: Vec<String>`,
  sentences for the log (`dit-vcs` has no logger).
- `SyncOptions` (`:37`, default at `:64-73`) gains `pub on_conflict: OnConflict` and
  `pub last_held: Option<HeldCommits>`; add both to its `Debug` impl (`:51-62`).
- `sync_guarded` (`:86-155`): step 1 before the loop at `:99`; step 3 around `:111-113`, where the
  abort must run before `drop(held)`; the `Conflicted` arm (`:116-128`) keeps today's body for
  `Stop` and does step 5 for `Hold`; step 4 before `return Ok(report)` at `:142`.
- `crates/dit-vcs/src/lib.rs:27`: export `HeldCommits` and `OnConflict`.

### `dit-core` (test-first)

`crates/dit-core/src/sync_loop.rs`:

- `SyncState` (`:38-56`): add `Held(HeldCommits)`; `label` (`:60`) and `detail` (`:73`) as in Texts.
- `SyncLoop` (`:93-106`): add `on_conflict: OnConflict` (default `Stop`) and
  `held: Option<HeldCommits>`; a builder `pub fn holding(mut self) -> SyncLoop`.
- `tick` (`:184-205`): pass both to `sync_once`; afterwards `Held(h)` stores `Some(h)`, `Synced`
  stores `None`, every other state leaves the memory as it is.
- `sync_once` (`:211`): two more parameters, `on_conflict: OnConflict` and
  `last_held: Option<HeldCommits>`, put into the `SyncOptions` at `:229`. The early return at
  `:220-221` applies in `Stop` mode only. A new arm before `:234`:
  `Ok(report) if report.held.is_some()` gives `SyncState::Held`.
- `LastSync::needs_attention` (`:297-301`): add `"held"`. `last_sync` (`:319-333`) already warns
  for any state it does not list, so `dit doctor` needs no change.
- `supervise` (`:341`) and `reload_loops` (`:364`, `:384`): rename the `confined` parameter to
  `team_server`; a team server's loop is `sync.confined().holding()`.

`crates/dit-core/src/arrivals.rs:467`: pass `OnConflict::Stop, None`; map `SyncState::Held` like
`NeedsHuman` (it cannot occur in `Stop` mode, but the match must be complete).

`crates/dit-core/src/lib.rs`:

- `:101`: export `HeldCommits` and `OnConflict`.
- `Dit::transaction` (`:411-413`): after the lock is taken, `if self.repo.rebase_in_progress()`
  return `DitError::Refuse` with the text above. After the lock, so that it never sees the loop's
  own rebase.

`Dit::sync` (`crates/dit-core/src/coordination.rs:675-698`): when a push loses a race, the first
rebase was clean and the second one collides, `HEAD` did move and `report.pulled` is not 0. The index
is then rebuilt for a held sync too, because its tree is usable.

### `dit-cli`, `dit-server`, `apps/web`

- `crates/dit-cli/src/commands/workspace.rs:176-183`: the renamed parameter. Nothing else:
  `dit sync` and `dit sync --watch` (`commands/coordination.rs:12`, `:46`) stay in `Stop` mode.
- `crates/dit-server`: no code change. `Refuse` is already 409 (`src/error.rs:108-111`, tested at
  `tests/api.rs:275`), and `hub.rs:383-388` passes the stamp through.
- `apps/web/src/views/TeamSettings.tsx:173-177`: the `held` words; `:222-225`: for `held`, show
  `w.sync.detail` as text under the row.

## Commits, in order

Each is one reason, ends green on `just check`, and is signed off. Tests use real repositories in
temporary directories (`workspace_with_remote` in `crates/dit-vcs/tests/vcs.rs:86`, `two_machines`
in `crates/dit-core/tests/core`), with the conflict made as in
`sync_reports_conflicts_as_state_never_as_error` (`vcs.rs:198`) and `a_loop_leaves_a_conflict_alone`
(`sync_loop.rs:126`). Write the tests first and see them fail for the stated reason.

1. **Refuse a write while a rebase is stopped, with a sentence instead of git's text.**
   `dit-core`. Test `a_write_during_a_stopped_rebase_is_refused_and_says_what_to_do`
   (`tests/core/sync_loop.rs`): after a `Stop` sync that reports `needs_human`,
   `pc.transaction("x")` is `Err(DitError::Refuse(_))` whose text contains "nothing was saved";
   `git status` is unchanged. Fails today because `transaction` succeeds and the commit fails later
   with `VcsError::Git`.
2. **Give `dit-vcs` the git operations a held branch needs.** `git.rs` functions above. Tests in
   `tests/vcs.rs`: `aborting_a_stopped_rebase_restores_the_branch_and_a_clean_tree`;
   `pushing_to_a_held_branch_never_overwrites_it` (a second clone pushes onto the branch, the
   push is an `Err`, the remote branch is unchanged);
   `the_oldest_unpushed_commit_stays_the_same_while_commits_are_added`;
   `a_held_mark_is_listed_and_is_not_pushed_with_main`;
   `a_remote_branch_is_deleted_only_at_the_tip_that_was_checked`.
3. **Let a sync hold a conflict: undo the rebase and publish the commits on a branch.** `sync.rs`.
   Tests in `tests/vcs.rs`, all with `OnConflict::Hold`:
   - `a_held_sync_leaves_the_clone_clean_and_keeps_its_commits`: `needs_human` is not empty, `held`
     is `Some`, no rebase in progress, `HEAD` unchanged, the remote has `dit-held/<id>` at `HEAD`,
     the remote's `main` unchanged.
   - `a_held_sync_does_not_rebase_again_until_main_takes_the_branch`: with `last_held` passed back,
     a second sync leaves the working file's modification time alone and still returns `held`; a
     new local commit reaches the held branch.
   - `merging_the_held_branch_into_main_frees_the_clone`: the other clone merges the branch and
     pushes; the next sync is clean, ahead 0 and behind 0, every held commit id is an ancestor of
     the remote's `main`, no commit subject appears twice, and the held branch and its mark are
     gone. A variant adds one local commit after the other clone fetched.
   - `a_stopped_rebase_found_at_the_start_is_undone`: a `Stop` sync leaves the rebase, a `Hold`
     sync then ends `held` with a clean clone.
   - `a_held_branch_the_remote_refuses_is_reported_not_forced`: a `pre-receive` hook in the bare
     repository rejects `refs/heads/dit-held/*`; `push_error` is `Some`, the sync is `Ok`.
   - `the_guard_is_held_until_the_rebase_is_undone`: the guard's drop records whether a rebase was
     in progress at that moment; it must not be.
   - `a_held_branch_with_someone_elses_commits_is_never_deleted`: a developer merges the held
     branch, then pushes one more commit onto it without merging that; the server recovers, and the
     branch and the commit are still on the remote.
   - `the_mark_records_only_what_was_pushed`: a refused push leaves the mark where it was.
   - `a_rebase_that_fails_without_a_conflict_is_undone_and_not_held`.
   - `a_save_on_top_of_a_stopped_rebase_is_kept`.
   - `a_held_branch_deleted_before_it_was_merged_is_pushed_again`.
   - Keep `sync_reports_conflicts_as_state_never_as_error` unchanged: it proves `Stop`.
4. **Make a team server's sync loop hold conflicts and report `held`.** `sync_loop.rs`,
   `arrivals.rs`, `workspace.rs`. Tests in `tests/core/sync_loop.rs`:
   `a_holding_loop_keeps_the_workspace_writable_after_a_conflict` (state `Held`, then a transaction
   commits and the issue is in the index, then the commit is on the held branch);
   `a_holding_loop_catches_up_once_the_held_branch_is_merged`;
   `a_race_that_ends_held_still_updates_the_index`;
   `a_held_sync_needs_attention` (`last_sync_of` reads `held`, `needs_attention()` is true).
   `a_loop_leaves_a_conflict_alone` stays as it is. In `crates/dit-server/tests/team.rs`, beside the
   test at `:1117`: a stamp with `"state": "held"` shows `needs_attention: true`.
5. **Show an admin what a held workspace waits for.** `TeamSettings.tsx`. `just web-test`.
6. **Runbook, design and decision index.** See below.

## Documents to change (commit 6)

- `docs/team-server.md`
  - Table "When something is wrong" (`:319`): replace the `needs a human` row with:
    *Needs attention, `held`* · *People here and on the forge changed the same lines. Saving still
    works; nothing arrives from the forge until this is merged* · *A developer
    [merges the held branch](#merge-what-the-server-held)*.
  - Add a row: *"nothing was saved: this workspace stopped halfway through a sync"* · *The server
    was stopped in the middle of a sync* · *Wait a minute. If it stays, `journalctl -u dit`, then
    `as_dit git -C /var/lib/dit/workspaces/plan rebase --abort`*.
  - Replace the section "Finish a merge" (`:328-342`) with "Merge what the server held", for a
    developer in their own clone:

    ```bash
    dit install-driver && dit doctor            # the merge needs DIT's merge driver
    git fetch origin
    git switch main && git pull --no-rebase origin main
    git merge origin/dit-held/abf65a564742      # the name is in Settings → Workspaces
    # in each file git names: keep what is right, delete the <<<<<<< ||||||| ======= >>>>>>> lines
    git add docs/plan.md && git commit
    git push origin main                        # refused? git pull --no-rebase origin main, push again
    ```

    With these notes: merge it, do not rebase, squash or cherry-pick it, and do not push it with
    `dit sync`, because the server recognises its changes by their commit ids; if that happened,
    merge the branch once more, keep `main`'s text (`git checkout --ours <file>`), commit and push.
    The server says **In sync** within a minute and removes the branch itself, unless someone added
    commits to it that are not in `main`. If the state says the
    branch could not be sent to the forge, look for a branch rule that blocks `dit-held/*` or a
    read-only deploy key. CI that runs on every pushed branch will run on `dit-held/*` too.
  - "Upgrade and roll back": a server stuck in a stopped merge frees itself at the first sync after
    the upgrade; anything half edited by hand in those files is discarded, so finish or copy it
    first.
- `docs/team-server-verification.md`: do not change the 2026-12-29 rows. Add under "Not checked":
  the `held` flow, to be run in the same containers once it is released (collide a docs page; save
  an issue in the browser: 201; the forge has `dit-held/…`; merge it from the workstation; the
  server says `synced` and the branch is gone).
- `DESIGN.md` §5.3, Layer 1, "Background fetch": one sentence that a team server holds a colliding
  sync on a branch (ADR 0040). §16.5: add `held` to `SyncReport`.
- `docs/adr/README.md`, "Delivery, installing and the UI": a row for 0040.
- `docs/adr/0037-team-server-on-a-vps.md` and `0036-…`: not edited; 0040 amends them.

## Not in this change

- A `dit` command that takes in a held branch for the developer, which would also protect the merge
  from being flattened by `dit sync`.
- A notice for members and viewers that the workspace is not receiving changes.
- A second `dit sync` in a developer's clone that is already stopped in a rebase tries to push and
  prints git's "non-fast-forward" text. Seen while testing; separate fix.

## Decided by the owner, 2026-12-29

1. **Auto-abort after upgrade.** Yes: a server already stuck discards an operator's half-made hand
   edits in the stopped files, and the release note says so.
2. **Deleting the held branch.** The server deletes a branch it made once nothing is unpushed, but
   never one that holds someone else's commits (step 6).
3. **Who is told.** Only admins see the state.
