# Changelog

What changed for people who use DIT. Before 1.0 a minor version may change the file format, and says so here. The notes of a
release have the details, and what to do before and after you upgrade.

## [Unreleased]

- A release becomes public only when all its files are there. While 0.23.0 was being published, the one-line install failed for a
  while.
- The board, the issue list and the issue panel no longer call a finished issue overdue.

## [0.23.0] - 2026-12-30

Whole comments for AI agents, and clearer syncs. No file format changes. [Full notes](changelogs/v0.23.0.md)

- `dit ai page` shows the five newest comments in full when they fit. Before, it cut each one at 160 characters.
- A second `dit sync` after a stopped one names the files that still wait for you.
- `dit list | head` ends quietly instead of printing a crash message.
- A title, a lane or a comment can no longer clear the screen or pretend to be another line in the lists of the terminal.
- `install.sh` builds DIT from the public source where no ready-made build fits.

## [0.22.0] - 2026-12-29

Safer saves, a team server that keeps saving, and security fixes. [Full notes](changelogs/v0.22.0.md)

**Before you upgrade:** read "Before you upgrade" in the full notes if a team server shows `needs a human`, or if somebody
committed a `.dit-cache` folder. The index is rebuilt once, by itself.

- **Security:** a crafted file in a repository could stop DIT, or make it empty a file outside the repository. A `.dit-cache` folder
  that came with a repository is refused.
- A save commits only the files it changed.
- When people on a team server and developers change the same lines, saving goes on, and a developer merges the rest later.
- An admin can make a link to reset a forgotten password.
- `dit ai page` and `dit ready` also answer as JSON.
- An issue may hold a short text for AI sessions: `dit issue context set`.

## 0.21.0

Never published; 0.22.0 holds all of it. [Full notes](changelogs/v0.21.0.md)

- The code map reads Python and Dart too.
- `dit renumber --duplicates` repairs issue numbers that several issues share.
- `dit ai brief`, `news` and `dit arrivals` tell an agent what changed since it last looked.
- Pages can be digests of big sources and notes pinned to code. `dit doctor` says when they are out of date.

## [0.20.2] - 2026-10-11

- DIT stays out of repositories that are not workspaces. Before, `dit issue new` in a code repository committed an issue there.
- `dit wait` no longer fails with "database is locked".

## [0.20.1] - 2026-10-11

- `dit upgrade` updates a DIT from Homebrew through Homebrew.

## [0.20.0] - 2026-10-11

A team server, and Linux anywhere. No file format changes.

- `dit serve` runs one DIT for a whole team, with invites, roles and every change in the name of its author.
- Static Linux builds run on any distribution.
- The installer checks every download against its checksum.

## [0.19.0] - 2026-10-11

Two machines, one workspace. No file format changes.

- `dit workspace sync <name> on` keeps a workspace synced in the background.
- `dit wait` lets an AI session wait for work without polling.
- The browser can tell you when another session finishes an issue or comments.

## [0.18.0] - 2026-10-09

- The first version that anybody can download, from this repository.

Older versions were not published. Their changes are in the [history](https://github.com/faridlab/dit/commits/main).

[Unreleased]: https://github.com/faridlab/dit/compare/v0.23.0...main
[0.23.0]: https://github.com/faridlab/dit/releases/tag/v0.23.0
[0.22.0]: https://github.com/faridlab/dit/releases/tag/v0.22.0
[0.20.2]: https://github.com/faridlab/dit/releases/tag/v0.20.2
[0.20.1]: https://github.com/faridlab/dit/releases/tag/v0.20.1
[0.20.0]: https://github.com/faridlab/dit/releases/tag/v0.20.0
[0.19.0]: https://github.com/faridlab/dit/releases/tag/v0.19.0
[0.18.0]: https://github.com/faridlab/dit/releases/tag/v0.18.0
