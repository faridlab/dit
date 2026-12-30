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
- It starts with one commit that holds the whole source, on top of the commits `faridlab/dit`
  already has. From then on DIT is developed there, commit by commit.
- `faridlab/dit-cli` is archived: read-only and private, with its full history. Two repositories to
  keep in step would only cause confusion.
- Issues and pull requests go to `faridlab/dit`.
- A release is built and published in `faridlab/dit` itself, so the workflow uploads each file once
  and needs no token for another repository.
- GitHub Actions start switched off there, as they were in `faridlab/dit-cli`. They have to be on
  while a release is built.
- `scripts/install.sh` builds from the public source when there is no binary for a platform;
  `DIT_SOURCE_URL` still points it elsewhere.

## Consequences

- Anyone can read, build and change DIT under Apache-2.0. What was published cannot be taken back.
- The history before 2026-12-30 is only in the archived repository. A document that names an older
  commit names one the public cannot open.
- Nothing about a private project may enter the source, its tests or its documents.
- While Actions are off, checks on a pull request are run by the maintainer (`just check`).

Invariant check: none is touched. `dit upgrade` still connects only to the compile-time address of
ADR 0035.
