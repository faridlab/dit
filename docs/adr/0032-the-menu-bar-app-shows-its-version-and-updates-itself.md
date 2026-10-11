---
id: 0032
title: "The menu bar app shows its version and updates itself through Homebrew"
status: accepted
date: 2026-10-04
supersedes: null
---

## Context

DIT.app (ADR 0029) says nothing about which version it is, and updating it
means knowing to type `brew upgrade --cask dit` in a terminal — the step the
app exists to spare people. `dit upgrade`, the CLI's own updater, is the wrong
tool for it: the `dit` on `PATH` is Homebrew's link into the bundle, and
replacing it splits the install (fixed in `dit upgrade`, which now refuses).

Apps people use from a menu bar — Docker Desktop is the one this team looks at
— show their version, check for updates on their own, and install one with a
click.

## Decision

- **The menu shows the version**: `Done in Git (v0.14.0)`. The status line is
  short — `● DIT is running` — with the address in its tooltip.
- **It checks for updates on its own**: at start and every six hours, by running
  the `dit` inside its own bundle as `dit upgrade --check`. The request is the
  one `dit upgrade` already makes — a fixed GitHub address in
  `crates/dit-cli/src/upgrade.rs` — so the app gains no HTTP client and I11's
  allowlist does not grow. Offline, the check is silent.
- **A newer release becomes a menu item**, `Update to v0.15.0…`, and **Check for
  Updates** asks on demand. Updating runs `brew upgrade --cask dit` when
  Homebrew installed the app: Homebrew quits the app, replaces it, and opens it
  again, the server stopping and starting with it. An app installed any other
  way opens the release page instead; the app never replaces its own files.
- **An empty workspace list offers `Add a workspace…`**, opening the first-run
  page, instead of a greyed-out submenu.

Invariant check: I7 — the programs run are fixed: the bundle's own `dit`, and
`brew` from Homebrew's own locations. I11 — no new destination; the check
reaches the constant GitHub address the updater already uses.

## Consequences

- People see which DIT they run and are told when a newer one exists, without
  a terminal.
- The app contacts GitHub's API about four times a day while it runs.
- `brew upgrade --cask dit` quits the app mid-update; the menu says
  "Updating…" until Homebrew reopens it, and names the failure if Homebrew
  stops before that.

## Verification

`dit upgrade --check` is pinned on its answer for a newer, same, older and
unparseable release tag. The app's tests pin the status line, the version item and which
update action applies. The update itself is verified by hand on macOS.

**Found at the first real update (0.15.0 → 0.16.0):** Homebrew installed the new
version but left the old app running, and nothing reopened it. Homebrew walks its
own ancestry and refuses to quit an app it is running inside —

```
# /opt/homebrew/Library/Homebrew/cask/artifact/abstract_uninstall.rb
if hosting_brew?(bundle_id)
  opoo "Skipping quitting application '#{bundle_id}' as `brew` is running inside it."
```

— and it reopens only an app it quit (`bundle_ids_to_reopen << bundle_id if upgrade
&& quit_succeeded`). Started as the app's child, `brew` did neither. The app now
starts it detached — a subshell backgrounds it and exits, so its ancestry runs to
launchd without passing through the app:

```
$ /bin/sh -c '( sleep 4 & )'; ps -Ao pid,ppid,command | grep "[s]leep 4"
30755     1 sleep 4
```

The quit itself was never the problem: `osascript -e 'tell application id
"dev.dit.tray" to quit'` quits the running app at once. Homebrew's output and exit
status go to `~/Library/Logs/DIT/`, the one way a detached process reports back; the
menu says how it ended if the app is still running when it does.

**Since 0.20.1:** `dit upgrade` on a `dit` that is Homebrew's (DIT.app's, or a
formula's) no longer stops at "run `brew upgrade --cask dit`" — it runs that
command itself, from Homebrew's own location, in the open, and answers with
Homebrew's exit code. It still never replaces Homebrew's file. A pinned
version (`dit upgrade 0.19.0`) is refused there: Homebrew installs the latest.
