# DIT refuses a cache folder that came from git

`.dit-cache` is the folder where DIT keeps its index and sync notes on each machine. Someone who can push could commit
one on purpose, and DIT opened those files as if it had made them itself: they could show wrong data, or lead DIT to
write outside the workspace through a link.

- DIT no longer opens a `.dit-cache` that git tracks. It says so and names the repair: `git rm -rf .dit-cache`, then
  commit. DIT then builds a fresh index. Nothing is lost.
- `dit sync` and background sync do not take such a folder from the remote. The workspace goes on working, shows
  "Needs attention" on a team server, and syncs again once the folder is removed there.
- `dit doctor` reports it. Before, it said the folder was ignored because `.gitignore` listed it.
- The same holds for `.dit/code`, where DIT keeps the code map of a repository that is not a workspace.
- `dit-server` started in a subfolder keeps its token at the top of the workspace, no longer in that subfolder.

If your team committed `.dit-cache` by accident, DIT stops opening that workspace after the update. Run the two commands
above once and push.
