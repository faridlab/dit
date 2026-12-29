# A save commits only what it changed

- DIT committed everything in git's staging area. When the branch had moved without it (a commit
  from a second worktree of the same branch, a push into the clone, a git killed at a bad moment),
  the next save silently put the old text back. Now a save commits only its own files.
- git hooks work as before: what a hook formats or stages is part of the commit.
- A save that was killed halfway is finished by the next save or sync. Its files no longer stop
  the sync.
- What you staged yourself stays staged. Before, the next save in DIT committed it with its own
  message.
- A file that is older here than in the last commit is not saved over: DIT says so and names the
  command that brings it up to date. `dit doctor` lists such files.
- While a git merge, cherry-pick or revert is unfinished, DIT refuses to save. Before, a save
  finished it, or failed with git's own message. It also refuses, with a sentence, while another
  git holds the staging area.
- `dit init` in an existing project commits only the files DIT needs.
