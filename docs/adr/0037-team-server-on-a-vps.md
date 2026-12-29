---
id: 0037
title: "Team server: one team's DIT on a VPS — invite links and passwords, every write attributed to the person who made it, git synced to the team's forge"
status: accepted
date: 2026-10-11
supersedes: null
---

## Context

DIT today is a server for one person on one machine. `dit ui` binds
`127.0.0.1`, one token opens everything, and every write the browser makes is
committed as one alias, the server's `me` (27 call sites in `dit-server` read
`state.me()`). That is right for a developer at a laptop and wrong for the
people DESIGN §6.5 ("team mode with nothing to install") and Risk #7 were
written for: a PM, a designer or a client who will never install a binary or
learn git, but should open a URL, sign in as themselves, and work on the same
plan as the developers and their AI sessions.

The roadmap names it (v0.8: "Team mode — multi-user auth, identity → git
author"); nothing designs it. Running DIT on a VPS reachable from the internet
changes the threat model of every guard in `dit-server/src/security.rs`:

- **One token is one key to everything.** It cannot be given to a client and
  taken back from them alone, and it cannot say who did what.
- **The `Host` check** accepts local names and any private-network IP literal
  (`is_private_ip`). Behind a public domain the only acceptable host is that
  domain.
- **Some endpoints act on the machine the server runs on.** On a laptop that
  is the person's own machine; on a VPS it is shared infrastructure:
  - `POST /api/morse/send` and scenario runs make HTTP requests from the
    server (ADR 0023). From a VPS, a signed-in user could reach the provider's
    metadata endpoint or the private network behind it: SSRF, and the
    territory of invariant 11.
  - The folder chooser (ADR 0030), adding a folder as a workspace, and the
    code map of a plain repository (ADR 0025/0028) read the server's disk.
- **The Linux binaries need glibc 2.39** (verified on the 0.19.0
  `x86_64-unknown-linux-gnu` binary). Many VPS images still ship Ubuntu 22.04
  (glibc 2.35) or Debian 12 (2.36), so the server would not start there.

Decided with the owner, 2026-10-11: one team per server (not a multi-tenant
service); the server's workspaces are clones that sync with the team's forge
(GitHub, GitLab, …); people sign in with an invite link and a password.

## Options considered

| Option | Cost | Consequence |
|---|---|---|
| Keep one shared token, put the server behind a VPN | Nothing in DIT | Every write still committed as one alias; no way to remove one person; a VPN is exactly the setup a non-technical user cannot do |
| HTTP basic auth at a reverse proxy, DIT unchanged | A proxy config | Identity never reaches DIT, so attribution stays wrong; the proxy password is shared or managed outside DIT |
| Sign in with GitHub/Google (OIDC) only | An OAuth app per server, an outside provider, a new HTTP client path | Clients and designers without those accounts are locked out; an admin must register an app before anyone can sign in |
| A multi-tenant service (many teams per server) | Tenant isolation through every read and write, quotas, billing | Several times the work and the blast radius; not asked for |
| **One team per server; accounts and sessions in DIT; invite link + password; author per request; server-side features locked down; git synced to the forge with ADR 0036's loop** | Accounts, sessions, an invite flow, a guard change, a role check, a musl build | Works on any VPS with no outside service; every commit names its person; the developers' remote stays where it is and doubles as the backup |

## Decision

**A team server is the same binary in a stricter mode: `dit serve`. Local
`dit ui` is unchanged.**

### 1. The mode and the network

- `dit serve --public-url https://dit.example.com [--port 7700]` runs team
  mode. It binds `127.0.0.1` and expects a reverse proxy in front that
  terminates TLS. Caddy is the documented default, because it obtains and
  renews certificates by itself with a two-line config. DIT does not
  terminate TLS or speak ACME itself: that would add a TLS stack and a
  certificate store to a binary whose every other user runs on localhost.
- The public URL must be `https://`, except for `localhost` or `127.0.0.1`
  while trying it out. The `Host` check accepts exactly the public URL's host
  in team mode. The private-IP wildcard is a LAN convenience and does not
  apply.
- It serves every workspace under one folder (`--root`, default
  `/var/lib/dit`), as `dit ui --all` serves the registry (ADR 0028).

### 2. People: accounts, invites, roles

- **Accounts live on the server, never in a repository**:
  `<config>/team/accounts.json`, written through `dit-store::atomic`. Each
  account has an alias (the same charset as today's aliases, because it becomes
  the commit author and comment file names), a display name, an email used as
  the commit author's email, a role, and a password hash. Passwords are
  hashed with **Argon2id** through the `argon2` crate (RustCrypto, 0.5).
  That is a new dependency, needed because a password store must not invent
  its own hashing; it gets recorded in DESIGN §9.
- **The first admin.** `dit serve --init` prints a one-time setup link in the
  terminal, valid for one hour. Opening it creates the admin account. That is
  the only step that needs a terminal.
- **Invites.** An admin creates an invite in the browser for a role. It is a
  single-use link, valid for 7 days, that the admin sends however they like.
  DIT sends no email, so no SMTP is involved. Opening it asks for a name, an
  alias and a password, and signs the person in.
- **Roles.**
  - `viewer` reads everything.
  - `member` writes issues, docs and comments, claims and moves cards. This
    is the default for an invite.
  - `admin` also manages people, invites, workspaces and settings.
  Removing a person ends their sessions at once. Their commits keep their
  name: history is not rewritten.

### 3. Sessions and the guards

- Signing in sets a session cookie: `__Host-dit_session`, `HttpOnly`,
  `Secure`, `SameSite=Strict`, holding a random 256-bit id. Sessions are
  stored on the server, expire after 30 days unused, and end on sign-out
  or when the account is removed.
- **Why a cookie here, when DESIGN §6.5 says "never in a cookie":** that rule
  defends a server on `localhost`, which any page on the web can make the
  browser call. A per-tab token in a header is the right defense there. On a
  team server the token would have to live in the page's storage for days,
  readable by any script injection. An `HttpOnly` cookie is not. The CSRF
  exposure a cookie brings is closed by `SameSite=Strict` plus a check on
  every write that `Origin` (or `Sec-Fetch-Site: same-origin`) names the
  public URL. Local mode keeps the token.
- Signing in is rate-limited per account and per client address, with a
  growing delay, and failures are logged without the password.
- **The author of every write is the person whose session made it.** Each of
  the 27 `state.me()` reads becomes the request's actor, taken from the
  session by an extractor. `Dit::transaction(author)` already takes the
  author per call, so `dit-core` does not change. The role check sits in the
  same extractor, so no route can forget it.

### 4. What a team server does not do

Turned off in team mode, refused with a message that names the reason:

- **Morse sends and runs** (`/api/morse/send`, scenario runs). They stay
  readable, and a developer proves a seam from their own machine
  (`dit morse sync`), as before. Sending from a shared server is SSRF, and
  nothing about a team server makes it safe (invariant 11).
- **The folder chooser, adding a folder as a workspace, and the code map of
  a plain repository.** On a server those read the server's disk. Admins
  create workspaces only by name under `--root`, or by cloning a remote URL
  (§5).
- **A linked checkout named in `repos:`.** `.dit/config.yaml` is repository
  content anyone with push access writes; a `remote:` that is a local path
  would let the code map or a Morse spec read any git repository on the
  server's disk. Every workspace a team server serves — and its background
  sync loop — is *confined* (`Dit::confine`): it reads only its own
  repository, and drops what an unconfined run indexed from a linked one. A
  linked root or spec stays listed, with the reason it is not read.
- **Environments and their secrets** (`.dit/morse.local.yaml`). They live on
  the machine DIT runs on; on a shared server that file would be everyone's,
  and with no sends there is nothing to use it for. Writing or importing one
  is refused; reading what an operator left there is not.
- **`dit upgrade` from the browser** (there is none today, and this keeps it
  that way). The operator upgrades the binary.

The browser follows the server: no Send or Run on a team server (a note
names `dit morse sync` instead), no environment editing, and no "add an
existing folder" in the workspace menu.

### 5. Git: each workspace syncs with the team's forge

- An admin adds a workspace by giving a git URL (SSH or HTTPS). The server
  clones it under `--root`, registers the merge driver, and switches on
  background sync (ADR 0036). Commits made through the browser reach the
  forge within seconds. Developers' and AI sessions' commits arrive within
  the sync interval, and `dit wait` and browser notifications work as they
  do between two laptops.
- The server authenticates to the forge with its own SSH key,
  `~/.ssh/id_ed25519` of the server user, made with `ssh-keygen` the first
  time an admin asks for it and never replaced. The admin page shows the
  public half to paste into the forge as a deploy key with write access. The
  first clone trusts the forge's host key on first sight
  (`StrictHostKeyChecking=accept-new`): there is no person at a terminal to
  answer.
- The URL an admin types is checked before git sees it
  (`dit_vcs::remote::CheckedRemote`): only `git@host:path`, `ssh://…` and
  `https://…` are accepted. `ext::` and the other remote helpers (which run
  programs), `file://` and plain paths (the server's disk), a leading `-`
  (an option) and credentials in the URL are refused, and the clone runs
  with `protocol.allow=never` plus the one transport the URL names, and `--`
  before it. A token in an HTTPS URL is refused rather than supported: it
  would sit in plain text in the clone's `.git/config`. HTTPS serves public
  repositories; a private one is reached over SSH.
- What is cloned must already be a DIT workspace; anything else is removed
  and refused.
- A sync held up by a conflict shows as **"Needs attention"** for admins, never
  with the words commit, rebase or conflict on the normal path (Risk #7).
  Resolving it is a developer's job, from a clone.

### 6. Packaging

- **Static Linux binaries** (`x86_64-unknown-linux-musl`,
  `aarch64-unknown-linux-musl`) join the release, so the server starts on any
  distribution regardless of its glibc. The glibc builds stay for desktops.
- The README documents a systemd unit and a Caddy config. A container image
  comes later, if asked for.

### Invariant check

- I1: accounts, sessions and server keys are server configuration outside
  every repository, written atomically. Repository files are still written
  only through transactions.
- I7: no DIT file gains anything that runs or fetches. The forge URL is
  server configuration an admin typed in, not repository content.
- I10: comrak and the CSP are unchanged; team mode serves the same headers.
- I11: team mode closes the one path through which repository content
  (a scenario's server) chooses a destination the server would send to.
- The `Host` check, the session and the CSRF check are `dit-server` security
  paths: test-first.

## Consequences

- A PM, a designer or a client gets a link, picks a password, and works. Every
  change they make is a commit in their name, in the same repository the
  developers and their agents use.
- Developers keep their remote. The server is one more clone, so losing the
  VPS loses no work that has synced.
- A team server is less capable than a laptop: no Morse sends, no code map of
  an arbitrary repository, no folder picking. That is the price of being
  shared.
- DIT now stores password hashes. The accounts file is the most sensitive
  thing it keeps, and `dit doctor` on the server checks its permissions
  (0600).
- Two auth shapes now live in `dit-server`: a token for local mode, a session
  for team mode. The guard picks one per process, never both on one request.
- Single writer per workspace on the server: the server's writes are
  serialized as they are today, so many people in the browser do not conflict
  with each other. Conflicts can only come from outside, through sync.

## Verification

Nothing is built yet; the build is planned in `docs/plans/team-server.md`.
To verify as each part lands, each with the command and its output:

- **Static Linux builds.** Built in `rust:1-alpine` (Rust 1.99, `musl-dev
  g++ make perl git`) with the release command — `cargo build --release
  --locked --features embed-ui -p dit-cli --target
  aarch64-unknown-linux-musl` — every dependency compiled, bundled SQLite,
  the tree-sitter grammars and `ring` included, in 5 min 24 s: `ELF 64-bit
  LSB executable, ARM aarch64, statically linked`. In a clean
  `ubuntu:22.04` (`glibc 2.35`, `git 2.34.1`) the binary ran `dit init`,
  made an issue, and served `dit serve --init` with its embedded UI. The
  x86_64 build runs the same command on the x86_64 runner; it is proven by
  the first release that includes it.
- **The installer.** Against a local mirror (`DIT_RELEASE_BASE=file:///…`):
  Ubuntu 22.04 and Alpine 3.20 chose the musl build, checked it against its
  SHA-256 and installed it; Ubuntu 24.04 chose the gnu build; a tampered
  digest stopped the install with nothing written. Before this, the
  installer did not check the digest at all, though the README said it did.
- **Behind Caddy.** `dit serve --public-url https://localhost:8443` in one
  container, Caddy (`tls internal`, `reverse_proxy 127.0.0.1:7700`) in a
  second sharing its network: the first admin was made through Caddy over
  HTTP/2; the cookie arrived as `__Host-dit_session=…; Path=/; HttpOnly;
  Secure; SameSite=Strict`; a write with `Origin: https://evil.example` was
  refused (403), the same write from the public origin landed (201) as a
  commit in the signed-in person's name; a request to DIT around Caddy, with
  a local `Host`, was refused (403).
- **A workspace from the forge, end to end.** Two containers on one
  network: a "forge" running `sshd` with a bare repository holding a DIT
  workspace, and a team server running the static build. Through the API:
  the first admin by setup link; `GET /api/server/key` made the deploy key;
  added to the forge's `authorized_keys`; `POST /api/workspaces/clone` with
  `git@e2e-forge:plan.git` answered 201 (host key accepted on first sight,
  no prompt); an issue made on the server; 25 s later the forge's log held
  `create …: Made on the team server` with `Dit-Author: ops`, and the
  workspace list showed `"state": "synced"`. The URL checks have their own
  tests (`anything_that_could_run_a_command_or_read_the_disk_is_refused`),
  and the clone policy refuses `file://` even for a valid local repository.
- **Upgrading keeps the build.** `dit upgrade` named the gnu archive on every
  Linux; a musl install would have upgraded itself into a binary that does
  not start there. It now follows the build it is
  (`an_upgrade_keeps_the_build_it_was_installed_as`).
- From the server, Morse cannot be made to send: both endpoints refuse in
  team mode, and a listener on the server's own loopback receives no
  connection (`morse_never_sends_from_a_team_server`).
- A workspace whose `repos:` links another git repository on the server's
  disk shows a "team server" problem instead of that repository's files —
  the test first proved the unconfined server did read it
  (`a_team_server_reads_no_checkout_its_workspace_links_to`,
  `a_confined_workspace_reads_no_spec_from_a_linked_checkout`).
- A removed account's open session stops working on its next request.

## Addendum, 2026-12-29: git's author is the person

Found by running v0.20.2: §2 says an account's email is "the commit author's email", but commits left the server as
`dit <dit@dit.local>` with the person only in the `Dit-Author` trailer. From now on:

- On a team server git's **author** is the account's name and email, looked up when the commit is made. The
  **committer** stays the server, and the `Dit-Author` trailer stays: DIT's own history still reads the alias from it,
  so nothing already recorded changes meaning. A settings change now carries both too.
- A name or email is free text. Control characters, `<` and `>` are removed before git sees them, because they could end
  the author line and write another header. If nothing usable is left, the alias and `<alias>@dit.local` stand in.
- Pages that arrive are attributed by alias when the committer is not the author, so a display name that equals
  somebody else's alias cannot hide a page from them.
- `dit ui`, `dit serve`'s own housekeeping commits and the CLI are unchanged: the clone's git identity is the author.

## Addendum, 2026-12-29: which failed sync needs a person

Found by running v0.20.2: §5 marks a sync held up by a conflict as "Needs attention", but a changed host key or a
removed deploy key only showed `offline`, forever. Now `dit-vcs` says why a fetch or push failed (`RemoteFailure`):

- git and OpenSSH exit 128 and 255 for every one of these, so the exit code says nothing. The wording is the only
  signal; it is matched in English, which git is told to print, against phrases recorded from real runs.
- A failure that passes by itself (name lookup, connection, timeout, a forge's 5xx, two pushes in one moment) stays
  `offline` and is tried again. A refusal is `cannot sync`, which needs attention.
- **An unrecognised failure needs attention.** A false alarm costs an admin one look and clears itself at the next sync
  that works, 15 seconds later; a missed one leaves everybody's work on the server, unpushed, with nobody told.

## Addendum, 2026-12-29: a forgotten password

§2 had no way back for a person who forgot their password, except removing and inviting them again, and none at all for
the last admin, who cannot be removed.

- **An admin makes a reset link** for a person in Settings → People, and sends it themselves, as with an invite. The
  person chooses the password; the admin never sees it. The link is a random 256-bit token, kept only as its SHA-256 in
  `<config>/team/resets.json` (0600), carried in the URL fragment, and used once.
- **24 hours, one per person.** It opens an account that exists, so it lives shorter than an invite, and a new link ends
  the previous one. Removing a person ends links for them. Removing or demoting an admin, or resetting their password,
  ends the reset links and the invites they made: a reset is what follows a stolen session, which could have made some.
- **A change to people or their links is checked twice**: by the guard, and again when it holds the lock on the team's
  files, where the session must still stand and still be an admin's. A request that waited cannot outlive its maker.
- **Using it ends every session of that person**, then signs them in. A sign-in with the old password that was being
  checked at that moment is refused.
- A bad link gets one answer, whether it was unknown, used, expired or for someone who left, and counts against the
  address it came from, in the same limit as failed sign-ins.
- **The last admin** needs someone outside the page: `dit serve --public-url <url> --reset-password <alias>` prints a
  link and exits. Unlike `--init` it does not serve, because the running server reads the link from the same file, so
  nobody is interrupted. It gives nothing new to whoever runs it: that user can already write the accounts file.
