---
id: 0036
title: "Many machines, one workspace: a background sync loop carries the commits; `dit wait` and browser notifications wake whoever is waiting"
status: accepted
date: 2026-10-11
supersedes: null
---

## Context

One person now works the same workspace from two machines — a laptop and a
desktop — with an AI session on each. The sessions already coordinate through
DIT: claims, statuses, comments and flows are commits (ADR 0015, 0019). What
is missing is not a channel but timing and a wake-up:

- **Commits only move when someone runs `dit sync`.** DESIGN §5.3 Layer 1
  specifies a background fetch every ~15 s ("the `dit sync --watch` daemon");
  it was never built. Until a human syncs, the other machine sees nothing.
- **Nothing wakes anyone.** The ADR 0017 watcher turns a moved HEAD into a
  WebSocket frame for a browser on the *same* machine. An AI session learns
  that its blocker is done only by polling `dit ready` in a loop it has to
  invent itself, and the human learns it by looking.
- **`Dit::sync` does not take the workspace write lock.** A write from another
  process while the rebase runs can land in the middle of it. With manual
  syncs that is rare; with a loop syncing every few seconds it becomes routine.

The question that started this: does DIT need WebSocket between machines, or
Web Push, to carry "the session on the other machine finished issue X — here is
what you can pick up now"?

## Options considered

| Option | Cost | Consequence |
|---|---|---|
| Manual `dit sync`; agents poll `dit ready` | Nothing | Every session reinvents a polling loop; the human is never told; a forgotten sync stalls the other machine indefinitely |
| WebSocket between the two servers (LAN or a tailnet) | A reachable listener, cross-machine auth | `dit-server` is localhost-only by design (token, `Host` check). Opening it changes the security model, and the git remote is still needed for the data — two channels that can disagree |
| Web Push (service worker + a browser push service) | VAPID keys, a service worker, a third-party push endpoint | New egress to a vendor service for a signal the machine can already compute locally; nothing for agents, which have no browser |
| A hosted relay (ntfy, a websocket relay) | An account or a self-hosted service | A second source of truth about "what happened", outside git |
| Signal refs (`refs/dit/events/*`) pushed beside the branch | A ref namespace, pruning | Fetching a ref costs the same round trip as fetching the branch, and the branch already says what happened |
| **Git carries everything: a background sync loop per machine; what arrived is derived from the commit range; `dit wait` and browser notifications deliver it** | One loop, one derivation, one command, one browser toggle | No new transport, no new service, nothing stored. Latency is the fetch interval — seconds, which is right for "an issue is done" |

## Decision

**Git is the only transport. Each machine syncs in the background; what
arrived is computed from the commits that arrived; whoever waits is woken
locally.**

### 1. The sync loop

- **Where it runs.** Inside the server process (`dit ui`, `dit ui --all`, the
  tray), one loop per workspace that has sync turned on. For a machine without
  the UI, `dit sync --watch` runs the same loop in the foreground.
- **When it ticks.** Every 15 s by default, and additionally 2 s after the
  local HEAD moves (the ADR 0017 watcher's signal). The second trigger is what
  pushes an AI session's `status=done` within seconds instead of a full
  interval later — no list of "important" fields to keep in sync.
- **What a tick does.** Commit locally immediately, push from the loop (§5.3's
  consistency note): fetch → rebase → reindex → push, the existing
  `dit_vcs::sync` sequence and its retry.
- **Turned on per machine, never per repository.** `dit workspace sync <name>
  on|off [--every <secs>]`, stored in the machine's `workspaces.yaml` (ADR
  0028). A repository must not be able to make every clone of it push
  automatically, so the switch is not in `.dit/config.yaml`.
- **A blocked loop is a visible state, not a silent stop.** Each tick records
  its outcome — `synced`, `offline`, `dirty tree`, `needs a human`,
  `no remote` — with the time, in `.dit-cache/sync.json` (disposable, via
  `dit-store::atomic`). `dit doctor` reports it, warning when the loop is held
  up, and other processes on the machine read it to see whether a live loop
  exists. A conflict stops the loop until resolved, exactly as `dit sync`
  exits 1 today: a conflict is a state (§5.3), never retried away.

### 2. Sync takes the write lock — for the rebase only

- The rebase and the reindex that follows run under the workspace write lock
  (`write.lock`, holder `sync`). Fetch and push run outside it: fetch only
  moves remote-tracking refs, and push reads the branch ref once — a commit
  landing during a push simply goes out on the next tick.
- Network I/O never runs under the server's `Dit` mutex either. The loop
  holds its own `Dit` on the same directory — what a `dit sync` from another
  terminal does — so reads stay fast while the network is slow, and the server
  learns what arrived through its watcher (ADR 0017) like any other commit.
- A writer that finds the lock held by `sync` retries for up to 5 s before
  reporting `Busy` (exit 3); a sync waits the same 5 s for a writer. A rebase is local and short; failing an agent's
  `dit issue set` because a tick was in flight would turn background sync into
  a source of spurious errors.

### 3. Arrivals are derived from a commit range

`Dit::arrivals(since: &str, me: Option<&str>) -> Result<Arrivals, DitError>`
answers "what changed between that commit and HEAD, made by someone other
than me":

- The range is `since..HEAD`, listed by `dit-vcs` (invariant 3). The rows are
  the `field_events` whose `commit_sha` lies in the range — **never a `seq`
  cursor**: `dit sync` rebuilds the index after a pull, which wipes and
  renumbers `seq`, so a remembered `seq` points at nothing after one sync.
  Commit ids of arrived commits are stable (Verification).
- `me` drops the caller's own events (`author` is the actor, `DIT_ME`), and
  the `updated` field is dropped everywhere — it changes on every write and
  carries no news.
- Grouped for a reader: issues that reached the terminal status, claims taken
  and released, other field changes, comments added in the range — and
  **now ready**: the dependents of each finished issue that are ready at HEAD
  (and the ones held for proof, as `dit ready` names them, ADR 0024). That
  last group is the answer to "what can I do now".
- Each issue is named by `#number` *and* short ref. Two machines offline can
  mint the same number (ADR 0007); an arrival must never point at the wrong
  one.
- A `since` that is not an ancestor of HEAD (history rewritten, unknown id)
  yields an empty result flagged `reset`, never an error — the reader
  refetches what it shows.
- A range over 200 commits (a machine back from a week offline) is reported
  as counts, not a list.

Nothing here is stored. Arrivals are recomputed from git and the index each
time they are asked for (invariant 5).

### 4. `dit wait` — the agent's wake-up

```
dit wait ready [--lane <lane>]       # until `dit ready` (for the lane) is non-empty
dit wait <issue> [--status <s>]      # until the issue reaches <s>, default the terminal status
dit wait inbox [--lane <lane>]       # until a thread waits on the lane
        [--timeout <secs>]
```

- **Level-triggered, not edge-triggered.** The condition is evaluated against
  state; if it already holds, `dit wait` returns at once. A session can never
  miss an event that happened between its last look and the call.
- **It syncs only when nobody else does.** If `.dit-cache/sync.json` shows a
  live loop, `dit wait` watches HEAD (the ADR 0017 watcher) and lets the loop
  move commits. Otherwise it runs the loop itself on the same interval, under
  the same lock rule.
- **On waking it prints the arrivals** since the HEAD it started from, then
  the condition that was met:
  `#1 (J2XJ2ZK) API endpoint — done by farid-mac` / `ready now: #2 (92T38RA) UI page`.
- **Exit codes**: 0 the condition holds; 1 sync needs a human (the conflict is
  the news — waiting on would hide it); 2 refused (an ambiguous or unknown
  reference, ADR 0018); 3 busy (unchanged meaning); 4 timed out.
- An AI session runs it as a background command and is woken when it exits.
  Agents are not handed a socket protocol; the command is the protocol. The
  agent guide (ADR 0021) gains one step: when `dit ready` is empty, run
  `dit wait ready --lane <lane>` instead of polling.

### 5. Browser notifications — the human's wake-up

- `GET /api/arrivals?since=<commit>` serves §3. The WebSocket frame stays
  payload-free (ADR 0017's contract); the page remembers the HEAD it last
  rendered and asks for arrivals since it when a frame arrives.
- **"Notify me" is off by default.** Turning it on asks the browser's
  permission from that click. When the tab is hidden, an arrival batch with a
  finished issue, a newly ready one, or a comment on the person's lanes shows
  one system notification through the Notification API; clicking it focuses
  the tab on the issue. "Me" is the clone's actor, the same alias the UI
  already attributes its writes to.
- No service worker, no push service, no new egress: the notification is
  raised by a page talking to `127.0.0.1`. It works the same on macOS, Linux
  and Windows, which matters because the menu bar app is macOS-only (ADR 0029).
  Native notifications from the tray are a later, macOS-only addition on top
  of the same endpoint.

### 6. A second machine, set up

```
git clone <remote> && cd <workspace>
dit install-driver                      # sync refuses to rebase without it
dit workspace add . --name <name> && dit workspace sync <name> on
export DIT_ME=<alias>-<machine>         # one actor per machine or session
```

The UI uses the alias saved in the clone by its settings panel, so the same
rule applies to the browser on each machine.

Distinct actors are not optional once two machines share a workspace: claims
and the `me` filter both key on the actor, and two sessions acting as the same
alias cannot tell their own arrivals from each other's.

### Invariant check

- I1: the loop writes nothing of its own to DIT files; commits come from the
  existing write paths. `sync.json` is cache, written through `dit-store::atomic`.
- I2: arrivals read the index and git objects, never the working tree.
- I3: range listing, fetch, rebase and push stay in `dit-vcs`.
- I5: arrivals are derived on request, never stored.
- I7: no DIT file gains a field that runs or fetches anything. The wake-up is
  a process *waiting*, not DIT *executing* — no "on done, run" hook exists.
- I9: arrivals are ordered by `seq` within the range; the range itself is
  chosen by commit ids, not by `ts`.
- I11: the only network traffic is git to the remote the person configured in
  `.git/config` — the same as `dit sync` today. Browser notifications add no
  request.

## Consequences

- Two machines converge within one fetch interval without anyone running a
  command, and a finished issue leaves the finishing machine within seconds.
- An AI session can wait for its blocker without inventing a loop, and it
  wakes up already told what became ready.
- The human on either machine — any OS — is told without watching the board.
- `dit sync` changes behaviour: it now takes the write lock for its rebase.
  Writers briefly wait instead of colliding with it.
- An auto-pushing loop makes duplicate issue numbers rarer (the window is now
  seconds) but not impossible offline; ADR 0007 and 0018 still govern them.
- A dirty working tree blocks sync (Verification). With a loop, that becomes a
  visible "dirty tree" state on the machine — the person has to commit or
  remove the stray file; DIT will not stash or discard it for them.
- Presence ("who has which issue open", §5.3 Layer 4) is still not built.
  Claims already answer "who is working on what" across machines.

## Verification

A bare remote and two clones, `mac` and `pc`, with `dit 0.18.0`.

A fresh clone cannot sync until the merge driver is registered — so the setup
step in §6 is required, not advice:

```
$ cd pc && DIT_ME=farid-pc dit sync
dit: the frontmatter merge driver is not configured — refusing to rebase, because a
rebase without it can silently discard someone's changes. Run `dit install-hooks` first.
$ dit install-driver
merge driver registered: /opt/homebrew/bin/dit
```

(The message named `dit install-hooks`, which the CLI does not have; it now
names `dit install-driver`, asserted in `sync_refuses_to_rebase_without_a_configured_driver`.)

One untracked file blocks the rebase, which is why the loop reports
`dirty tree` as a state:

```
$ DIT_ME=farid-pc dit sync
dit: cannot rebase: the working tree has uncommitted changes (?? notes.tmp)
```

The laptop finishes `#1`, which `#2` is blocked by; the desktop syncs. The
laptop's commit arrives with its id unchanged, and its `field_events` row
names the laptop's actor — so a commit range plus an actor filter is enough
to say what arrived and from whom:

```
$ cd mac && DIT_ME=farid-mac dit issue set '#1' status=done && git rev-parse HEAD
221ff2b1b6da6a37d097632144f86154a02f52a2
$ DIT_ME=farid-mac dit sync
pulled 0 commits, pushed 2, 0 fields auto-merged

$ cd pc && DIT_ME=farid-pc dit sync
pulled 5 commits, pushed 1, 0 fields auto-merged
$ git merge-base --is-ancestor 221ff2b1b6da6a37d097632144f86154a02f52a2 HEAD && echo yes
yes
$ sqlite3 .dit-cache/index.sqlite "select issue_id,field,old_value,new_value,author
    from field_events where commit_sha like '221ff2b%'"
01M4KMJJYAJ2XJ2ZKCBRP9T12Q|status|in_progress|done|farid-mac
$ dit ready
#1         (unlaned) PC-local note issue
#2         (unlaned) UI page
```

The desktop's own unpushed commit was rewritten by the rebase (its id
changed), so its own events are recognised by actor, not by commit id. The
same run also minted `#1` on both machines, which is the ADR 0007 case
above.

A claim made on the laptop, read on the desktop from the commit range of one
sync. The sync rewrote the loose ref the ADR 0017 watcher observes, so a
server on the desktop would have sent its frame with no new code:

```
$ cd mac && DIT_ME=farid-mac dit claim '#2' && DIT_ME=farid-mac dit sync
claimed as farid-mac 92T38RA
$ cd pc && B=$(git rev-parse HEAD); stat -f '%Sm' .git/refs/heads/main
Oct 11 02:28:27 2026
$ DIT_ME=farid-pc dit sync && stat -f '%Sm' .git/refs/heads/main
pulled 1 commit, pushed 0, 0 fields auto-merged
Oct 11 02:30:25 2026
$ # field_events in $B..HEAD, author <> 'farid-pc'
01M4KMJKAK92T38RAG5EJRPPWS|updated|2026-10-10T19:27:58Z|2026-10-10T19:30:23Z|farid-mac
01M4KMJKAK92T38RAG5EJRPPWS|claimed_by||farid-mac|farid-mac
01M4KMJKAK92T38RAG5EJRPPWS|claimed_at||2026-10-10T19:30:23Z|farid-mac
```

The `updated` row is why §3 drops that field.

`reindex(All)` — what `Dit::sync` runs after a pull — calls `index.wipe()`
(`crates/dit-core/src/maintenance.rs`), which is why §3 never keeps a `seq`
across a sync.

The lock rule, the arrivals and `dit wait` are covered by
`crates/dit-core/tests/core/arrivals.rs` — among them, the rebase leaving HEAD
untouched while a writer holds the lock, a push going out while it does, and
a wait woken by another machine's sync and by another session on the same
machine — and end to end in `crates/dit-cli/tests/cli.rs` (`wait_*`).

The loop, its supervisor and the `dit doctor` line are covered by
`crates/dit-core/tests/core/sync_loop.rs` — a pull from another machine, a
local commit pushed within seconds of landing rather than an interval later,
a dirty tree reported and then synced past, a mid-rebase conflict left
untouched, and only the workspaces switched on being synced — and end to end
by `sync_watch_pulls_what_another_machine_pushed_until_stopped`.

The browser side, driven in headless Chrome over CDP against a real `dit ui`
on `http://127.0.0.1:7712`: the page is a secure context, `Notification`
exists and constructs; "Notify me" asks permission from the click and stores
`dit.notify@<workspace>`; with the tab hidden, another session (`farid-pc`)
finishing `#1` raised exactly one notification — "#1 API endpoint — done by
farid-pc" / "#2 UI page is ready to pick" — and clicking it opened `#2`;
after "Off", a further comment raised none. `/api/arrivals` refuses anything
but a commit id as `since` (`arrivals_since_anything_but_a_commit_id_never_reaches_git`),
since the value arrives from a browser and is handed to git.

Not verified: Firefox and Safari, and how a Linux desktop's notification
daemon presents what Chrome raises.
