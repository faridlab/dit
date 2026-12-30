# Plan: a codebase many contributors can maintain

**Status:** accepted 2026-10-04 · **Owner:** @faridlab

DIT's architecture rules are sound; what needs work is the code that grew past them in nine large
files, and the rules that are written down but not enforced. This plan splits the work into six
workstreams over four phases. Nothing in it changes behaviour: every step is a pull request that
moves code and can be reviewed on its own.

## Summary of decisions

| | Decision |
| --- | --- |
| **Kept** | The crate layering (pure → adapters → facade → delivery) guarded by `tests/architecture.rs`; the eleven invariants; "a trait only with ≥ 2 implementors"; real fixtures instead of mocks; test-first in the core crates |
| **Changed** | Files over ~1,500 lines are split by bounded context; duplicated helpers are merged; the 5,930-line test file is split by context; rules that are only written down become lints or tests |
| **Added** | `CONTRIBUTING.md`, `AGENTS.md`, CODEOWNERS, PR and issue templates, a module map for newcomers, an ADR index |
| **Untouched** | DIT's file format, the public `Dit` API, the server's wire API, any behaviour — this is a structural refactor only |

Success means a new contributor finds where a change belongs within a minute from the module map,
and no production file exceeds ~1,000 lines unless it is genuinely one concept.

### Contribution policy (decided 2026-10-04)

| Question | Decision |
| --- | --- |
| Language of code, docs, issues and pull requests | English |
| How contributors agree to the licence | Developer Certificate of Origin: every commit carries `Signed-off-by` (`git commit -s`), checked in CI |
| Minimum supported Rust version | 1.89 since 2026-12-29 (`File::try_lock` for the write lock); raised only when an important dependency needs it, recorded in `DESIGN.md` §9, reviewed at each release |
| Code owners | @faridlab for every area for now; `CODEOWNERS` is already split by area so maintainers can be added per area |
| Phase order | As below: documentation first |

## Where we are

Nine files carry most of the cognitive load. They grew because features were added to files that
already existed, not because the design is wrong. Measured on 2026-10-04 (lines include inline tests).

| File | Lines | Problem for a contributor | Target |
| --- | --- | --- | --- |
| `crates/dit-core/tests/core.rs` | 5,930 | One test file for every context; hard to find the relevant test | One file per context + `tests/common/` |
| `crates/dit-index/src/lib.rs` | 4,309 | `Index` with 90 public functions for every table | A module per table family |
| `crates/dit-core/src/lib.rs` | 3,133 | The `Dit` facade (52 public functions) + `Transaction` (13) + init, doctor, sync | A module per bounded context |
| `crates/dit-cli/src/main.rs` | 2,910 | 71 subcommands in one file | `commands/<area>.rs` |
| `crates/dit-server/src/dto.rs` | 2,637 | 95 DTOs in one file | `dto/<area>.rs` |
| `crates/dit-core/src/morse.rs` | 2,329 | Morse plan, run, edit and import mixed together | `morse/` with submodules |
| `crates/dit-server/src/routes.rs` | 1,828 | 59 handlers in one file | `routes/<area>.rs` |
| `apps/web/src/views/FlowView.tsx` | 1,452 | One component for the diagram, its panels and interaction | One component per part |
| `apps/web/src/views/morse/RequestTab.tsx` | 1,368 | Request editor, body and response in one file | One component per tab |

Also measured: a slug helper exists in **9 places** (5 in Rust, 4 in TypeScript), a YAML quoting
writer in **3**, a poisoned-mutex rescue in **6 files**, and `styles.css` is one 1,792-line file. In
`dit-core`, 13 of 149 public functions have no doc comment.

## Target architecture

The layers stay four and dependencies still point one way; only the facade layer's insides change,
split by bounded context.

```
Delivery   dit-cli · dit-server · dit-tray · dit-wasm        (frameworks and drivers)
              │ calls only dit-core
Facade     dit-core: Issues · Docs · Releases · Flow · Morse  (use cases)
                     Code map · Workspaces · Coordination · Maintenance
              │ uses
Adapters   dit-store · dit-index · dit-vcs · dit-code · dit-morse · dit-ai   (interface adapters)
              │ built on
Domain     dit-model · dit-parse · dit-query — pure, no I/O, compiles to wasm32   (entities)
```

`tests/architecture.rs` already rejects a dependency pointing the wrong way. The one deliberate
exception is `dit-wasm`, which uses the domain crates directly for the editor's Markdown bridge.

## SOLID, DDD and clean code, the DIT way

The principles are already written in `ARCHITECTURE.md` §3–§5. This plan applies them where the code
does not yet follow them; it does not replace them with the textbook version.

| Principle | Its form in DIT | What this plan changes |
| --- | --- | --- |
| **SRP** | One crate, one reason to change | Taken down to modules: one file, one bounded context |
| **OCP** | `enum` + exhaustive `match`; a trait only for implementors outside the crate | Unchanged |
| **ISP** | Small traits per capability (`Completion`, `Embedding`) | `Dit` stays one type, but its methods are spread over one `impl` block per context so each reads on its own |
| **DIP** | Depend on concrete types; a trait only with ≥ 2 implementors | Unchanged — no trait is added "so it can be mocked" |
| **Value object** | A newtype with a validating constructor | One `Slug` in `dit-model` replaces the nine slug helpers |
| **Aggregate** | The issue folder; one `Transaction` = one commit | Unchanged |
| **Ubiquitous language** | The glossary in `DESIGN.md` Appendix D | Enforced by a forbidden-synonyms test |
| **Clean code** | Short functions, glossary names, errors that name the way out | `cognitive_complexity` lint, doc comments required in `dit-core` |

**Bounded contexts** that the module split follows: Issues (with comments and field_events), Docs
(pages, templates, attachments), Releases, Flow, Morse, Code map, Workspaces (registry and hub),
Coordination (sync, claim, lanes), and Maintenance (init, doctor, reindex, migrate).

## Workstreams

Every step moves code without changing behaviour; each pull request passes `just check` without
changing any test except its location.

**W1 — `dit-core`: the facade by bounded context.** `lib.rs` keeps the `Dit` and `Transaction` types,
errors and re-exports. Each context moves to its own file as `impl Dit { … }`: `issues.rs`,
`docs.rs`, `releases.rs`, `coordination.rs` (sync, claim, lanes), `maintenance.rs` (init, doctor,
reindex, catch_up, migrate). `morse.rs` (2,329 lines) becomes a `morse/` folder with `plan.rs`,
`run.rs`, `edit.rs` and `import.rs`. Not one public signature changes.

**W2 — `dit-index`: a module per table family.** `schema.rs` (DDL and the index version), then
`issues.rs`, `events.rs`, `comments.rs`, `docs.rs`, `morse.rs`, `code.rs`, `flows.rs` and `state.rs`
(watermarks and unreadable files), each an `impl Index`.

**W3 — Delivery: CLI and server.**

1. `dit-cli/src/main.rs` → `cli.rs` (the clap definitions) + `commands/<area>.rs` (one function per
   subcommand) + `output.rs` (printing). `main.rs` only parses and dispatches.
2. `dit-server/src/routes.rs` → `routes/<area>.rs`, one `fn router()` per area merged in `app()`;
   `dto.rs` → `dto/<area>.rs`.
3. Mapping errors to HTTP status stays in one place (`error.rs`).

**W4 — Web.**

1. Split `FlowView`, `RequestTab`, `issue/parts.tsx` and `DocsPane` along the parts that hold their
   own state.
2. `styles.css` → one file per area (`shell.css`, `docs.css`, `morse.css`, …) imported from one index.
3. Only `lib/api.ts` calls `fetch` (`deleteIssueRequest` in `parts.tsx` moves there); components use
   the hooks in `lib/queries.ts`, not `api` directly.

*Done in phase 3 (W3, W4):* the CLI is `cli.rs` + `commands/<context>.rs` + `output.rs`, and the
dispatcher no longer needs a complexity allowance; the server's routes and DTOs are one file per
area, with errors mapped in `error.rs`; `styles.css` lists `styles/<area>.css` in cascade order
(the built stylesheet is byte-identical); FlowView, RequestTab, the issue pieces and the Docs
explorer are split into folders beside them. `fetch` lives only in `lib/api.ts`, held by a test.
Screens read server data through `lib/queries.ts`; the calls that still go to `lib/api.ts`
directly are one-off actions — an image upload from the editor's paste handler, the system folder
dialog, a preview on click — where a query's retries and caching would be wrong.

**W5 — Shared helpers.** One `Slug` newtype in `dit-model` for workspace names, page names and spec
ids; one YAML scalar writer (`dit_parse::serialize_scalar`) used by the registry and
`morse.local.yaml`; one mutex helper. On the web side, one `slugify` in `lib/`, tested against the
same cases as the Rust one.

*Done in phase 1:* `dit_model::slugify(text, max)` is the one rule behind issue folders, doc pages,
workspace names and imported scenario names, each caller keeping its own bound and fallback; the web
app's copy lives in `lib/slug.ts`, tested against the same cases. The poisoned-mutex rescue needed
no helper: every site now uses the standard `lock().unwrap_or_else(PoisonError::into_inner)`. The
YAML writers are not duplicates of one rule — the investigation found that
`serialize_scalar` escapes the way Rust prints strings while `parse_yaml` undoes no escapes, so a
quoted title holding `"` or `\` read back changed. That is fixed: such values are now written
single-quoted, the one form the readers undo exactly, and every other value keeps its bytes. With
the writer faithful, the registry and `morse.local.yaml` writers can now be folded into it.

**W6 — Tests.** `core.rs` is split along W1 (`tests/issues.rs`, `tests/docs.rs`, …); shared fixtures
(`workspace()`, `draft()`) move to `tests/common/mod.rs`. A new test goes in its context's file.

*Done in phase 2 (W1, W2, W6), with the public `Dit` and `Index` APIs unchanged — every `pub fn`
signature, type and field compared before and after each move:*

- `dit-core/src/lib.rs` went from 3,141 lines to the two types, opening a workspace and the shared
  write pipeline; `issues.rs`, `docs.rs`, `releases.rs`, `activity.rs`, `coordination.rs` (the
  former `workflow.rs`, now with claims, readiness, workflow init and sync) and `maintenance.rs` hold
  the rest. `morse.rs` became `morse/` with `plan.rs`, `run.rs`, `edit.rs`, `env.rs` and
  `import.rs` beside the read side in `mod.rs`.
- `dit-index/src/lib.rs` went from 4,309 lines to the connection and the shared row encodings;
  `schema.rs`, `issues.rs`, `comments.rs`, `releases.rs`, `events.rs`, `flows.rs`, `morse.rs`,
  `code.rs` and `state.rs` hold the rest, and the tests moved to `tests.rs`. The table families
  are these rather than the `docs.rs` first listed: the index has no table for doc pages, which are
  read from the tree (ADR 0010), while releases have one.
- `core.rs` became one test binary, `tests/core/`, with a file per context mirroring `dit-core/src`
  (and `morse/` mirroring Morse). One binary rather than a file per context under `tests/`: each
  file there would be its own binary linking all of `dit-core`, and the shared fixtures would need a
  `common` module copied into each. The fixtures every context uses live in `main.rs`.

## Rules written down but not enforced

Ten statements in `ARCHITECTURE.md`, `CLAUDE.md` and `DESIGN.md` did not match the code. A newcomer trusts the
documents, so each one is either enforced or corrected.

| Written rule | Reality on 2026-10-04 | Action |
| --- | --- | --- |
| `clippy::cognitive_complexity = warn` (§5.4) | Not in the `Cargo.toml` lints | Done (phase 1): in the workspace lints; four functions split. The CLI dispatcher's allowance went with W3, when every command moved into its own function |
| `test_forbidden_synonyms` guards the glossary (§5.3) | The test does not exist | Done (phase 1): `forbidden_synonyms_never_ship` in `tests/conventions.rs`; it found "ticket" in three issue templates |
| Public `dit-core` functions carry a doc comment (§5.4) | 13 of 149 do not | Done (phase 1): all documented, held by `every_public_function_in_dit_core_is_documented`. Not `missing_docs`: it also fires on the ~900 `dit-model` items `dit-core` re-exports |
| Binaries use `anyhow` (§5.2) | `dit-cli` uses `DitError`, not `anyhow` | Correct the document — the current choice is better (an exit code per kind of error) |
| "Ten non-negotiable invariants" (§1); `CLAUDE.md`: "Check invariants 1–10" | There are eleven (I11, Morse egress) | Say eleven in both files |
| "No separate DTO layer" (§3.3) | `dit-server/src/dto.rs` holds 95 wire DTOs for `ts-rs` | Correct the document: DTOs exist at the wire boundary only, for the generated TypeScript types |
| `DESIGN.md` §6: `dit doctor` checks the minimum git version | No such check exists in the code | Done (phase 1): `dit doctor` reports `git-version`, an error below 2.28 — the release that added `git init --initial-branch` |
| The web app is tested (vitest, 439 tests) | CI never ran those tests | `just web-test`, run in CI (phase 0) |
| I9 is guarded by "grep SQL + a backward-clock fixture" | Only the grep exists | Done (phase 1): `i9_history_follows_commits_when_clocks_run_backward`, shown to fail when history is ordered by `ts` |
| The invariant tests are named `test_*` in `ARCHITECTURE.md` | They are named `i1_…` to `i11_…`; I11 was missing from the map | Corrected (phase 0) |

## Contributor readiness and documentation for AI

The guide the binary generates (`dit ai spec`) is current. What lagged behind were the repository's
own documents.

| Document | State on 2026-10-04 | Action |
| --- | --- | --- |
| `dit ai spec` (from the binary) | Current: workspaces, Morse, code map, document templates | — |
| `CLAUDE.md` | Crate diagram without dit-morse, dit-code, dit-tray; "invariants 1–10" | Update the diagram and the count |
| `ARCHITECTURE.md` | No dit-code, no dit-tray | Update §2 |
| `README.md` | Command table without `dit workspace`, `dit docs new`, Morse | Update the table |
| `CONTRIBUTING.md` | Missing | New: setup, `just check`, pull request flow, commit rules, where tests go |
| `AGENTS.md` | Missing | New: points agents at `CLAUDE.md` |
| CODEOWNERS, PR and issue templates | Missing | New: owners per area; a pull request names the invariants it touches |
| Module map | Missing | New: `docs/module-map.md` — "a change to X lives in Y" |
| ADR index | Missing | New: `docs/adr/README.md`, the decisions by topic |

This repository is not a DIT workspace (its `.dit/` holds only the code map index), so it needs no
`docs/dit-for-agents.md`: agents working on DIT's own code follow `CLAUDE.md`. Workspaces that use DIT
refresh their agent guide with `dit ai init`; the pilot workspace's was still written by DIT 0.8.0.

Once phase 0 lands, 10–15 small, mechanical tasks from W5 and W6 are marked as good first issues.

## Phases

Documentation goes first because it is the cheapest and opens the door to contributors at once. The
core is split only after its rules are enforced, so the new files are born tidy.

| Phase | Work | Gate (checked by a machine, not a date) |
| --- | --- | --- |
| 0 · Documentation | CONTRIBUTING, AGENTS, CODEOWNERS, templates, README, CLAUDE.md, ARCHITECTURE.md, module map, ADR index | A contributor can set up and run `just check` from `CONTRIBUTING.md` alone |
| 1 · Rules and helpers | Lints and rule tests; `Slug`, one YAML writer, one mutex helper (W5) | `just check` green with the new lints |
| 2 · Split the core | `dit-core` by context, `dit-index` by table, tests by context (W1, W2, W6) | The public `Dit` API is unchanged |
| 3 · Delivery and web | CLI, routes, DTOs (W3); large views, CSS, fetch only in `api.ts` (W4) | The wire API and the generated TypeScript types are unchanged |

No durations are set: they depend on who does the work. Each workstream is a series of small pull
requests that only move code, so phases 2 and 3 can run in parallel with several contributors.

## Deliberately not done

This refactor adds no new layer; each item below was rejected in `ARCHITECTURE.md` §3.3 and §4.5 for
reasons that still hold.

- **`trait Repository<T>` or a trait per adapter** — it disguises the asymmetry of reading through the
  index and writing through git.
- **A dependency-injection container** — concrete types are enough, and tests use real fixtures.
- **An event bus** — git is already the event log; react through `Dit::subscribe()`.
- **Rewriting a crate** — every step moves code; none replaces its design.
- **A hard file-length limit** — ~1,000 lines is a signal to look, not a CI gate.
