---
id: 0040
title: "A team server never stays stopped in a rebase: it keeps its own commits, puts them on a `dit-held/…` branch on the forge, and catches up when a developer merges that branch"
status: accepted
date: 2026-12-29
amends: [0036, 0037]
---

## Context

On a team server (`dit serve`, ADR 0037) the background sync loop (ADR 0036) rebases the server's
clone onto the forge. When the same lines changed on both sides, the rebase stops and the clone is
left mid-rebase on purpose (`crates/dit-vcs/src/sync.rs:116-127`), and the loop then only reports
`needs a human` (`crates/dit-core/src/sync_loop.rs:220-221`).

That is right for a developer, who is at the clone and finishes the rebase there. On a server it
breaks two promises:

- **Every save in that workspace fails.** A write is `git add` + `git commit`
  (`crates/dit-core/src/lib.rs:479-518`), and git refuses to commit while files are unmerged. The
  failure is a `VcsError`, which the server answers as HTTP 500 with git's own text
  (`crates/dit-server/src/error.rs:112-115`). Reproduced on 0.20.2 in containers
  (`docs/team-server-verification.md`, row "Conflict") and on 0.21.0 in a throwaway repository
  (Verification, 1).
- **It cannot be resolved from a clone**, although ADR 0037 §5 says "Resolving it is a developer's
  job, from a clone". The stopped rebase exists only in the server's clone, and the server's commits
  were never pushed. The only way out is git in a shell on the server
  (`docs/team-server.md`, "Finish a merge").

What must hold in any fix: nobody's work is silently lost; the shared `main` branch is never
force-pushed and nothing already on it is rewritten; a conflict stays a state on `SyncReport`, never
an `Err` (DESIGN §16.5); only `dit-vcs` runs git (I3).

## Options considered

| Option | Cost | Consequence |
|---|---|---|
| Keep the clone stopped; make the save fail with a clear message | An error text | Still no saving until an operator uses a shell on the server; still not resolvable from a clone |
| Undo the rebase, then move the server's `main` to the forge's and keep the server's commits only on a branch | A reset, a branch | The server follows the forge, but what people wrote in the browser disappears from their pages until a developer merges it. To a non-developer that is lost work |
| Replay commit by commit, skip only the ones that collide, set those aside | A commit-by-commit rebase, bookkeeping for the skipped ones | Less disappears, but something still does, and a later change to a skipped file is skipped too. Much more machinery |
| Let the server pick a side, or commit the file with conflict markers | Little | The first deletes someone's text without telling anyone (Risk #0). The second puts markers in `main` |
| A resolve screen for admins in the browser | A new editor, new write path | Shows "conflict" to the people Risk #7 protects, and is a large feature. May come later; it would build on this decision |
| **Undo the rebase and stay on the server's own commits; push them, without force, to a `dit-held/…` branch on the forge; retry when a developer has merged that branch into `main`** | One `git rebase --abort`, one push to a branch, one state | Saving keeps working. Nothing disappears. A developer merges one branch in their own clone. The server takes in nothing from the forge until then, and says so as "Needs attention" |

## Decision

**On a team server, a rebase that stops on a conflict is undone at once, under the same write lock.
The server keeps working on its own commits, publishes them on a branch of the forge, and reports
the state `held`. A developer merges that branch into `main`; the server's next sync then succeeds
with the ordinary rebase.**

1. **Undo, do not stay stopped.** When the loop's rebase reports a conflict, `dit-vcs` runs
   `git rebase --abort` before the write lock is released. The clone is back on `main` at the commit
   it had, with a clean tree, so the next save commits as usual. A stopped rebase found at the start
   of a sync (a crash or a kill midway, or a server that was already stuck before it was upgraded)
   is undone the same way, before the loop looks whether another process already syncs. If commits
   were made on top of the stopped rebase, they are kept under a local ref `refs/dit/undone/…` first.
   **What is kept there is reported at every sync** (state `set aside`, "Needs attention") until the
   ref is removed or its changes are in the forge's `main`. A git that was killed also leaves
   `.git/index.lock` and `.merge_file_…` copies, and with them neither the undo nor any save works;
   point 9 says which of them the loop may remove. A rebase that fails for another reason
   than a conflict is undone too, but it is not held: it is reported as the failure it is.
2. **Publish what is held.** The server's unpushed commits are pushed to
   `dit-held/<first 12 characters of the oldest unpushed commit's id>` on the forge, with a plain
   push: never `--force`, never to `main`. The name comes from git alone, so it survives a restart,
   stays the same while the server keeps adding commits, and differs between servers and between
   incidents. Later saves go to the same branch as fast-forwards. A local ref
   `refs/dit/held/<same id>` records the last commit this server **successfully** pushed there. It
   does not move when a push fails. A held branch that is missing on the forge (some forges delete a
   branch when its pull request is closed) is pushed again.
3. **Report it as a state.** `SyncReport` keeps listing the files in `needs_human` and gains
   `held`, which names the branch and says whether it reached the forge. The loop's state is `held`;
   it counts as "Needs attention". If the push of the branch fails (no network, a branch rule on the
   forge), the state is still `held`, the commits stay safe in the clone, and the push is tried again
   at every sync.
4. **Recover with the ordinary rebase.** While held, the loop still fetches at every tick but does
   not rebase again until the oldest unpushed commit changes or the forge's `main` moves. Then the existing code path runs: commits
   already in `main` are not replayed, later ones are replayed on top, and the result is pushed.
   Nothing is special-cased, so nothing can be lost or applied twice by DIT.
   While others push to `main` this costs one short rebase per push; in exchange a squash merge, or
   a change that takes the collision away, frees the server without a restart.
   After a sync that leaves nothing unpushed, the server deletes a `dit-held/…` branch it made, but
   **only when every change on it is provably in the forge's `main`**: the branch's tip is in
   `main`'s history, or each of its commits has a commit with the same patch there
   (`git cherry`; a merge commit has no patch to compare and counts as missing). Who pushed the tip
   proves nothing: an operator may have reset the clone while it was held, and then the branch is
   the only place left with the changes. The deletion names that tip
   (`--force-with-lease=<ref>:<tip>`), so the forge refuses it if someone pushes in between. Any
   other branch stays and is named at every sync (`set aside`) until a developer merges it or
   deletes it. A replay settled by the merge driver, or a squash of a merge with edits, has another
   patch, so its branch stays although nothing is missing: a leftover branch with a notice is better
   than a lost change.
5. **The developer merges.** A merge keeps the commits' ids, so the server's next sync has nothing
   left to replay. A squash, rebase or cherry-pick makes new commits; the server then replays its
   own onto them, which succeeds when the text is the same and collides again when it was edited
   (Verification, 4). The cure can always be repeated: merge the held branch into `main`.
6. **A developer's own `dit sync`, `dit sync --watch` and local `dit ui` do not change.** They still
   leave the rebase stopped. The person who must resolve it is at that clone, and the stopped rebase
   is where they do it; undoing it would hide the files from the only person who can fix them, and
   pushing a branch for "someone else" has no one to go to. Holding is switched on by the caller
   (`SyncOptions::on_conflict`), and only `dit serve` switches it on, **only for clones under its
   own `--root`**. The list of workspaces may also name a person's clone elsewhere on the machine; a
   rebase stopped there, also one of their own `git rebase -i`, is not the server's to undo.
7. **A write never fails with git's text because of a stopped rebase.** `Dit::transaction` refuses
   to begin while a rebase is in progress, in every mode, with `DitError::Refuse`: HTTP 409 and a
   sentence that says nothing was saved and what to do. The check is part of taking the write lock,
   so every write that commits has it, not only a transaction. On a team server this can only be seen
   between a start after a crash and the first sync that works (seconds, or about a minute when git
   was killed too), or when the undo itself fails.
8. **A write lock ends with its process.** `write.lock` is a file, and a killed server left it
   behind: after the restart every save and every rebase found the workspace "busy" for ever. The
   holder now also has the operating system's lock on `write.lock.os` (`File::try_lock`, Rust 1.89,
   no new dependency) and writes a mark into `write.lock` that says so. Whoever gets the operating
   system's lock and finds a marked `write.lock` knows that its holder is dead, and takes over.
   - The operating system's lock is on a second file that is never removed. On `write.lock` itself,
     which is removed at every release, two processes could each hold "the" lock on different files.
     On Windows a locked file also could not be read for the holder's name.
   - Without the mark the holder is an older DIT, which may be alive: nothing is taken over.
   - A process id proves nothing: ids are reused, and a container starts at 1 again.
   - A `write.lock` that is empty for more than ten seconds was cut off by a power failure; a holder
     writes its name at once. It is taken over too.
   - Whoever takes over writes down, in `write.lock.dead`, when the dead holder took the lock and when
     that was noticed.
   - What still cannot be recognised (an older DIT's file, a file system without such locks, a
     holder that hangs) is reported as "Needs attention" when a lock is older than five minutes.
9. **git's own lock is removed only on evidence, never by its age.** An operator who runs
   `git commit -a` in the server's clone and takes minutes over the message holds `.git/index.lock`
   all that time. Without it git moves the branch but cannot write the index, and the next save
   commits the old index: the operator's change is reverted, on the forge too. So a file is removed
   only when all of this is true:
   - a DIT that held the write lock of this clone died (`write.lock.dead`);
   - the file was made after that DIT took the lock, and before somebody took over and before this
     server's loop started;
   - a minute has passed since the takeover, so no git the dead DIT started still runs;
   - the index lock is **empty**. git fills it before it opens an editor or moves the branch. A lock
     with content may therefore be a person's, or hold the only index that fits the branch.

   In every other case the file stays. When git's lock is older than a minute the workspace shows
   "Needs attention" and names it; the state clears when git finishes.

What people see on a team server: a **viewer** and a **member** see no change, and saving works. They
do not get what developers and AI sessions push until the branch is merged. An **admin** sees
"Needs attention" on the workspace in Settings, with a sentence that names the branch and the files
and says who does what. None of it uses the words commit, rebase or conflict (Risk #7).

### Invariant check

- I1: no file is written outside a transaction. The local ref is written by git, through `dit-vcs`.
- I3: the abort, the branch push, the ref and the branch deletion are new functions on
  `dit_vcs::Repo`; `dit-core` only passes an option and reads the report.
- I6: the merge driver is untouched, and it still runs for the rebase on the server. See the first
  consequence for the developer's merge.
- I7, I11: the branch name is made from a commit id and the destination is the remote an admin
  configured. Nothing in a repository file chooses either.
- DESIGN §16.5: the conflict is still a field on `SyncReport`. The new refusal in
  `Dit::transaction` is about a write that cannot be made, like `Busy`; it is not a sync result.

## Consequences

- **The developer's merge runs in their clone, outside `dit sync`.** DIT's check that the merge
  driver is configured guards `dit sync`, not a `git merge` typed by hand. In a clone without the
  driver, git merges issue files line by line; colliding lines still get markers, so nothing is
  dropped silently, but fields the driver would have merged need a person. The runbook therefore
  starts with `dit install-driver` and `dit doctor`.
- While a workspace is held, the server is cut off from incoming changes. Claims and statuses made
  by developers and AI sessions do not show in the browser, and more collisions can pile up. The
  state is meant to be short; nothing forces that.
- A developer who pushes the merge with `dit sync` or `git pull --rebase` while `main` moved gets
  the merge flattened into new commits, and the server stays held until the branch is merged again
  (Verification, 4). A `dit` command for taking in a held branch would close this; it is not part
  of this decision.
- If `main` changes so that the collision disappears and the server recovers by itself after a
  restart, while a developer is also merging the old held branch, the same changes can reach `main`
  twice as different commits. Their content is equal, so files do not change, but the history shows
  both.
- A server that was stuck before the upgrade frees itself at the first sync. Edits an operator had
  half made in the stopped files are discarded by the abort (Verification, 2). The release notes
  must say: finish or copy them before upgrading.
- The operating system's lock is per machine. A clone on a shared folder that two machines, or a Mac
  and a container on it, write to at the same time could see a live lock as abandoned. DIT never
  supported that (SQLite in the same folder does not either).
- Only the DIT process holds the lock. If it alone is killed, a git it started may run on for a
  moment; git's own lock on the index still keeps the two apart. A service manager kills both.
- If the process dies between pushing a held branch and recording it, and the workspace recovers
  before the next push, the server does not know the branch is its own and leaves it on the forge.
- The forge gets branches named `dit-held/…`. A branch rule that blocks them, or CI that runs on
  every pushed branch, is something the operator has to know; the runbook says so.
- The server's `main` and the forge's `main` are never rewritten by this. The server's own unpushed
  commits are rewritten only by a rebase that succeeds, as today.
- ADR 0036 §1 ("a conflict stops the loop until resolved") now holds for a developer's machine only.
  ADR 0037 §5's last point becomes true as written.

## Verification

Run on 2026-12-29 with git 2.56.1 and the released `dit` 0.21.0, in temporary directories with
their own `HOME` and `XDG_CONFIG_HOME`: a bare "forge", a "server" clone and a "dev" clone, each
with `dit install-driver`. Both sides changed the same line of `docs/plan.md`.

**1. The failure.**

```
$ dit sync                                   # in the server clone
needs a human: docs/plan.md — both sides changed this file; conflict markers are in place
$ dit issue new "During conflict"
dit: `git commit -m "create During conflict\n\nDit-Author: alice"` failed:
error: Committing is not possible because you have unmerged files.
fatal: Exiting because of an unresolved conflict.
```

**2. The abort gives back a clean clone, and discards hand edits in the stopped file.** A line was
appended to `docs/plan.md` and an untracked file made, then:

```
$ git rebase --abort; git status --short; git branch --show-current; git log --oneline -1
?? untracked.txt
main
abf65a5 server edits plan
$ grep -c "operator note" docs/plan.md
0
$ dit issue new "After abort"
#1 QEPC40G After abort
```

**3. Held branch, developer merge, recovery with today's sync code.**

```
$ git push origin HEAD:refs/heads/dit-held/abf65a564742        # server; no force
 * [new branch]      HEAD -> dit-held/abf65a564742
$ dit issue new "Second while held"; git push origin HEAD:refs/heads/dit-held/abf65a564742
   dbd8f40..90c3c26  HEAD -> dit-held/abf65a564742             # a fast-forward
$ git fetch origin; git merge origin/dit-held/abf65a564742     # dev
CONFLICT (content): Merge conflict in docs/plan.md
$ (edit) ; git add docs/plan.md; git commit; git push origin main
   e763b1d..f492199  main -> main
$ dit issue new "Third, after dev fetched"; dit sync           # server
pulled 2 commits, pushed 1, 0 fields auto-merged
$ git log --oneline --graph
* 564bd66 create Third, after dev fetched
*   f492199 merge what the team server held
|\
| * 90c3c26 create Second while held
| * dbd8f40 create After abort
| * abf65a5 server edits plan
* | e763b1d dev edits plan
|/
* 85fa030 seed
```

Ahead 0, behind 0, no commit subject twice, and the held commits kept their ids in `main`.
`git push origin --delete dit-held/abf65a564742` then removed the branch, and a local ref under
`refs/dit/held/` was not sent by `git push origin main`.

**4. Resolving by rebase does not free the server; merging again does.** Another clone pushed to
`main` after the developer's merge commit, and the developer ran `dit sync`: the rebase dropped the
merge, stopped on `docs/plan.md` again, and after it was finished `main` held three new commits
(`bef966d`, `da82db0`, `0fd118d`) in place of `abf65a5`, `dbd8f40`, `90c3c26`. The server's sync
then reported `needs a human: docs/plan.md` again. The developer ran
`git merge origin/dit-held/abf65a564742`, kept `main`'s text with `git checkout --ours docs/plan.md`,
committed and pushed; the server's next sync said `pulled 6 commits, pushed 0` and was level with
`main`. `git rebase --rebase-merges` was tried as a way to keep the developer's merge: it stops on
the same file again, so it is no shortcut.

**5. A held push never overwrites.** After another clone pushed a commit onto the held branch, the
server's plain push of a newer commit was refused (`! [rejected] HEAD -> dit-held/x (fetch first)`)
and the branch on the forge was unchanged.

**6. The lease guards a deletion.** With git 2.56.1 a developer pushed a commit onto `dit-held/x`
after the server had pushed `e4dab18` there:

```
$ git push --force-with-lease=refs/heads/dit-held/x:e4dab18… origin :refs/heads/dit-held/x
 ! [rejected]        (delete) -> dit-held/x (stale info)
$ git ls-remote origin refs/heads/dit-held/x
b3b4f60be566e44ff977426f1fd8f3061e994af2	refs/heads/dit-held/x
$ git push --force-with-lease=refs/heads/dit-held/x:b3b4f60… origin :refs/heads/dit-held/x
 - [deleted]         dit-held/x
```

**7. After the review: reset while held, a kill in a rebase, a rebase elsewhere.** With the built
`dit serve` on macOS, in temporary directories:

- While held, `git reset --hard origin/main` on the server: the state became `set aside`, the forge
  kept `dit-held/16e12d952909` with both changes; after a developer merged it, `synced`, branch gone.
- `kill -9` of the server and its git inside the merge driver left `write.lock`, `index.lock` and
  the stopped rebase. A save was refused with a sentence; 61 s after the restart (sync every 2 s) the
  workspace was `synced` and saving worked.
- A paused `git rebase -i` with an uncommitted edit in a registered clone outside `--root` was
  untouched.
- With `head-name` missing from `.git/rebase-merge`, `git rebase --abort` fails and the state is
  `failed`. The steps in the runbook brought the workspace back.

Not run when this was decided: the new code. Its tests are listed in
`docs/plans/team-server-held-changes.md`; the container run of `docs/team-server-verification.md`
has to be repeated for the "Conflict" row once it is built.
