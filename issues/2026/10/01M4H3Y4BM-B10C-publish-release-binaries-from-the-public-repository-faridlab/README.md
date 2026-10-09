---
id: 01M4H3Y4BMB10C6GWFEN8JMKD6
number: 1
title: Publish release binaries from the public repository faridlab/dit so the source repository can be private
type: task
status: in_progress
priority: p2
reporter: faridlab
labels: [release]
created: 2026-10-09T19:58:41Z
updated: 2026-10-09T19:58:49Z
---

Owner decision 2026-10-10: the source repository faridlab/dit-cli becomes private; the public repository faridlab/dit carries the release binaries, so brew install --cask faridlab/tap/dit, the tray's release page and dit upgrade keep working for everyone. Changes: dit upgrade (REPO_API), the tray release page, the cask template, scripts/install.sh, and the release workflow publishing to faridlab/dit with a token secret. The first release from the new home is also published to dit-cli once, so installs still pointing there can find and upgrade to it; only then does dit-cli go private.
