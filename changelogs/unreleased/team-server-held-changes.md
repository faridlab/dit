# A team server keeps saving when changes collide

- When people on a team server and developers on the forge change the same lines, saving in that
  workspace goes on. Before, every save failed until somebody finished the merge in a shell on
  the server.
- The server puts its waiting changes on a branch of the forge, `dit-held/…`. **Settings →
  Workspaces** shows an admin "Needs attention" with the branch, the files and what to do: a
  developer merges that branch into `main` from their own clone. The server then catches up by
  itself and removes the branch once every change on it is in `main`. A branch with anything else
  stays, and the page says so.
- Until that merge, the workspace takes in nothing new from the forge.
- A write while a sync is stopped halfway is refused with a sentence that says what to do,
  instead of git's own error. This is also so in your own clone.
- `dit serve` prints sync warnings, so `journalctl -u dit` shows why a workspace does not sync.
- A server that was killed in the middle of a write or a sync recovers by itself after the
  restart. Before, the workspace stayed "busy" until somebody removed `write.lock` by hand. This
  works for every DIT command, once the DIT that was killed is this version too.
- git's own lock in the server's clone is removed only when a killed DIT left it. A `git commit`
  with the editor open is never disturbed; after a minute the page says that git is at work.
- Building DIT from source needs Rust 1.89.
- `dit sync`, `dit sync --watch` and `dit ui` still leave a collision for you to finish.

- Only clones under the server's `--root` are handled this way. Your own clone elsewhere on that
  machine is left alone.

**Before you upgrade a server** that shows `needs a human`: the new version undoes the
unfinished merge at its first sync. Edits somebody had half finished by hand in those files on
the server are lost, so finish them or copy them first. Saved changes are kept.
