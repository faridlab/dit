# Work from more than one machine

A laptop and a desktop, or a Mac and a Linux PC, can share one workspace.
Git carries everything: no extra server, no account. Push the workspace to
any git remote you both can reach, then on each machine:

```bash
git clone <your-workspace-remote> && cd <workspace>
dit install-driver                   # register the merge driver; sync refuses to run without it
dit workspace add . --name <name>
dit workspace sync <name> on         # sync in the background while dit ui runs
export DIT_ME=<you>-<machine>        # one name per machine, e.g. farid-mac and farid-pc
```

- **Background sync** pulls every 15 seconds and pushes a few seconds after
  each commit, for as long as `dit ui` (or the macOS menu bar app) runs. On a
  machine without the UI, `dit sync --watch` does the same in a terminal. It
  is switched on per machine, never by the repository.
- **AI sessions don't poll.** `dit wait ready --lane <lane>` or
  `dit wait '#12'` blocks until that holds, then prints what other sessions
  finished and what became ready. Run it in the background.
- **When something stops it**, such as an uncommitted file or a merge
  conflict, `dit doctor` says what and where.

A separate `DIT_ME` per machine matters: claims and "what changed while I
waited" both go by that name.
