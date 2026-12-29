# Plan: read keys for AI clients

Status: proposed, 2026-12-29. The decision is [ADR 0042](../adr/0042-read-keys-for-ai-clients.md); this is the
specification to build from. It extends the team server of [ADR 0037](../adr/0037-team-server-on-a-vps.md) and
serves the projections of [ADR 0039](../adr/0039-structured-issue-context.md). Written against commit `560a45c`.

Not to be built before the pilot of issue context has shown a client that needs it (decided 2026-12-29).
Line numbers and other plans' state are those of commit `560a45c`: check them again before starting.

Words used here: a **read key** is the credential; the **reader** is the surface under `/api/read/v1/`; the
**browser surface** is everything a person's session reaches today; a **grant** is one workspace name in a key.

## 1. Summary of decisions

| Topic | Decision |
| --- | --- |
| Build it? | Yes, as an option that is off by default. It serves a client that cannot keep a clone and only reads. Everything that writes keeps using a forge clone |
| Switch | `dit serve … --read-keys`. Without it the routes do not exist |
| Key | `dit_read_` + 64 hex (256 random bits). Only its SHA-256 is stored |
| Files | `<config>/team/read-keys.json` (written only by the command), `<config>/team/read-key-state.json` (written only by the server). Both 0600 |
| Who makes it | The operator: `dit read-key new|list|revoke`, run as the service user. No page, no browser endpoint |
| Grants | One to eight workspace names in each key. No wildcard. One scope: read |
| Expiry | Always. 30 days by default, 90 at most |
| People | No account makes a key, so removing, demoting or resetting a person does not end one. The record names its maker so the invite rule can apply later |
| Boundary | One guard function before every reader handler; a handler gets the workspace only as the `Granted` value it makes |
| Endpoints | Five `GET`s under `/api/read/v1/w/<workspace>/`: `context/<ref>`, `ready`, `issues`, `issues/<ref>/comments`, `arrivals` |
| Freshness | An answer describes `HEAD` or is a 503 with `Retry-After` |
| Limits | 1 MiB an answer, 4096 bytes an address, 120 requests a minute and 2 at a time for each key, 50 bad keys in 15 minutes for each address |
| Follow-ups | Unchanged from the CLI. Each answer adds a `remote` object naming the five reads |
| Out | Writes, claims, MCP, a remote CLI transport, documents and code reads, a workspace list, a health endpoint, keys made in the page, anything multi-tenant |

## 2. What the source does today

| Fact | Where |
| --- | --- |
| In team mode every request goes to one guard, which reads only the session cookie | `crates/dit-server/src/security.rs:106-108`, `crates/dit-server/src/team.rs:176-235`, `:248-258` |
| A path without `/api/` is served with no session | `team.rs:188` |
| The same guard runs twice for a workspace request: in the hub, then in the workspace's router after the prefix is removed | `crates/dit-server/src/hub.rs:203-211`, `crates/dit-server/src/routes/mod.rs:61-69` |
| The hub keeps one router for each opened workspace, and no handle to its state | `hub.rs:77`, `:119-158` |
| A workspace opened by a team server is confined and commits in the person's name | `hub.rs:132-140`, `crates/dit-core/src/code.rs:335` |
| An unknown workspace is answered "no workspace called `<name>` on this machine" | `hub.rs:124-126` |
| A handler reaches the workspace through `read_dit`, which holds the workspace's one mutex for the whole read | `routes/mod.rs:75-98` |
| Failed sign-ins are counted for each alias and each client address, in memory, over 15 minutes | `team.rs:36-38`, `:266-288`, `:450-457` |
| Secrets are 256 random bits; files hold SHA-256 digests; files are written 0600 and refused when others can read them | `crates/dit-core/src/lib.rs:807`, `crates/dit-core/src/team.rs:344-465`, `:768`, `:860`, `crates/dit-store/src/atomic.rs:42` |
| `dit doctor` checks the four team files | `crates/dit-core/src/team.rs:823-857` |
| The context page takes the workspace name and the public origin from its caller, and reports the commit it describes | `crates/dit-core/src/page/mod.rs:59-69`, `:660-668`, `crates/dit-core/src/maintenance.rs:832-857` |
| `Dit::observed` and `DitError::not_current` are `pub(crate)` | `maintenance.rs:832`, `crates/dit-core/src/error.rs:94` |
| `arrivals` sends only a commit id to git | `crates/dit-core/src/arrivals.rs:135-142` |
| A follow-up command is built from constants, the workspace name and ids | `crates/dit-core/src/followup.rs:11-34` |
| `dit serve` builds the gate and the hub; `--reset-password` is a flag that prints and exits | `crates/dit-cli/src/commands/workspace.rs:196-251`, `crates/dit-cli/src/cli.rs:109-129`, `crates/dit-cli/src/main.rs:89-99` |
| No request is logged by DIT: there is no trace layer | no `TraceLayer` or `tower_http` in the tree |
| The backup leaves out sessions, invites and reset links | `docs/team-server.md:266-269` |
| A source test pins that no read handler under `routes/` reaches a Morse send | `tests/invariants.rs:634-669` |

## 3. Threats

"Test" names the test in section 11 that fails before the defence exists. All reader tests are in
`crates/dit-server/tests/reader.rs` unless a path is given.

| # | Threat | Defence | Test |
| --- | --- | --- | --- |
| T1 | A key granted workspace A reads workspace B | The grant is checked against the workspace name in the path before anything is opened; a handler has no other way to a workspace | `a_key_reads_only_the_workspaces_it_names` |
| T2 | The answer for A carries something of B: an issue with the same number, a title behind a blocker id, a page, a workspace name, a path on the disk | Every id is resolved in A's index only; confinement (ADR 0037); follow-ups carry the granted name only; errors are fixed sentences | `nothing_of_another_workspace_is_in_any_answer` |
| T3 | Finding out which workspaces exist | "Not granted" and "not there" are one 404 with one body; the grant is checked before the registry is read. No endpoint lists workspaces | `a_workspace_that_is_not_granted_looks_like_one_that_is_not_there` |
| T4 | A key used on the browser surface: issues, people, invites, settings, a write, Morse, the live socket | The browser guard reads no `Authorization` header; the reader has no such routes | `a_key_opens_nothing_on_the_browser_surface` |
| T5 | A session cookie used on the reader, alone or beside a key | The reader's guard reads no cookie | `a_session_opens_nothing_on_the_reader` |
| T6 | A page in a browser, DIT's own or another site's, uses a key | A request with `Origin`, `Sec-Fetch-Site` or `Sec-Fetch-Mode` is refused; no CORS header is ever sent; `OPTIONS` is refused | `a_request_from_a_web_page_is_refused` |
| T7 | The surface is reachable on a server whose operator never asked for it | The routes are added only with `--read-keys` | `without_the_switch_there_is_no_reader` |
| T8 | A stolen key file opens the reader | The file holds SHA-256 digests only, is 0600, and is refused when others can read it | `crates/dit-core/tests/read_keys.rs`: `the_file_holds_no_key_and_only_its_owner_reads_it` |
| T9 | Guessing a key | 256 random bits; a key that has the wrong shape is refused before the file is read; 50 refusals from one address in 15 minutes hold that address back | `a_bad_key_says_nothing_and_too_many_are_held_back` |
| T10 | Telling an expired key from a revoked, unknown or malformed one | One 401, one body, for all of them and for no key at all | `missing_unknown_expired_and_revoked_keys_get_one_answer` |
| T11 | A key that never ends | Expiry is required: 1 to 90 days | `crates/dit-core/tests/read_keys.rs`: `a_key_always_expires_within_ninety_days` |
| T12 | A revoked key keeps working | The server reads the key file on each request | `a_revoked_key_stops_at_its_next_request` |
| T13 | A workspace is removed and another repository is added under its name; an old key reads the new one | The server records when a workspace is removed; a key made before that does not read that name | `a_key_made_before_a_workspace_was_removed_does_not_read_its_successor`; `crates/dit-core/tests/read_keys.rs`: `a_grant_ends_when_its_workspace_is_removed` |
| T14 | A request to the loopback port with a forged `Host`, around the proxy's name | The existing `Host` check is the reader's outermost layer too | `the_reader_answers_only_at_the_public_host` |
| T15 | The key crosses the network in clear text | The public URL must be `https` (ADR 0037); a request the proxy reports as `http` is refused before the key is read; the client example allows `https` only | `a_request_that_arrived_as_http_is_refused` |
| T16 | The key lands in a log, a process list or shell history | The key is read from the header only; DIT logs neither the header nor the query; the command prints it once on standard output and never takes it as an argument; the client example keeps it out of arguments | `no_answer_and_no_log_line_holds_a_key`; `crates/dit-cli/tests/cli.rs`: `read_key_new_prints_the_key_once_and_list_never_does` |
| T17 | The key is sent on to another host by a redirect | No reader answer is a redirect; the client example follows none | `no_reader_answer_is_a_redirect` |
| T18 | A reader exhausts the server: huge budgets, long queries, deep pages, many requests, slow reads that hold the workspace's lock | Budget 0 to 20000 (ADR 0039); address at most 4096 bytes; page sizes capped; answers at most 1 MiB; 120 requests a minute and 2 at a time for each key; the wait for a current index happens outside the lock | `a_key_is_held_to_its_limits`, `every_answer_stays_under_the_byte_cap` |
| T19 | A reader makes the server send a request, read a linked checkout, or write | The reader calls a fixed list of read functions; a source test forbids the rest; the workspace handle is the confined one | `tests/invariants.rs`: `the_reader_only_reads`; `a_linked_checkout_is_not_read_for_a_key` |
| T20 | A reader's input reaches git or SQL as something other than data | The reference is at most 64 bytes of `#` and alphanumerics and goes to `Dit::resolve`; `since` is 4 to 64 hex characters; DQL is compiled by `dit-query`; unknown query parameters are refused | `strange_parameters_are_refused_before_the_workspace_is_read` |
| T21 | Text an attacker wrote in the workspace tells the AI client what to do | Not solved here: the reader serves workspace content, which is untrusted (DESIGN §17.1). Follow-up commands and `remote` are built by DIT, never copied from content. The key cannot write, so an injected instruction cannot act through it | `the_remote_object_is_built_from_the_address_alone` |
| T22 | An old backup brings a revoked key back | Both key files are left out of the backup | runbook text, section 10 |
| T23 | A stolen admin session makes a key that outlives it | No page and no browser endpoint makes a key | `a_key_opens_nothing_on_the_browser_surface` asserts `/api/read-keys` does not exist |

Accepted, not defended: a process on the server itself can reach the loopback port with the right `Host` (as it
can today with a cookie); a client that sends its key to port 80 has disclosed it before DIT sees the request
(rotate the key); whoever holds a key can read its workspaces from anywhere until it is revoked (no address
allow-list in this version).

## 4. The key store (`dit-core`)

New file `crates/dit-core/src/read_keys.rs`, declared `pub mod read_keys;` in `crates/dit-core/src/lib.rs` beside
`pub mod team;` (`lib.rs:42`). `digest` (`team.rs:768`) and `refuse_if_readable_by_others` (`team.rs:860`, `:874`)
become `pub(crate)` and are reused. No new dependency.

```rust
pub const READ_KEYS_FILE: &str = "team/read-keys.json";
pub const READ_KEY_STATE_FILE: &str = "team/read-key-state.json";
pub const READ_KEY_PREFIX: &str = "dit_read_";
pub const READ_KEY_DEFAULT_DAYS: i64 = 30;
pub const READ_KEY_MAX_DAYS: i64 = 90;
pub const READ_KEY_MAX_WORKSPACES: usize = 8;
pub const READ_KEYS_MAX: usize = 32;

/// One read key, as everything outside this module sees it: never the key, never its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadKey {
    /// The first 12 characters of the digest: the handle in lists and logs.
    pub id: String,
    pub name: String,
    /// The workspaces it reads, sorted.
    pub workspaces: Vec<String>,
    /// Who made it: `(the server)` for the operator's command.
    pub by: String,
    /// Seconds since the epoch.
    pub created: i64,
    pub expires: i64,
}

/// The read keys of one server. Written only by the operator's command.
pub struct ReadKeys { /* file, digest -> ReadKey */ }

impl ReadKeys {
    pub fn load(config_dir: &Path) -> Result<ReadKeys, DitError>;
    pub fn create(&mut self, name: &str, workspaces: &[String], days: i64, by: &str, now: Now)
        -> Result<(String, ReadKey), DitError>;
    /// The key behind `offered`, when it has the right shape, is known and has not expired.
    pub fn check(&self, offered: &str, now: Now) -> Option<&ReadKey>;
    pub fn list(&self) -> Vec<ReadKey>;                    // by `created`, then `id`
    pub fn revoke(&mut self, id_or_name: &str) -> Result<ReadKey, DitError>;
}

/// Whether `offered` is `dit_read_` and 64 lowercase hex characters. Nothing else is looked up.
pub fn has_key_shape(offered: &str) -> bool;

/// What the server remembers about keys. Written only by the running server.
pub struct ReadKeyState { /* file, used: id -> epoch, removed: workspace -> epoch */ }

impl ReadKeyState {
    pub fn load(config_dir: &Path) -> Result<ReadKeyState, DitError>;
    /// The grant rule: the key names the workspace, and was made after a
    /// workspace of that name was last removed.
    pub fn allows(&self, key: &ReadKey, workspace: &str) -> bool;
    /// Record a use. Writes at most once an hour for each key; says whether it wrote.
    pub fn touch(&mut self, id: &str, now: Now) -> Result<bool, DitError>;
    pub fn last_used(&self, id: &str) -> Option<i64>;
    /// A workspace of this name is gone: keys made until now stop reading the name.
    pub fn workspace_removed(&mut self, workspace: &str, now: Now) -> Result<(), DitError>;
}
```

Rules:

- **`load` fails closed.** A missing file is an empty store. A file other users can read, a file that is not
  JSON, or one whose `version` is not `1` is an error; the server treats an error as "no key is valid" and logs it.
  This differs from `Sessions::load` (`team.rs:363-387`), which reads a broken file as empty: here a broken state
  file must not forget that a workspace was removed.
- **`create`** refuses: a name that is not `[a-z][a-z0-9-]{0,31}`; a name a stored, unexpired key has; zero or more
  than `READ_KEY_MAX_WORKSPACES` workspaces; a workspace name that is not `[a-z][a-z0-9_-]{0,47}`
  (`registry.rs:65-70`); `days` outside 1 to `READ_KEY_MAX_DAYS`; more than `READ_KEYS_MAX` unexpired keys. It
  drops expired records, sorts and deduplicates the workspaces, and returns the key as
  `READ_KEY_PREFIX` + `crate::generate_token()?`. The digest is taken over the whole key, prefix included.
- **`check`** returns `None` unless `has_key_shape`. Lookup is by digest in a map, as for sessions; no comparison
  of secrets happens, so there is nothing to make constant-time.
- **`allows`** is `key.workspaces` contains `workspace`, and `removed[workspace]` is absent or less than
  `key.created`. A key made in the same second as a removal is refused.
- **`touch`** uses the hour `Sessions` uses (`TOUCH_EVERY_SECS`, `team.rs:32`; make it `pub(crate)`).
- **`doctor`** (`team.rs:828`): add both files to the list it checks.
- `Debug` for both stores prints the file and a count, as `Invites` does (`team.rs:488-495`).

File shapes:

```json
{ "_": "DIT team server read keys (ADR 0042): SHA-256 of each key, never the key. Keep private.",
  "version": 1,
  "keys": [ { "digest": "<64 hex>", "name": "pilot", "workspaces": ["plan"], "by": "(the server)",
              "created": 1798560000, "expires": 1801152000 } ] }
```

```json
{ "_": "DIT team server read key state (ADR 0042): written by the running server only.",
  "version": 1,
  "used": { "<12 hex>": 1798563600 },
  "removed": { "plan": 1798570000 } }
```

Two files, one writer each: the command writes the first and the server the second, so the two processes never
lose each other's change. That is the gap `docs/risk-register.md` accepts for `resets.json`; it is not repeated.

## 5. The command (`dit-cli`)

`crates/dit-cli/src/cli.rs`: a new `Command::ReadKey { action: ReadKeyAction }` after `Serve` (`cli.rs:129`), and
`#[arg(long)] read_keys: bool` on `Serve`. `crates/dit-cli/src/main.rs:89-99` passes the flag on and dispatches the
new command. The functions go in `crates/dit-cli/src/commands/workspace.rs` beside `reset_password` (`:196`).

```
dit read-key new <name> --workspace <name> [--workspace <name>]… [--days <1-90>]
dit read-key list
dit read-key revoke <handle|name>
```

- All three use `dit_core::config_dir()`, like `reset_password`. They need no public URL and do not serve.
- **`new`** refuses a workspace that is not in the registry (`Registry::load(&config)?.get(name)`): a typing
  mistake must not make a key for a name someone adds later. It prints the key and a line break on standard
  output and nothing else there. On standard error it prints: the handle, the name, the workspaces, the expiry
  date, "this key is shown once", and "the server reads keys only when it runs with `--read-keys`".
- **`list`** prints one line for each stored key: handle, name, workspaces, made, expires or `expired`, last used
  (to the hour, or `never`), and `ends: <workspace> was removed` for a grant `allows` refuses. Never a key.
- **`revoke`** prints the handle and name it removed. An unknown one is exit 1 with `no read key `<x>``.
- `serve(public_url, root, port, init, read_keys)` (`workspace.rs:208`) calls
  `TeamGate::open_with(public_url, &config, read_keys)` (section 6.1) and, with the flag, prints
  `read keys are on: /api/read/v1/` after the listening line.

## 6. The reader (`dit-server`)

New module `crates/dit-server/src/reader/`: `mod.rs` (router, guard, `Granted`, errors, limits) and `answers.rs`
(the three shapes of section 7 that have no projection in `dit-core`). Declared `mod reader;` in
`crates/dit-server/src/lib.rs`.

### 6.1 Wiring

- `crates/dit-server/src/team.rs`: `TeamGate` gains `read_keys: bool` and
  `pub fn open_with(public_url, config_dir, read_keys: bool)`; `open` (`team.rs:93`) calls it with `false`, so
  no existing caller changes. Add `pub(crate)` accessors `origin()`, `config_dir()`, `reads_keys()`. Make
  `held_back`, `record_failure` (`:266`, `:282`), `client_address` (`:450`), `ADDRESS_FAILURES_ALLOWED` (`:36`)
  and `refuse` (`:440`) `pub(crate)`.
- `crates/dit-server/src/hub.rs:77`: the map holds
  `struct Opened { router: Router, state: Arc<AppState> }` in place of `Router`. `router_for` (`:119`) returns
  `opened(name)?.router`; a new `pub(crate) fn opened(&self, name: &str) -> Result<Opened, HubError>` holds the
  body `router_for` has today. Nothing else about opening changes: the reader gets the same confined handle,
  watcher and mutex the browser gets.
- `hub.rs:169` `hub_app`: when `hub.options.team` is set and `reads_keys()`, merge the reader's router:

  ```rust
  let app = Router::new() /* today's routes, fallback and three layers */ .with_state(hub.clone());
  match reader::router(&hub) { Some(reader) => app.merge(reader), None => app }
  ```

  `reader::router` returns a router that already carries its own layers and state:

  ```rust
  Router::new()
      .route("/api/read/v1/w/{workspace}/context/{reference}", any(context))
      .route("/api/read/v1/w/{workspace}/ready", any(ready))
      .route("/api/read/v1/w/{workspace}/issues", any(issues))
      .route("/api/read/v1/w/{workspace}/issues/{reference}/comments", any(comments))
      .route("/api/read/v1/w/{workspace}/arrivals", any(arrivals))
      .route("/api/read/{*rest}", any(nothing_here))
      .layer(from_fn_with_state(reader_state.clone(), reader::guard))
      .layer(from_fn_with_state(hub.guard.clone(), crate::security::require_local_host))
      .layer(from_fn(crate::security::security_headers))
      .with_state(reader_state)
  ```

  Routes are registered with `any`, not `get`: the guard refuses every method but `GET` itself, with the
  reader's error shape, and `get` would also answer `HEAD`. `crate::security::require_token` is **not** in this
  stack: that is the point. The browser router's `/api/{*rest}` (`hub.rs:196`) and the reader's
  `/api/read/{*rest}` must coexist in one router; see section 12 for the fallback if the route table refuses.
- `routes/mod.rs:75`: `read_dit` becomes `pub(crate)`.
- `hub.rs:570` `remove_workspace`: on a team server, before `registry.remove`, load `ReadKeyState` and call
  `workspace_removed(&name, now)`. If that fails the workspace is not removed. This runs whether or not
  `--read-keys` is on, so switching it on later is safe.
- `dit-core`: `Dit::observed` (`maintenance.rs:832`) and `DitError::not_current` (`error.rs:94`) become `pub`.
  When the `dit ready --format json` change is merged it adds `Dit::settled` beside `observed`; leave that
  `pub(crate)`. The reader does not use it, for the reason in 6.4.

### 6.2 The guard

```rust
/// A workspace a read key may read, made by `guard` and by nothing else.
#[derive(Clone)]
pub(crate) struct Granted {
    workspace: String,
    state: Arc<AppState>,
    origin: String,
    key_id: String,
    key_name: String,
}
```

All fields are private to `reader/mod.rs`; the handlers live in the same module and reach the workspace only
through `Granted::settled` (6.4).

`reader::guard(State(reader), req, next)` answers the first row that applies:

| Step | Check | Answer |
| --- | --- | --- |
| 1 | Path and query together are longer than 4096 bytes | 414 `uri_too_long` |
| 2 | The gate's origin starts with `https://`, and `X-Forwarded-Proto` is present and is not `https` | 400 `insecure_transport` |
| 3 | An `Origin`, `Sec-Fetch-Site` or `Sec-Fetch-Mode` header is present | 403 `browser_request` |
| 4 | `held_back` for `("read-key-address:<client address>", ADDRESS_FAILURES_ALLOWED)` | 429 `rate_limited`, `Retry-After` |
| 5 | Not exactly one `Authorization` header, or it is not `Bearer ` followed by something `has_key_shape` accepts | `record_failure`, 401 `unauthorized` |
| 6 | On the blocking pool: `ReadKeys::load` fails, or `check(offered, now)` is `None` | `record_failure`, warn `read key refused from <address>`, 401 `unauthorized` |
| 7 | The key already has 2 requests running, or has made 120 in the current minute | 429 `rate_limited`, `Retry-After` |
| 8 | The method is not `GET` | 405 `method_not_allowed`, `Allow: GET` |
| 9 | The path is not `/api/read/v1/w/<name>/…` with `<name>` matching `[a-z][a-z0-9_-]{0,47}` literally (no `%`) | 404 `not_found` |
| 10 | `ReadKeyState::load` fails, or `allows(key, name)` is false | 404 `not_found` |
| 11 | `hub.opened(name)` (blocking pool) says there is no such workspace | 404 `not_found`, the same body as step 10 |
| 12 | `hub.opened(name)` fails otherwise | 500 `internal`; the cause goes to the log only |
| 13 | — | `touch`; put `Granted` in the request's extensions; run the handler; log one line |

Notes:

- Steps 1 to 6 are the same for every caller without a valid key, whatever the path or method: nothing about the
  reader's routes is told to someone who has none.
- The failure counter has its own key prefix, so refused keys never hold a person back from signing in, and
  failed sign-ins never hold a key back.
- The counts of step 7 live in the reader's state: `Mutex<HashMap<String /* key id */, Load>>` with
  `Load { minute: u64, count: u32, running: u32 }`. `running` is given back by a value dropped when the request
  ends, so a client that disconnects does not leak a slot. `Retry-After` is the seconds left in the minute, or
  `1` for the concurrency limit.
- The 401 carries `WWW-Authenticate: Bearer`, as `security::unauthorized` does (`security.rs:158`).
- The handlers take `Extension<Granted>` and use `granted.workspace`, never the `{workspace}` path parameter:
  one parser decides which workspace a request names.
- The one log line of step 13, at `info`: `read key `<name>` (<id>) read `<workspace>` <read> <status>`, where
  `<read>` is one of `context`, `ready`, `issues`, `comments`, `arrivals`, `-`. Log calls are made in the async
  function, not on the blocking pool, so a test can capture them.

### 6.3 Errors

One shape, a superset of today's `{ "error": … }`:

```json
{ "error": "<one sentence>", "code": "<code>", "retryable": false }
```

| Status | `code` | `retryable` | Sentence |
| --- | --- | --- | --- |
| 400 | `bad_request` | no | Names the parameter and its limits; or the DQL compiler's message |
| 400 | `insecure_transport` | no | `read keys are used over https only — this key crossed the network in clear text: revoke it and make another` |
| 401 | `unauthorized` | no | `a valid read key is required` |
| 403 | `browser_request` | no | `read keys are for programs, not for pages in a browser` |
| 404 | `not_found` | no | `nothing to read at this address with this key`; for an issue: `no issue matches that reference` |
| 405 | `method_not_allowed` | no | `this surface only reads: use GET` |
| 409 | `ambiguous` | no | The message of `DitError::Ambiguous`: the candidates, all of this workspace |
| 414 | `uri_too_long` | no | `the address is longer than 4096 bytes` |
| 429 | `rate_limited` | yes | `too many requests — wait and try again` |
| 503 | `not_current` | yes | `the index is catching up with the latest commit — retry shortly`; `Retry-After: 2` |
| 503 | `busy` | yes | `the workspace is busy — retry shortly`; `Retry-After: 1` |
| 500 | `internal` | no | `the server could not answer — its operator can see why in the log` |

From a `DitError`: `Query` → 400 with its message; `NotFound`, `Missing` → 404; `Ambiguous` → 409 with its
message; `Busy` → 503 `busy`; `NotCurrent` → 503 `not_current`; `Refuse(m)` → 400, with `m` when it contains no
`/` and the sentence `the request was refused — check its parameters` when it does (a refusal that names a file
names a path on the server); everything else → 500 `internal`, logged at `error` with the key's id.

The `Host` check answers before the guard with its existing body (`security.rs:167-173`); that is the one answer
without `code`.

### 6.4 A read that describes HEAD

```rust
impl Granted {
    /// Run `read` on the workspace until it describes HEAD, or give up.
    async fn settled<T: Send + 'static>(
        &self,
        read: impl Fn(&Dit) -> Result<(T, IndexSnapshot), DitError> + Clone + Send + 'static,
    ) -> Result<(T, IndexSnapshot), ReadError>;
}
```

Up to `dit_core::CURRENT_ATTEMPTS` (3) times: `read_dit(&self.state, |dit| { dit.catch_up()?; read(dit) })`;
return when the snapshot's state is `Current`; otherwise release the lock, `tokio::time::sleep(200 ms)`, and try
again. After the last attempt the answer is 503 `not_current`.

This is the owner's decision for `dit ai page` ("stop with an error") carried to HTTP. It is a second loop beside
`Dit::issue_context_current` on purpose: that one sleeps while it holds the workspace, which is right for one
person's CLI and wrong on a server where people are saving in the same workspace. `catch_up` changes only the
index, which is derived; it is what the live-update watcher runs.

## 7. The endpoints

Base: `<public origin>/api/read/v1/w/<workspace>`. `v1` is the version of the addresses and of the error shape;
each answer also carries its own `schema` and `version`. Adding a field, a section or an endpoint does not change
`v1`. Removing one, or changing what one means, makes `v2` beside it.

Common to all five:

- `GET` only. The key in `Authorization: Bearer <key>`. No body.
- Unknown query parameters are a 400 (`#[serde(deny_unknown_fields)]`; take `Result<Query<P>, QueryRejection>` in
  the handler and answer with the reader's error shape).
- `<reference>` is percent-decoded by axum, then must be 1 to 64 bytes of `#`, letters and digits: a full id, a
  `short_ref`, or `#N` sent as `%23N`. It goes to `Dit::resolve` (`issues.rs:164`), so a shared number is a 409.
- 200 answers are `application/json`, compact, at most `MAX_READ_BYTES = 1_048_576` bytes, with
  `Cache-Control: no-store` and the other headers of `security_headers` (`security.rs:181`). No `ETag`, no
  `Last-Modified`, no CORS header, never a 3xx.
- Every 200 has `workspace.name`, the `index` block of ADR 0039 with `state: "current"`, and `remote` (7.6).
- Lists whose items hold authored text are filled through one helper, `answers::Capped`: it adds an item only
  while the running total of the items' compact JSON stays under the byte cap, and counts what it left out. The
  final length is still checked; above the cap the answer is 500 `internal`.

| Read | Parameters | Caps |
| --- | --- | --- |
| `context/<reference>` | `budget` (integer, default 3000) | 0 to 20000; the answer is at most 262144 bytes (ADR 0039) |
| `ready` | `actor` (required), `lane`, `until` | `actor`: 1 to 64 of `a-z 0-9 -`; `lane`, `until`: at most 80 characters |
| `issues` | `q` (DQL, default empty: every issue), `limit` (default 50), `offset` (default 0), `actor` | `q` at most 2000 bytes; `limit` 1 to 200; `offset` at most 100000 |
| `issues/<reference>/comments` | `limit` (default 20), `offset` (default 0) | `limit` 1 to 50; `offset` at most 100000; a body is cut at 32000 characters |
| `arrivals` | `since` (required), `actor` | `since`: 4 to 64 hex characters; each list at most 100 items; a comment body is cut at 2000 characters |

`actor` is an alias the answer is judged for (`pickable`, DQL `me`, "changes by others"). It gives no authority:
a key is not a person and cannot claim. A value outside the limits is a 400, never clamped.

### 7.1 `context/<reference>`

`dit.issue_context(&ContextRequest { reference, budget, workspace: Some(granted name), base_url: Some(origin),
now })`, through `settled`, then `to_json()`. Schema `dit.issue-context`, version 1: every field is specified in
`docs/plans/structured-issue-context.md`, section 5. The reader adds `remote` and changes nothing else.

### 7.2 `ready`

`dit.ready_list(&ReadyRequest { lane, until, actor, workspace: Some(granted name), now })`, through `settled`,
then `to_json()`. Schema `dit.ready`, version 1: `docs/plans/structured-issue-context.md`, section 9.3. This
endpoint is built after that change is merged (section 11, commit 9).

### 7.3 `issues`

`dit.observed(|_| dit.query_page(&q, actor, offset, limit))`.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `schema` | string | no | `"dit.issue-list"` |
| `version` | integer | no | `1` |
| `workspace.name`, `index`, `remote` | | | As in every answer |
| `query` | string | no | The DQL as received |
| `total` | integer | no | Every match, not this page |
| `offset`, `limit` | integer | no | As applied |
| `next_offset` | integer | yes | `offset` + the number of items, when more remain; else `null` |
| `items` | item[] | no | In the order the query gives |

Item:

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `locator` | object | no | `{"kind":"issue","id":…}` |
| `short_ref` | string | no | |
| `number` | integer | yes | |
| `title` | string | no | At most 240 characters |
| `title_truncated` | boolean | no | |
| `kind` | enum | no | `task`, `bug`, `story`, `spike`, `chore` |
| `status` | string | no | |
| `priority` | enum | yes | `p0` … `p4` |
| `lane` | string | yes | |
| `assignees` | string[] | no | At most 16 |
| `assignees_omitted` | integer | no | |
| `updated` | string | no | As authored |

### 7.4 `issues/<reference>/comments`

`dit.observed(|_| { let id = dit.resolve(&reference)?; … dit.comments(&id) })`. Order: `at`, then `id`, ascending
(`crates/dit-index/src/comments.rs:72-73`).

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `schema` | string | no | `"dit.comments"` |
| `version` | integer | no | `1` |
| `workspace.name`, `index`, `remote` | | | |
| `issue.locator`, `issue.short_ref`, `issue.number` | | | The issue the reference resolved to |
| `total` | integer | no | Comments on the issue |
| `offset`, `limit` | integer | no | |
| `next_offset` | integer | yes | Where the next page starts: set when the limit or the byte cap stopped the list |
| `items` | item[] | no | |

Item: `locator` (`{"kind":"comment","id":…,"issue":…}`), `author` (string), `at` (string, as authored),
`reply_to` (string, nullable: the comment's id), `body` (string), `body_truncated` (boolean).

### 7.5 `arrivals`

`dit.observed(|_| dit.arrivals(&since, actor))` (`arrivals.rs:125`). A reader gets its first `since` from the
`index.revision` of any other answer, and afterwards from this answer's `head`.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `schema` | string | no | `"dit.arrivals"` |
| `version` | integer | no | `1` |
| `workspace.name`, `index`, `remote` | | | |
| `since`, `head` | string | no | Commit ids |
| `commits` | integer | no | Commits in the range |
| `reset` | boolean | no | `since` is not in this history: nothing is listed; read again from the start |
| `truncated` | boolean | no | More than 200 commits: counted, not listed |
| `now_ready`, `finished`, `created`, `claims`, `changes` | object[] | no | |
| `docs`, `stale_digests`, `comments` | object[] | no | |
| `omitted` | object | no | For each list above, how many items the limit or the byte cap left out |

Lists are filled in the order of the table, so news about what can be started is never the part that is cut.

- A change (`finished`, `created`, `claims`, `changes`): `locator` (issue), `short_ref`, `number`, `title`
  (at most 240 characters), `field`, `old_value` and `new_value` (strings, nullable, at most 240 characters),
  `values_truncated` (boolean), `author`, `commit`.
- `now_ready`: `locator`, `short_ref`, `number`, `title`.
- `docs`: `locator` (`{"kind":"doc","path":…}`), `doc_kind`, `title`, `author`, `applies_to` (string[], at most
  16).
- `stale_digests`: `page` and `source` as `doc` locators.
- `comments`: `locator` (comment), `issue` (`locator`, `short_ref`, `number`, `title`), `author`, `body`,
  `body_truncated`.

### 7.6 `remote`, and what a follow-up command means to a remote reader

Follow-up commands in `context` and `ready` are left exactly as the CLI prints them, for example
`dit -W plan issue show 01J…`. They are true for anyone with a clone. A reader without one cannot run them, and
must not try against a local workspace that merely has the same name. So every answer says so and names what
it can use instead:

```json
"remote": {
  "base": "https://dit.example.com/api/read/v1/w/plan",
  "follow_ups": "need_clone",
  "reads": {
    "context": "/context/{id}?budget={tokens}",
    "ready": "/ready?actor={alias}",
    "issues": "/issues?q={dql}&limit={n}&offset={n}",
    "comments": "/issues/{id}/comments?limit={n}&offset={n}",
    "arrivals": "/arrivals?since={commit}"
  }
}
```

`base` is the gate's origin, the constant prefix and the granted workspace name. `reads` is constant text.
Nothing in `remote` comes from the workspace's content. A related issue, a decision page and a code hint are named
in an answer by locator; issues can be read with `context`, and pages and code have no remote read in version 1.

For one `ContextRequest`, the remote `context` answer equals `Dit::issue_context(…).to_json()` plus the `remote`
key. Compared with `dit -W <name> ai page <id> --format json` on a clone at the same commit, it differs in
`remote`, in `issue.permalink.url` (the server knows its public origin; a clone does not) and in the code
section, which follows the code map of each machine (ADR 0039).

## 8. Client use

The key goes into a file only its user can read, or into the environment of the program that uses it. It is
never an argument of a command, never part of an address, and never committed.

```bash
# Once: paste the key, press Enter, then Ctrl-D. The key is not in the shell's history or in any argument.
(umask 077; printf 'Authorization: Bearer %s\n' "$(cat)" > ~/.config/dit-plan.header)

# Each read: https only, no redirect followed, the header read from the file.
curl --fail-with-body --silent --proto '=https' --max-redirs 0 \
  -H @"$HOME/.config/dit-plan.header" \
  'https://dit.example.com/api/read/v1/w/plan/ready?actor=agent-1'
```

With the key in the environment (`DIT_READ_KEY`), curl reads its options from standard input, so the key is
still not an argument:

```bash
curl --fail-with-body --silent --proto '=https' --max-redirs 0 -K - <<EOF
header = "Authorization: Bearer $DIT_READ_KEY"
url = "https://dit.example.com/api/read/v1/w/plan/context/01JH0000000000000000000000?budget=3000"
EOF
```

Do not write `-H "Authorization: Bearer $DIT_READ_KEY"`: the shell puts the key into curl's arguments, where every
user of the machine can see it. Do not use `-L`. A client written in a language reads `DIT_READ_KEY` from its
environment, refuses any address that is not `https`, and turns redirect following off.

On 429 and 503 wait for `Retry-After` seconds and ask again. On 401 stop: the key is gone.

## 9. Logging

- Never logged: the key, any part of it, the `Authorization` header, the query string, an answer.
- Logged at `info`: one line for each request that carried a valid key (6.2, step 13).
- Logged at `warn`: `read key refused from <address>` for step 6, and
  `the read keys cannot be used: <the store's error>` when a file cannot be loaded.
- Logged at `error`: the cause of a 500, with the key's id.
- A wrapper `struct Offered(String)` holds the header's value in the guard; its `Debug` prints `Offered(…)`.
- `dit serve` must have its logging switched on for any of this to reach the journal; that fix is a separate
  change in progress. The reader does not depend on it.
- Caddy writes no access log unless told to. If one is switched on, leave `log_credentials` off.

## 10. Backup, restore and the runbook

Add `--exclude=var/lib/dit/config/dit/team/read-keys.json` and
`--exclude=var/lib/dit/config/dit/team/read-key-state.json` to the backup command (`docs/team-server.md:266-269`),
and both names to the sentence that explains the exclusions.

New section in `docs/team-server.md`, after "7. AI sessions and developers", and one line in its contents list:

````markdown
## 8. Read keys for programs that cannot clone

Most AI sessions should work as step 7 says: in their own clone. A read key is for a program that can make an
HTTPS request and cannot keep a clone. It reads; it never writes.

**A key reads only the workspaces you name in it**, until it expires (30 days unless you say otherwise, 90 at
most) or you revoke it. Whoever has the key can read those workspaces from anywhere.

Switch the reader on: add `--read-keys` to the `ExecStart` line of the unit, then `systemctl daemon-reload` and
`systemctl restart dit`.

Make a key, as the `dit` user. The key is printed once; this puts it straight into a file only root reads:

```bash
(umask 077; as_dit /usr/local/bin/dit read-key new pilot --workspace plan --days 30 > /root/pilot.key)
```

Give the file's content to the program's owner over a channel you would use for a password, then delete the file.
Never put a key in an issue, a chat, a repository or a command line.

```bash
as_dit /usr/local/bin/dit read-key list              # handle, name, workspaces, expiry, last use
as_dit /usr/local/bin/dit read-key revoke pilot      # stops at the next request
```

- **To replace a key**, make a second one, move the program to it, revoke the first.
- **If a key may have leaked**, revoke it first, then look at `journalctl -u dit | grep 'read key'` for what it
  read.
- **Removing a workspace in the page ends its grants.** If you remove one by hand on the server, revoke the keys
  that name it before you add another workspace under that name.
- **A restore brings no keys back.** Make new ones.
- **The program's side** is in `docs/plans/read-keys.md`, section 8: the key in a private file or the
  environment, `https` only, no redirects.

| The program gets | It means | Do |
| --- | --- | --- |
| 401 | No key, a wrong one, an expired or revoked one | `read-key list`; make a new key |
| 404 on every address | The key does not name that workspace, or the workspace is not there, or `--read-keys` is off | `read-key list`; check the unit |
| 429 | More than 120 requests a minute or 2 at once, or too many bad keys from that address | Wait for `Retry-After` |
| 503 | The index is catching up | Ask again after `Retry-After`; if it stays, look at Settings → Workspaces |
````

`packaging/systemd/dit.service`: one comment above `ExecStart`:
`# Add --read-keys only when a program must read without a clone (docs/team-server.md, step 8).`

## 11. Commits, in order

Every commit ends green on `just check`; sign off each (`git commit -s`). `dit-core` and the reader's guard are
test-first: write the listed tests, see them fail for the stated reason, then write the code. Fixtures are real:
a config folder and workspaces in a temporary directory, built like `fixture()` in
`crates/dit-server/tests/team.rs:22-63`. Each commit that changes who can read what adds its line to
`docs/risk-register.md`.

The reader fixture, `crates/dit-server/tests/reader.rs`: two workspaces, `acme` and `beta`, each with an issue
`#1`. Every title, body, comment and page of `beta` contains the word `BRAVO-ONLY`; `acme` uses `ALPHA-ONLY`.
`acme`'s issue `#1` has `blocked_by` set to the full id of `beta`'s issue `#1`, and `acme`'s `.dit/config.yaml`
links `beta`'s folder as a code root. Three people as in `team.rs`. The gate is opened with
`open_with(PUBLIC, &config, true)`. Keys are made with `ReadKeys::create`. A helper `read(app, uri, key)` sends a
`GET` with the `Host` and the bearer header and returns status, headers and the body as text.

### 1. Keep read keys as digests in a private file

`crates/dit-core/src/read_keys.rs` (`ReadKeys`, `ReadKey`, `has_key_shape`), `lib.rs`, `team.rs` visibility,
`doctor`. Tests first, in `crates/dit-core/tests/read_keys.rs`:

- `the_file_holds_no_key_and_only_its_owner_reads_it`: after `create`, the file's text does not contain the key or
  its 64 hex characters; its mode is 0600; after `chmod 644`, `load` fails.
- `a_key_is_checked_by_shape_then_by_digest`: the created key checks; one changed character, an upper-case copy,
  the 64 characters without the prefix, an empty string and a 10000-character string do not.
- `a_key_always_expires_within_ninety_days`: `days` 0 and 91 are refused; a key checks one second before
  `expires` and not at it.
- `a_revoked_key_is_gone_and_a_name_is_free_again`: by handle and by name; an unknown one is `Missing`.
- `names_workspaces_and_counts_are_checked`: a bad name, a taken name, no workspace, nine workspaces, a workspace
  name with a `/`, the thirty-third key.
- `a_file_that_cannot_be_understood_gives_no_keys`: not JSON, and `"version": 2`, both fail `load`.
- In `crates/dit-core/tests/team.rs`, extend `doctor_reports_team_files_with_the_wrong_permissions` (`:302`) with
  `read-keys.json`.

### 2. End a grant when its workspace is removed, and remember last use

`ReadKeyState`. Tests first, same file:

- `a_grant_ends_when_its_workspace_is_removed`: `allows` is true; after `workspace_removed` it is false for that
  key and true for a key created one second later; a second workspace of the key is unaffected.
- `a_key_reads_only_the_workspaces_it_names`: `allows` is false for a name not in the key, for a name that differs
  in case, and for a prefix of a granted name.
- `last_use_is_written_at_most_once_an_hour`: `touch` writes, then does not, then writes after 3601 seconds.
- `a_broken_state_file_is_an_error_not_an_empty_one`.

### 3. `dit read-key new`, `list` and `revoke`

`cli.rs`, `main.rs`, `commands/workspace.rs`. Tests in `crates/dit-cli/tests/cli.rs`, beside
`serve_reset_password_prints_a_link_the_running_server_accepts_and_exits` (`:1231`), each with its own `HOME` and
`XDG_CONFIG_HOME`:

- `read_key_new_prints_the_key_once_and_list_never_does`: standard output of `new` is exactly one line that
  `has_key_shape` accepts; standard error does not contain it; `list` shows the handle and name and no 64-hex run.
- `read_key_new_refuses_a_workspace_this_server_does_not_have`.
- `read_key_revoke_removes_it_by_name_and_by_handle`.

### 4. Keep each opened workspace's state beside its router

`hub.rs` only: `Opened`, `Hub::opened`. A refactor with no change in behaviour; the existing
`crates/dit-server/tests/hub.rs` and `team.rs` pass untouched.

### 5. The reader: a guard, and the context page behind it

`reader/mod.rs`, `team.rs` (`open_with`, visibility), `hub.rs` (`hub_app` merge), `routes/mod.rs`
(`read_dit`), `dit-core` (`observed`, `not_current` public), `docs/risk-register.md`. Tests first, in
`crates/dit-server/tests/reader.rs`; each fails at first because the route does not exist (401 `sign_in` from the
browser guard):

- `without_the_switch_there_is_no_reader`: with `open(…)`, a valid key on a reader address gets the browser
  guard's 401 with `sign_in: true`; with an admin's cookie it gets 404.
- `missing_unknown_expired_and_revoked_keys_get_one_answer`: no header; `Basic`; `Bearer` and junk; a well-formed
  unknown key; an expired key; a revoked key; two `Authorization` headers; the key in `?key=` and in a cookie.
  All 401 with byte-equal bodies and `WWW-Authenticate: Bearer`.
- `a_revoked_key_stops_at_its_next_request`: 200, then `revoke` through the store, then 401, with no restart.
- `a_key_reads_only_the_workspaces_it_names`: a key for `acme` reads `acme`'s context of `%231` (200, title
  contains `ALPHA-ONLY`); the same address under `/w/beta/` is 404.
- `a_workspace_that_is_not_granted_looks_like_one_that_is_not_there`: `/w/beta/…` and `/w/nosuch/…` give the same
  status, body and headers (apart from `date`); so do `/w/Beta/…`, `/w/%62eta/…` and `/w/beta%2f..%2facme/…`.
- `nothing_of_another_workspace_is_in_any_answer`: for every reader address of `acme` with a valid key (this
  commit: `context`; extended in commits 7 to 9), the body contains neither `BRAVO-ONLY` nor `beta` nor the
  temporary directory's path. The blocker that is `beta`'s issue is listed with `state: "missing"` and no title.
- `a_linked_checkout_is_not_read_for_a_key`: `acme`'s code root that links `beta` is `confined` in
  `sections.code.roots`; no path of `beta` appears.
- `a_key_opens_nothing_on_the_browser_surface`: a valid key as bearer, with no cookie, on `GET /w/acme/api/issues`,
  `GET /api/workspaces`, `GET /api/people`, `GET /api/invites`, `GET /api/server/key`, `GET /api/auth/me`,
  `POST /w/acme/api/issues` (with the public `Origin`), `PUT /w/acme/api/settings`,
  `POST /w/acme/api/morse/send`, `GET /w/acme/api/events` with upgrade headers, `GET /api/read-keys`: 401 or 403
  each, never 2xx, and no commit is made in `acme`.
- `a_session_opens_nothing_on_the_reader`: the cookie of a viewer, a member and an admin, without a key: 401. An
  admin's cookie beside a key for `acme`, asking for `beta`: 404.
- `a_request_from_a_web_page_is_refused`: a valid key with `Origin: https://dit.example.com`, with
  `Origin: https://evil.example`, with `Sec-Fetch-Site: same-origin`: 403 `browser_request`. No answer in the
  whole file has a header starting with `access-control-`.
- `the_reader_answers_only_at_the_public_host`: `Host: 127.0.0.1:7700`, `Host: localhost`, no `Host`: 403.
- `a_request_that_arrived_as_http_is_refused`: `X-Forwarded-Proto: http` with a valid key: 400
  `insecure_transport`, and the key's last use is not recorded; `https` and no header: 200.
- `only_get_is_answered`: `HEAD`, `OPTIONS`, `POST`, `PUT`, `PATCH`, `DELETE` with a valid key: 405 with
  `Allow: GET` and an empty or JSON body; without a key: 401.
- `an_unknown_reader_address_is_not_found`: `/api/read/v1/w/acme/docs`, `/api/read/v2/w/acme/ready`,
  `/api/read/v1/w/acme/context/%231/` (a trailing slash), `/api/read/v1/w/acme`: 404 `not_found` with a key, 401
  without.
- `no_reader_answer_is_a_redirect`: no status in the file's calls is 3xx (assert inside the `read` helper).
- `the_remote_context_page_is_the_local_one_plus_remote`: the body without `remote` equals
  `dit.issue_context(&same request).unwrap().to_json()` on a second handle of the same folder, and
  `index.state` is `current`; `remote.base` is `https://dit.example.com/api/read/v1/w/acme`.
- `the_remote_object_is_built_from_the_address_alone`: an issue whose title is `"base":"https://evil.example"`
  changes nothing in `remote`.
- `an_index_that_cannot_reach_head_is_a_retryable_503`: start a rebase that stops on a conflict in `acme`'s folder
  (as `crates/dit-core/tests/core/page.rs:425` does): 503 `not_current`, `Retry-After: 2`, `retryable: true`.
- `strange_parameters_are_refused_before_the_workspace_is_read`: `budget=20001`, `budget=-1`, `budget=x`, an
  unknown parameter, a reference of 65 characters, a reference `..%2f..`: 400 or 404, never 500.
- `no_answer_and_no_log_line_holds_a_key`: with a subscriber that writes to a buffer
  (`tracing_subscriber::fmt().with_writer(…)`, set for the test's thread; `#[tokio::test(flavor =
  "current_thread")]`), run one good request, one with an unknown key and one with a key in the query string.
  Neither the buffer nor any body contains either key's 64 characters, `Bearer`, or the query string. The buffer
  contains the good key's handle and name.
- In `crates/dit-server/src/reader/mod.rs` unit tests: `Offered` and `Granted` print no secret under `{:?}`.

### 6. Hold a key and an address to their limits

`reader/mod.rs`. Tests first:

- `a_bad_key_says_nothing_and_too_many_are_held_back`: the 51st refused key from one `X-Forwarded-For` address
  is 429 with `Retry-After`, and so is a valid key from that address; another address is not held; a person's
  sign-in from the held address still works.
- `a_key_is_held_to_its_limits`: the 121st request in one minute is 429; another key is not affected. (The
  minute comes from a clock the reader's state can be given in tests.)
- `an_address_over_4096_bytes_is_refused`: 414 before the key is looked at (no failure is counted).

### 7. End a workspace's grants when an admin removes it

`hub.rs:570`. Test first:

- `a_key_made_before_a_workspace_was_removed_does_not_read_its_successor`: a key for `acme` reads it; an admin
  deletes `acme` in the page and creates `acme` again; the old key gets 404; a key made afterwards reads it.

### 8. Read issues, comments and arrivals with a key

`reader/answers.rs`. Tests first:

- `issues_are_listed_by_dql_in_pages`: `q=status:todo` (whatever the fixture's DQL for it is), `limit=1`: one
  item, `total` 2, `next_offset` 1; a DQL error is 400 with the compiler's message; `limit=201` is 400.
- `comments_are_read_oldest_first_in_pages`: order, `total`, `next_offset`; an ambiguous `%231` (two issues
  sharing the number) is 409; an unknown reference is 404.
- `arrivals_since_a_commit_name_what_changed`: `since` = the `index.revision` of an earlier answer; a comment
  made in between is listed; `since=HEAD~1`, `since=--all` and `since=zz` are 400; an unknown commit id answers
  `reset: true`.
- `every_answer_stays_under_the_byte_cap`: an issue with 60 comments of 30000 characters each: every page is
  under 1048576 bytes, `next_offset` walks all 60, and bodies over 32000 characters are marked.
- Extend `nothing_of_another_workspace_is_in_any_answer` and `a_workspace_that_is_not_granted_looks_like_one_that_is_not_there`
  to these three addresses. `beta` gets a comment and a page made after `acme`'s `since`, so the arrivals check
  means something.

### 9. Read what can be picked with a key

After `dit ready --format json` is merged. `reader/mod.rs`. Tests first:

- `ready_is_the_local_list_plus_remote`: equal to `dit.ready_list(&same request).to_json()` plus `remote`.
- `ready_needs_an_actor_and_gives_it_no_authority`: no `actor` is 400; `actor=Farid` is 400; with `actor=farid`
  nothing is claimed (no commit).
- Extend the two cross-workspace tests to `ready`.

### 10. Switch the reader on with `dit serve --read-keys`, and pin that it only reads

`cli.rs`, `main.rs`, `commands/workspace.rs`, `tests/invariants.rs`, `packaging/systemd/dit.service`. Tests:

- `tests/invariants.rs`: `the_reader_only_reads`: the text of `crates/dit-server/src/reader/*.rs` outside
  `#[cfg(test)]` contains none of `transaction(`, `write_dit(`, `announce(`, `morse`, `router_for(`, `.claim(`,
  `.sync(`, `Registry`, `std::fs`, `Command::new`.
- `crates/dit-cli/tests/cli.rs`: `serve_reads_keys_only_when_asked`: start `dit serve` on `http://localhost` with
  and without the flag, as the reset-password test starts it; a key made with `dit read-key new` reads a context
  page in the first and gets 401 `sign_in` in the second.

### 11. Document read keys

`docs/team-server.md` (section 10 of this plan), `README.md:108` (the `dit serve` row gains `--read-keys`; a new
row for `dit read-key`), `docs/module-map.md:26` (a row: read keys → `dit-core/src/read_keys.rs`,
`dit-server/src/reader/`), `DESIGN.md` §17.4 (one row: "A program's key on a team server" → ADR 0042),
`docs/adr/README.md` (the row for 0042 under "Delivery, installing and the UI"),
`changelogs/unreleased/read-keys.md`, and ADR 0042's status to `accepted`.

### Acceptance, mapped

The acceptance paragraph of task D in `docs/plans/agent-context-and-vps.md`:

| It asks for | Test |
| --- | --- |
| Workspaces A and B with overlapping numbers; a grant to A reads only A | `a_key_reads_only_the_workspaces_it_names` |
| No B issue, document, arrivals, link metadata or workspace listing | `nothing_of_another_workspace_is_in_any_answer`, `a_workspace_that_is_not_granted_looks_like_one_that_is_not_there`, `a_linked_checkout_is_not_read_for_a_key` |
| Missing, expired and revoked credentials | `missing_unknown_expired_and_revoked_keys_get_one_answer`, `a_revoked_key_stops_at_its_next_request` |
| Role isolation | `a_session_opens_nothing_on_the_reader`, `a_key_opens_nothing_on_the_browser_surface` |
| Bad Host | `the_reader_answers_only_at_the_public_host` |
| Incorrect transport | `a_request_that_arrived_as_http_is_refused` (see section 12) |
| Unsupported routes and methods | `an_unknown_reader_address_is_not_found`, `only_get_is_answered` |
| No secret text in a response or a log | `no_answer_and_no_log_line_holds_a_key`, `read_key_new_prints_the_key_once_and_list_never_does` |
| No new path to network actions or linked machine data | `the_reader_only_reads`, `a_linked_checkout_is_not_read_for_a_key`, the Morse line of `a_key_opens_nothing_on_the_browser_surface` |
| Local and remote projection compared at one revision | `the_remote_context_page_is_the_local_one_plus_remote`, `ready_is_the_local_list_plus_remote` |
| Repeated on staging through the proxy | Not a test: a checklist to run and record in `docs/team-server-verification.md` (section 14) |

## 12. Where the improvement review and the source disagree

The review is `docs/plans/agent-context-and-vps.md`, task D.

| The review says | The source shows, and what this plan does |
| --- | --- |
| Test "incorrect transport" | DIT listens on loopback behind a proxy and never sees TLS (ADR 0037 §1). The only signal is `X-Forwarded-Proto`. The plan refuses `http` there and says in the runbook that the proxy's redirect is the real guard |
| "Require authority for the workspace in the route and each referenced resource" | Nothing in DIT resolves a reference across workspaces: an id is looked up in one index. The check on "each referenced resource" is therefore structural: a handler holds one confined workspace. The tests prove the answer holds nothing of another one |
| "Explicit workspace grant and read scopes" | One scope. Five reads of one workspace do not need more; the file has a version so scopes can be added |
| "Existing issue, relation and arrivals endpoints are useful browser-backed reads" | They return the browser's own shapes, which change with the page. The reader has its own shapes; `related` is not in version 1 |
| "Compare the local and remote context projection for the same indexed revision" | Equal only for the same request. Against a clone's CLI output the remote one differs in `remote`, in `permalink.url`, and in the code section (7.6) |
| "Expose a minimal health or readiness signal only if needed by the runbook" | Not needed: the runbook checks the service with systemd and a read with a key |
| D depends on "A's versioned projection" | The context page is merged; `dit ready --format json` is not. The `ready` endpoint is commit 9 and waits for it |
| "Keep credentials off generic proxy/cache paths" | Every answer is `no-store` already (`security.rs:202`); the key is only ever in a header |
| "Consider a remote CLI transport next… a thin MCP facade" | Out of this version, by decision |
| Files named `dit-core/src/page.rs` | The context page is now `crates/dit-core/src/page/` (`mod.rs`, `render.rs`, `decisions.rs`, `code.rs`) |
| — | A path without `/api/` passes the browser guard with no session (`team.rs:188`). The reader's addresses contain `/api/`, so a build that forgot to merge the reader would fail closed |
| — | ADR 0037 says the guard picks one credential for each process. ADR 0042 changes that sentence |

If axum's route table refuses `/api/read/{*rest}` beside `/api/{*rest}`, or `merge` refuses two routers with their
own layers: keep the two routers apart and put one function in front of both, in `hub_app`, that sends a path
starting with `/api/read/` to the reader's router and everything else to today's router with
`tower::ServiceExt::oneshot`, as `forward` does (`hub.rs:627-648`). The guard and the tests do not change.

## 13. Questions for the owner

Each has a recommendation, and the plan proceeds on it.

1. **Build it now, or after the pilot?** The pilot's agents do work: they claim and comment, and that needs a
   clone whatever we build here. A read key only helps a program that reads and cannot clone. Recommended: accept
   the design now, and build it when the pilot names such a program. It is about eleven commits and a second way
   into an internet-facing server.
2. **Who may make a key?** Only the person with a terminal on the server (recommended), or also an admin in the
   page. In the page it is easier to use, but someone who steals an admin's session for an hour could leave
   themselves a key for 90 days, and admins who are not the operator would see and manage keys. With the
   recommendation, admins cannot see keys at all in this version.
3. **How long may a key live?** 30 days by default and 90 at most (recommended), so a forgotten key ends by
   itself. A longer limit means fewer renewals and a longer time a leaked key keeps reading.

## 14. What is not verified

- Nothing here was built or run against new code. This is a design.
- That axum 0.8.9 with matchit 0.8.4 accepts `/api/read/{*rest}` beside `/api/{*rest}` in one merged router, and
  that merging keeps each router's own layers. Read from how the hub already mixes `/api/workspaces/{name}` with
  `/api/{*rest}` (`hub.rs:177-196`), not run. Section 12 has the fallback.
- That Caddy sets `X-Forwarded-Proto` on every proxied request and writes no access log, and no `Authorization`
  value, unless configured to. From its documentation as remembered, not run here. Check on staging.
- The names `ReadyRequest`, `ready_list` and `ReadyList::to_json` come from
  `docs/plans/structured-issue-context.md` section 9.3; the change that adds them is not merged.
- How long a reader's request holds a workspace's lock on a large workspace (a context page reads up to 128
  committed pages through git). The limits bound the count, not the duration. Measure on a workspace of 1,320 issues.
- That every `DitError::Refuse` a read function can return is safe to show when it has no `/` in it. The rule is
  a filter, not a proof.
- The staging run through the reverse proxy that the acceptance asks for. To run and record: the `curl` example of
  section 8 against the real name; the same with `http://` (refused by the client, and by the proxy with a
  redirect that is not followed); a key for one workspace against another; `journalctl -u dit | grep 'read key'`
  and the proxy's log searched for the key's 64 characters.
- The curl behaviours in the ADR's Verification section were run with curl 8.7.1 on macOS only.
