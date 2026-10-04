---
id: 0034
title: "Pointing a code repository at the workspace that tracks it"
status: accepted
date: 2026-10-04
supersedes: null
---

## Context

A team often keeps its issues in a workspace of their own, a repository next to the
code or nested inside a monorepo. Agents work in the code repository, so `dit ai
init` (ADR 0021) installs nothing there: it refuses outside a workspace and says to
run `dit init`. That advice is wrong for this case. Turning the code repository into a
second workspace splits the issues in two.

An agent in the code repository has no way of knowing a workspace exists, which one it
is, or that `-W <name>` reaches it from any directory. People copied that note into
their agent files by hand, and the notes went stale.

## Decision

- **`dit -W <name> ai init` run inside a git repository that is not a workspace points
  that repository at the named workspace.** Without `-W` or `DIT_WORKSPACE` it uses
  the default workspace. With neither, it refuses and names both choices:
  `dit -W <workspace> ai init`, or `dit init` to make the repository a workspace.
- **It writes one marked block to `CLAUDE.local.md`** at the repository root. The block
  names the workspace and where its guide is (`dit -W <name> ai spec`). It also gives
  `-W` / `DIT_WORKSPACE`, says to search before creating an issue and to read an
  issue's relations before changing it, and notes that `dit code` needs no `-W`. The
  rest of the file is the person's and is kept as it is. Running the command again
  replaces the block, and changes nothing if the block is current.
- **`CLAUDE.local.md` is personal: nothing is committed**, and the team's `CLAUDE.md`
  is never touched. The workspace's name is a key in this machine's registry, so
  another person can have a different one. If git would not ignore the file, the
  command says so instead of editing `.gitignore`.
- `--all` and `--only` are refused in this mode. They choose tool files to install in
  a workspace and do not apply to a code repository.
- Pointing a workspace at itself, or at another workspace, is refused.

Invariant check:
- I1: the file is written through `dit_store::atomic`.
- I3: whether git ignores the file is asked through `dit-vcs`
  (`Repo::is_ignored`, `git check-ignore`).
- I5: no data goes into the workspace.
- I7: the block names commands for an agent to read; nothing runs them automatically.

## Consequences

- An agent in a code repository finds the workspace and its guide in a file it already
  reads, without anything being committed to the code repository.
- The block is written once per person and per machine, and goes stale only on a
  rename, which a re-run fixes.
- Agents that read only `AGENTS.md` or other committed files do not see it. A team that
  wants a committed pointer writes one itself, with a name everyone shares.

## Verification

- `dit-vcs` pins `is_ignored` against git's own answer for an ignored path, a path that
  is not ignored, and a path that does not exist.
- `dit-core` checks that the person's text is kept and that the block carries the
  workspace's name and commands. It also checks that a second run changes nothing, that
  no commit is made, that ignore status is reported, and that a workspace pointed at
  itself is refused.
- The CLI test runs `dit -W <name> ai init`, then `dit ai init`, in a separate code
  repository, and checks that `--all` is refused.
