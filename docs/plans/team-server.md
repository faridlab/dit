# Plan: a team server on a VPS

**Status:** accepted 2026-10-11 · **Owner:** @faridlab · **Decision:** [ADR 0037](../adr/0037-team-server-on-a-vps.md)

One team installs DIT on a VPS; everyone — developers, PMs, designers,
clients — opens a URL, signs in as themselves, and every change they make is a
commit in their name, in the repository the developers and their AI sessions
already use. Local `dit ui` does not change.

## Summary of decisions

| | Decision |
| --- | --- |
| **Scope** | One team per server, many workspaces under one `--root`. Not multi-tenant. |
| **Sign-in** | Invite link + password (Argon2id). No email, no OAuth. Roles `viewer`, `member`, `admin`. |
| **Session** | `__Host-dit_session` cookie, `HttpOnly`, `Secure`, `SameSite=Strict`, plus an `Origin` check on every write. Local mode keeps the token. |
| **Attribution** | Every write is authored by the signed-in person; `dit-core` already takes the author per transaction. |
| **Network** | `dit serve --public-url https://…` binds `127.0.0.1` behind Caddy (TLS); `Host` must be the public URL's host. |
| **Off in team mode** | Morse send and run, the folder chooser, adding a folder, code maps of plain repositories. |
| **Git** | Each workspace is a clone of the team's forge repository, synced by the ADR 0036 loop, with a server-held deploy key. |
| **Packaging** | Static musl Linux binaries in every release; a systemd unit and a Caddyfile in the README. |

## Phases

Each phase ends green on `just check` and `just web-test`, and lands as
commits that each state one reason. Security paths are test-first
(CLAUDE.md): the `Host` check, the session, the CSRF check and the role
check get their failing tests before their code.

### Phase 1 — people, sessions and attribution (`dit-core`, `dit-server`) — done 2026-10-11

The foundation; nothing user-visible is reachable without it.

1. **Accounts store** — `dit-core/src/team.rs`: load and save
   `<config>/team/accounts.json` through `dit-store::atomic` (mode 0600);
   alias rules shared with comment file names; Argon2id hashing behind two
   functions (`hash_password`, `verify_password`). `argon2` recorded in
   DESIGN §9 with the reason. Tests: round-trip, wrong password, a file
   left world-readable is refused and reported by `dit doctor`.
2. **Sessions** — server-side store keyed by a random 256-bit id; 30-day idle
   expiry; ended by sign-out and by removing the account. Tests: expiry, a
   removed account's session fails on its next request.
3. **The team guard** — `dit-server/src/security.rs` gains the team-mode path:
   exact `Host` match against the public URL (no private-IP wildcard), the
   session cookie instead of the token, and a write check (`Origin` or
   `Sec-Fetch-Site: same-origin`). Pinned in `tests/security.rs` first:
   a cross-site POST, a forged `Host`, a missing cookie, a `localhost` token
   offered to a team server — each refused.
4. **The actor extractor** — one axum extractor yields the request's actor
   (alias + role) in both modes: local mode returns today's `me`, team mode
   the session's person. The 27 `state.me()` reads move to it; writes demand
   `member`, people and workspace administration demand `admin`. A test
   walks every write route with a `viewer` session and expects 403.
5. **`dit serve`** — `dit-cli`: `--public-url`, `--root`, `--port`,
   `--init` (prints a one-time setup link, valid one hour, at
   `<public-url>/#/setup/<token>`; the server side, `POST /api/auth/setup`,
   is built — the page it opens is Phase 2).

### Phase 2 — the pages people see (`apps/web`, `dit-server`) — done 2026-10-11

1. **Setup page** for the first admin (from the `--init` link).
2. **Sign-in page**, with the rate limit's delay shown as a wait, not an error.
3. **Join page** from an invite: name, alias (suggested from the name),
   password.
4. **People page** (admin): invite with a role, copy the link, change a role,
   remove a person.
5. **The shell knows who you are**: the status bar shows the signed-in person;
   sign-out in Settings; controls a `viewer` cannot use are not shown, never
   shown-and-dead (no dead controls) — `useCanWrite()` / `useIsAdmin()` in
   `lib/queries.ts`. Morse's editing controls are gated with Phase 3, which
   reworks Morse on a team server anyway.
6. Risk #7 language on these pages and on sync state: "Saved", "In sync",
   "Needs attention" — never commit, rebase or conflict.

### Phase 3 — what a shared server must not do — done 2026-10-11

1. Morse send and run refuse in team mode with a message naming why and what
   to run instead (`dit morse sync` from a developer machine). Test: a request
   aimed at `169.254.169.254` never leaves the server.
2. The folder chooser, adding a folder and plain-repository code maps refuse
   in team mode; the UI hides their entry points.
3. Workspaces are created only by name under `--root` or from a git URL
   (Phase 5).
4. Found while building it: workspaces (and their sync loops) are confined,
   so a `repos:` entry naming a local path is never read; environment writes
   and imports are refused. Both recorded in ADR 0037 §4.

### Phase 4 — packaging for any VPS — done 2026-10-11 (the x86_64 musl build is proven at the next release)

1. Release matrix gains `x86_64-unknown-linux-musl` and
   `aarch64-unknown-linux-musl`. Verify first, in a throwaway branch, that
   bundled SQLite, the tree-sitter grammars and `ring` build for musl; record
   the commands and output in ADR 0037's Verification.
2. `install.sh` prefers the musl build on Linux when glibc is older than 2.39.
3. README: a "Run a team server" section — install, `dit serve --init`, a
   systemd unit, a two-line Caddyfile, and how to upgrade.
4. Smoke test on a fresh Ubuntu 22.04 VM: install, init, invite, sign in from
   a second browser, edit, see the commit on the forge.

### Phase 5 — workspaces from the forge — done 2026-10-11

1. Admin adds a workspace from a git URL; the server clones it under
   `--root`, registers the merge driver, and switches on background sync.
2. The server's deploy key: generated once, the public half shown on the admin
   page to paste into the forge. HTTPS serves public repositories only — a
   token in the URL would be stored in plain text, so it is refused (ADR 0037 §5).
3. A held-up sync shows as "Needs attention" to admins, with what a developer
   should do.

## Not in this plan

- Multi-tenant hosting, billing, quotas.
- Email (invites are links the admin sends), OAuth/OIDC sign-in.
- TLS inside DIT, a container image — later, if asked for.
- Presence ("who is looking at this issue") — DESIGN §5.3 Layer 4, separately.
