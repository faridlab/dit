---
id: 0035
title: "Release binaries come from the public repository faridlab/dit; the source repository is private"
status: accepted
date: 2026-10-10
supersedes: null
---

## Context

The source of DIT is going private. Everything that installs or updates DIT
downloads from the releases of the repository that builds them (ADR 0029):

- the Homebrew cask (`brew install --cask faridlab/tap/dit`);
- `dit upgrade`, which reads `api.github.com/repos/<repo>/releases`;
- the tray's "update available" link to the releases page;
- `scripts/install.sh`, and the README's one-line install that fetches it.

A private repository's releases can only be downloaded with access to it.
Making the source private alone would break every install and update for
everyone outside, including the people using DIT today.

## Decision

Releases are published from a separate public repository, `faridlab/dit`. It
holds a README and the releases: the platform tarballs, `DIT-macos.zip`, the
filled-in cask and `install.sh`. No source is kept there.

- The release workflow uploads each artifact to `faridlab/dit` with a token
  limited to that repository (`DIT_RELEASES_TOKEN`, contents write).
- `dit upgrade`, the tray's release page, the cask template and the installer
  name `faridlab/dit`. `tests/release_location.rs` reads all of them, so none
  can drift back to the source repository.
- The installer's build-from-source fallback needs access to the source:
  without `DIT_SOURCE_URL` it says so instead of cloning a repository that has
  no source.
- The workflow keeps uploading to the source repository too. For the first
  release from the new home, this is how installs that still check the old
  repository find it and move over. Afterwards it is a private copy.

### Order of the switch

1. `faridlab/dit` gets a first commit (a release needs a commit to tag).
2. The token secret is set in the source repository.
3. A release is tagged: it lands in both repositories.
4. The tap's cask is updated to that release (by hand, ADR 0029).
5. `brew install` and `dit upgrade` are checked against `faridlab/dit`.
6. Only then does the source repository become private.

Reversing steps 3 and 6 strands every install: an older `dit upgrade` only ever
asks the old repository, and could no longer read it.

## Consequences

- Installing and updating keep working for everyone, and the source is no
  longer readable outside.
- An install older than the switch release that never upgrades through it can
  no longer update itself. Homebrew installs are unaffected: the cask decides
  where they download from.
- Building from source is for people with access to the source repository.
- Public issue reports go to `faridlab/dit` (decided 2026-10-10), which carries
  the bug report and feature request forms; the source repository's tracker is
  for people with access to it.

Invariant check: I11 — `dit upgrade` still connects only to a compile-time
constant on `api.github.com`; only the repository in it changes.
