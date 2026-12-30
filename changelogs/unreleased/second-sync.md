# A second sync says what the first one waits for

When a sync stops because both sides changed the same file, running `dit sync` again used to print
git's message about a rejected push. It now names the files that still wait for you. When they are
all marked as resolved, it says to run `git rebase --continue`. `dit sync` also lists the steps to
finish when it stops.
