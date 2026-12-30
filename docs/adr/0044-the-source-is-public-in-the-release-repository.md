---
id: 0044
title: "The source is public in faridlab/dit, beside the releases"
status: accepted
date: 2026-12-30
supersedes: "0035"
---

## Context

ADR 0035 made the source private and left `faridlab/dit` holding a README and the releases. ADR 0004
had planned to open the source. The owner decided on 2026-12-30 to publish it.

The history of the private repository names private projects in files that have since changed, so
that history cannot be published.

## Decision

- The source is public in `faridlab/dit`, the repository people already install from. Install and
  update addresses do not change.
- It is published as snapshots: one commit holds the whole source as it stands, on top of the
  commits `faridlab/dit` already has. The history of `faridlab/dit-cli` stays private.
- Development stays in `faridlab/dit-cli`. A new snapshot follows a release.
- Issues and pull requests from outside go to `faridlab/dit`. An accepted pull request is applied to
  `faridlab/dit-cli` with its author kept, and comes back with the next snapshot.
- GitHub Actions stay off in `faridlab/dit`. Releases are built in `faridlab/dit-cli` and uploaded,
  as in ADR 0035. Turning Actions on there needs the release jobs limited to one repository first,
  or a tag would build the same release twice.
- `scripts/install.sh` builds from the public source when there is no binary for a platform;
  `DIT_SOURCE_URL` still points it elsewhere.

## Consequences

- Anyone can read, build and change DIT under Apache-2.0. What was published cannot be taken back.
- Public history is coarse: a snapshot says what changed in a release, not commit by commit.
- Nothing about a private project may enter the source, its tests or its documents.
- Without Actions, checks on an outside pull request are run by the maintainer (`just check`).

Invariant check: none is touched. `dit upgrade` still connects only to the compile-time address of
ADR 0035.
