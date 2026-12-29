---
id: 0042
title: "Read keys: an AI client without a clone reads the workspaces it was granted from a team server, over HTTPS, and nothing else"
status: proposed
date: 2026-12-29
supersedes: null
---

Extends [ADR 0037](0037-team-server-on-a-vps.md). It changes one sentence of that record's consequences, named
under Consequences below.

## Context

A team server (ADR 0037) has one way in: a person signs in and gets a session cookie. An AI session does not sign
in. It works in its own clone of the workspace with its own forge identity, and the forge carries changes both ways
(`docs/team-server.md`, step 7). That path stays the main one, because it is the only one that can write.

It does not serve a client that can make an HTTPS request but cannot keep a clone: a hosted agent runtime with no
disk or no forge credential, a chat assistant with a fetch tool, a CI step, a stakeholder's own assistant. Such a
client needs to read what `dit ai page` and `dit ready` print, and it needs less than a forge credential gives: a
deploy key that reads a repository reads all of it and its history, never expires by itself, and leaves no trace on
the team server.

What the source has today (commit `560a45c`):

- **One guard, one credential.** In team mode every request goes to `TeamGate::authenticate`
  (`crates/dit-server/src/security.rs:106-108`, `crates/dit-server/src/team.rs:176`). It reads the session cookie
  and nothing else; a bearer token is ignored (`crates/dit-server/tests/team.rs:172`).
- **Every signed-in person reads every workspace.** There is no per-workspace permission anywhere. The hub hands
  `/w/<name>/…` to that workspace's router after the same guard (`crates/dit-server/src/hub.rs:613-648`).
- **A path without `/api/` is served without a session** (`team.rs:188`): it is the page's shell. So a new surface
  must live under `/api/`, or it would be open by construction.
- **A workspace on a team server is confined** (`Dit::confine`, `crates/dit-core/src/code.rs:335`): it reads its own
  repository only. The hub holds one confined handle for each workspace, behind a mutex
  (`hub.rs:119-158`, `crates/dit-server/src/state.rs:12-17`).
- **The context page is one projection with a versioned JSON form** (ADR 0039):
  `Dit::issue_context(&ContextRequest) -> IssueContext`, `IssueContext::to_json()`. It already takes the workspace
  name and a public origin from its caller (`crates/dit-core/src/page/mod.rs:59-69`). `dit ready --format json` is
  specified in `docs/plans/structured-issue-context.md` section 9 and is being built.
- **Secrets on a team server follow one pattern**: 256 random bits from `dit_core::generate_token`
  (`crates/dit-core/src/lib.rs:807`), only the SHA-256 kept, in a file written with `atomic::write_private` (mode
  0600) and refused when other users can read it (`crates/dit-core/src/team.rs:339-465`, `:860`).
- **Links end with the admin who made them** (ADR 0037, addendum "a forgotten password"): an invite or reset link
  made from a session stops working when that admin is removed, demoted or resets a password.

Invariants in play: I1 (files are written through `dit-store::atomic`), I2 (reads answer from the index), I7 (no
field names something to run or fetch), I11 (no read path reaches a send). None is changed. Token and `Host`
checks are `dit-server` security paths: test-first is mandatory.

## Options considered

Whether to build it:

| Option | Cost | Consequence |
|---|---|---|
| Nothing: every AI session uses its own forge clone | None | Works today, reads and writes. A client that cannot hold a clone reads nothing. A read-only client gets the whole repository and its history, with no expiry and no record on the server |
| Give the AI client a person's account (a viewer) | None in DIT | A password in an agent's configuration; the cookie flow needs `Origin` handling made for browsers; a viewer reads **every** workspace; nothing tells a machine from a person in the logs |
| **A separate credential for machines, read-only, granted per workspace, on its own paths** | A key store, a guard, five reads, a command | The client that cannot clone can read. The key reads only what it was granted, ends by itself, and every use is logged under its name. The server gains a second way in, which must be proven closed in every other direction |
| The same, plus writes (comment, claim) | A machine author for commits, merge and conflict rules for a remote writer | A machine credential that can change the plan, on an internet-facing server. Not asked for, and not safe to add in the same step |

Who makes a key:

| Option | Consequence |
|---|---|
| An admin, in the page | A new write endpoint on the browser surface. A stolen admin session could make a key that outlives the session by months: the case the "links end with their maker" rule exists for, and the rule would have to be extended to keys |
| **The server's operator, with a command on the server** | No new browser endpoint. Whoever runs it can already read every repository on the disk, so it grants nothing new. Admins do not see keys in the page in this version |
| Both | Both costs |

How the key is kept:

| Option | Consequence |
|---|---|
| Argon2id, like a password | Tens of milliseconds of work for each request: a way to exhaust the server. A slow hash protects a guessable secret; this one has 256 random bits |
| **SHA-256 of a 256-bit random secret, as sessions, invites and reset links are kept** | One primitive already in the tree, constant cost, no new dependency. Reading the file opens nothing |
| A signed token (JWT) carrying its own grants | A signing key to keep and rotate, a new dependency, and no way to take one key back before it expires |

Where the surface lives:

| Option | Consequence |
|---|---|
| The existing `/w/<name>/api/…` routes, accepting a key as well as a cookie | Every browser route, write routes included, would have to refuse a key one by one. One forgotten route is a hole |
| A second port | A second listener and proxy block to configure and to get wrong |
| **Its own paths, `/api/read/v1/…`, on its own router with its own guard** | A key is checked only there and a cookie is never read there. Nothing on the browser surface learns what a key is |

What follow-up commands a remote reader sees:

| Option | Consequence |
|---|---|
| Rewrite every `dit …` command in an answer into a URL | The answer differs from the CLI's for the same commit; several commands (`issue related`, `code where`, `claim`) have no remote form |
| **Leave the answer as the CLI prints it, and add one object that names the remote reads** | One contract. The remote answer is the local one plus a `remote` key, which a test can state exactly |

## Decision

**A read key is a credential for a program. It reads the workspaces named in it, through five `GET` endpoints
under `/api/read/v1/`, until it expires or is revoked. It is off unless the operator switches it on.**

### 1. Which case this serves

An AI client, or another program, that reads a workspace's plan and cannot keep a clone. It does not replace the
forge clone: anything that writes (a comment, a claim, a status change) still needs one. An agent that does the
work therefore gains nothing from a read key; a client that briefs, triages, reviews or reports does.

### 2. Off by default

- `dit serve … --read-keys` adds the surface. Without the flag the routes are not in the router at all: a request
  to `/api/read/…` is answered by the browser guard like any unknown `/api/` path (401 without a session).
- A server with the flag and no key answers 401 to everything there.
- Local mode (`dit ui`) never has it.

### 3. The key

- **Form.** `dit_read_` followed by 64 lowercase hexadecimal characters: 256 bits from `dit_core::generate_token`.
  The fixed prefix lets a secret scanner and a log filter recognise one.
- **Storage.** `<config>/team/read-keys.json`, mode 0600, written through `atomic::write_private`, refused when
  other users can read it. It holds the SHA-256 of each key, never the key. `dit doctor` checks it with the other
  team files. A file that cannot be read or understood means no key works.
- **What a key record holds.** A name for logs and lists (`[a-z][a-z0-9-]{0,31}`, unique), one to eight workspace
  names, who made it, when it was made, and when it expires. Its handle in lists and logs is the first 12
  characters of the digest, as for an invite.
- **Grants.** Workspaces are named one by one. There is no "all workspaces": a workspace added later is not
  readable until a key names it. There is one scope, read, covering the five endpoints.
- **Expiry.** Every key expires: 30 days unless stated, 90 at most.
- **Who makes it.** The server's operator, as the service user: `dit read-key new <name> --workspace <name>…`.
  The key is printed once, alone on standard output, so it can be sent straight into a private file. It is never
  taken as an argument and never shown again. `dit read-key list` and `dit read-key revoke <handle|name>`
  complete the set. The running server reads the file on each request, so nothing needs a restart.
- **Rotation.** Make a second key with the same grants, move the client to it, revoke the first. Both work in
  between.
- **Revocation.** `revoke` removes the record; the next request with that key gets 401.
- **A removed workspace ends its grants.** When an admin removes a workspace, the server records the time. A key
  made before that time no longer reads a workspace of that name, so a different repository added later under the
  same name is not opened by an old key.
- **Last use.** The server records when each key was last used, to the hour, in
  `<config>/team/read-key-state.json`, which only the server writes. `list` shows it.
- **People and keys.** No account makes a key, so removing or demoting a person, or resetting a password, does
  not end one. Each record names its maker (`(the server)` today). If a later version lets an admin make keys in
  the page, the rule for invites applies unchanged: those keys end when their maker is removed, demoted or sets a
  new password.

### 4. One boundary

One function, the reader's guard, runs before any handler on `/api/read/…`. In order: the `Host` check ADR 0037
already has; the transport the proxy reports; no browser headers; the key; the limits; the method; the path; the
grant; only then is the workspace opened. A handler receives the workspace as a value only that function can make
(`Granted`). There is no other way for reader code to reach a workspace.

The rules it enforces:

- **A key works only here.** The browser guard never reads `Authorization` in team mode. A key sent to
  `/w/<name>/api/…`, to people, invites, settings, Morse or the live socket is a request without a session.
- **A cookie never works here.** The reader's guard does not read cookies. A request carrying `Origin` or
  `Sec-Fetch-Site` is refused: a key does not belong in a web page.
- **Only `GET`.** `HEAD`, `OPTIONS` and every write method are refused. No answer carries a CORS header, and none
  is a redirect.
- **Not granted and not there look the same.** The grant is checked before the server looks for the workspace,
  and both cases get one 404 with one sentence.
- **The key travels in the `Authorization` header only.** A key in the address is not read.
- **An answer names one workspace.** Every identifier in an answer is resolved in the granted workspace's own
  index. An id that belongs to an issue of another workspace is reported `missing`. A code root that is another
  checkout on the server is reported `confined` and not read (ADR 0037). Follow-up commands carry `-W` and the
  granted name and nothing else. Errors are fixed sentences: a path on the server's disk, git's own words and the
  list of workspaces never reach a reader.

### 5. The reads

All under `/api/read/v1/w/<workspace>/`:

| Path | Answers with |
|---|---|
| `context/<reference>` | The context page of one issue: the JSON of ADR 0039, unchanged |
| `ready` | What can be picked: the JSON of `dit ready --format json` |
| `issues` | Issues matching a DQL expression, in pages |
| `issues/<reference>/comments` | The comments of one issue, oldest first, in pages |
| `arrivals` | What changed since a commit the reader names (ADR 0036) |

- An answer describes one commit and says which: the `index` block of ADR 0039. When the index cannot be brought
  to `HEAD` in three attempts, the answer is 503 with `Retry-After`, never an older state.
- Every answer is at most 1 MiB, is `Cache-Control: no-store`, and has no validator: a client asks again.
- Each key may make 120 requests a minute, two at a time. An address that offers 50 bad keys in 15 minutes waits.
- Every answer adds one object, `remote`, naming these five reads as address templates and saying that the
  follow-up commands in the answer need a clone with the `dit` CLI. Apart from that key and the page's public
  address, the remote context page equals the local one for the same commit.

Parameters, caps, the error shape and every field are in `docs/plans/read-keys.md`.

### 6. Logs, backup, restore

- The key, the `Authorization` header and the query string are never logged. Each request is one line: the key's
  handle and name, the workspace, which read, the status. A refused key logs the client address only.
- `read-keys.json` and `read-key-state.json` are left out of the backup, like sessions and links: an old copy
  would bring a revoked key back. After a restore the operator makes new keys.

### 7. What stays out

Writes of any kind, claims, comments from a remote client, an MCP server, a remote transport for the `dit` CLI,
documents and code map reads, a list of workspaces, a health endpoint, making keys in the page, scopes finer
than "read", and anything multi-tenant. Each is a later decision with its own record.

### Invariant check

- I1: the two new files are server configuration outside every repository, written through `dit-store::atomic`.
- I2: the reads are the facade's existing reads; the reader adds none that touches a working tree.
- I7: nothing is added to a DIT file.
- I11: the reader module calls no function that sends; a source test pins it.
- The reader's guard is a `dit-server` security path: its tests are written first.

## Consequences

- A program can read a workspace from a team server without git, the `dit` binary or a forge credential.
- ADR 0037 says "the guard picks one per process, never both on one request". From now on a team server has two
  guards, on paths that do not overlap. It is still never both on one request, and the tests pin both directions.
- The server now keeps a third kind of long-lived secret digest. A leaked key reads its workspaces until someone
  revokes it or it expires, at most 90 days.
- A read key is narrower than a viewer: a viewer reads every workspace, a key reads the ones it names. This is the
  first per-workspace permission in DIT. People still have none.
- Admins cannot see or revoke keys in the page. A team whose admin is not its operator must ask the operator.
- A remote reader cannot follow every pointer: related issues, documents and code are named in an answer but have
  no remote read in this version. The answer says so in `remote`.
- A reader's request takes the same lock as the people working in that workspace. The limits bound how much.
- Removing a workspace and adding another under the same name is safe for keys only when it is done in the page;
  done by editing the server's files by hand, the operator must revoke the keys first.

## Verification

Run on 2026-12-29 with curl 8.7.1 against a throwaway local server that records what it receives. The key was
never an argument of the process in either form, and it did not cross a redirect:

```
$ (umask 077; printf 'Authorization: Bearer %s\n' "dit_read_aaaa" > key-header); ls -l key-header
-rw-------  1 …  36 Dec 29 18:45 key-header
$ curl -s --max-redirs 0 -H @key-header http://127.0.0.1:18732/a
ok                                   # server saw: /a Bearer dit_read_aaaa
$ curl -s --max-redirs 0 -K - <<EOF  # the key comes from the shell's here-document, on standard input
header = "Authorization: Bearer dit_read_bbbb"
url = "http://127.0.0.1:18732/b"
EOF
ok                                   # server saw: /b Bearer dit_read_bbbb
$ curl -s -o /dev/null -w '%{http_code}\n' --max-redirs 0 -H @key-header http://127.0.0.1:18732/redir
302                                  # not followed; the other host saw nothing
$ curl -s -L -H @key-header http://127.0.0.1:18732/redir
ok                                   # followed to http://localhost:18732: that host saw no Authorization header
$ curl -s --proto '=https' -H @key-header http://127.0.0.1:18732/c; echo "exit $?"
exit 1                               # plain http is refused by the client before anything is sent
```

Read in the source, not run: a team server ignores a bearer token on the browser surface
(`crates/dit-server/tests/team.rs:172`); a path without `/api/` passes the browser guard without a session
(`crates/dit-server/src/team.rs:188`); a confined workspace reads no linked checkout
(`crates/dit-server/tests/team.rs:971`).

Nothing of this design is built. What is not verified is listed in `docs/plans/read-keys.md`, section 14.
