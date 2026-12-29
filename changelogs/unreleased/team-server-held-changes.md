# A team server keeps saving when changes collide

- When people on a team server and developers on the forge change the same lines, saving in that
  workspace goes on. Before, every save failed until somebody finished the merge in a shell on
  the server.
- The server puts its waiting changes on a branch of the forge, `dit-held/…`. **Settings →
  Workspaces** shows an admin "Needs attention" with the branch, the files and what to do: a
  developer merges that branch into `main` from their own clone. The server then catches up by
  itself and removes the branch, unless somebody else's commits are on it.
- Until that merge, the workspace takes in nothing new from the forge.
- A write while a sync is stopped halfway is refused with a sentence that says what to do,
  instead of git's own error. This is also so in your own clone.
- `dit serve` prints sync warnings, so `journalctl -u dit` shows why a workspace does not sync.
- `dit sync`, `dit sync --watch` and `dit ui` still leave a collision for you to finish.

**Before you upgrade a server** that shows `needs a human`: the new version undoes the
unfinished merge at its first sync. Edits somebody had half finished by hand in those files on
the server are lost, so finish them or copy them first. Saved changes are kept.
