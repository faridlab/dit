---
id: 01M4H4F1ZKH9FK9B0EQVKS8AJ2
author: faridlab
created: 2026-10-09T20:07:55Z
reply_to: null
---

Prepared, committed with sign-off, not pushed: ADR 0035; dit upgrade (REPO_API), the tray release page, the cask template and scripts/install.sh name faridlab/dit (the installer's build-from-source fallback now needs DIT_SOURCE_URL, since the source is private); the release workflow uploads each artifact and install.sh to faridlab/dit with DIT_RELEASES_TOKEN, and still to this repository as the bridge; the README installs from the faridlab/dit releases; bump to 0.18.0. tests/release_location.rs (3 tests, red first) keeps every download location on faridlab/dit. just check green: 1015 tests. faridlab/dit has a signed first commit (README) ready to push. Remaining, by the owner: push faridlab/dit, set DIT_RELEASES_TOKEN, push and tag v0.18.0, update the tap cask, verify brew and dit upgrade, then make dit-cli private. Open question: where public users file issues, since the issue template points at the source repository.
