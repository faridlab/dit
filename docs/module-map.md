# Module map

Where a change belongs. Find the row for what you are changing; the files it names are where to start
reading. The layering behind this map is in [`ARCHITECTURE.md`](../ARCHITECTURE.md) §2: delivery calls
only `dit-core`, `dit-core` coordinates the adapters, and the adapters build on the pure core.

Some of these files are large today; the [refactor plan](plans/contributor-ready-codebase.md) splits
them by bounded context. Update this map in the same pull request that moves a file.

## By what you are changing

| You are changing… | Start in | Then |
| --- | --- | --- |
| A field of an issue, its file format, its validation | `crates/dit-model/src/issue.rs` | `dit-parse/src/issue.rs` (read and write), `dit-index/src/schema.rs` and `issues.rs` (columns), the I5 and I8 tests |
| How Markdown is formatted (`dit fmt`) | `crates/dit-parse/src/fmt.rs` | `dit-parse/src/prosemirror.rs` — the editor must produce the same bytes |
| Frontmatter reading and surgical edits | `crates/dit-parse/src/frontmatter.rs` | `dit-parse/src/quote.rs`, `dit-parse/src/yaml.rs` |
| The DQL query language | `crates/dit-query/src/` (lexer → parser → `compile.rs`) | `apps/web/src/lib/dql.ts` for the browser's helpers |
| How a write reaches disk (`Transaction`) | `crates/dit-store/src/store.rs` | `dit-store/src/atomic.rs` (the only place that writes files), `dit-core/src/lib.rs` (`commit_and_absorb`) |
| Anything that runs git | `crates/dit-vcs/src/git.rs` | Nothing outside `dit-vcs` may run git (I3) |
| What a save commits, and when a file is too old to save over | `crates/dit-vcs/src/save.rs` | `dit-core/src/lib.rs` (`Transaction::commit`, `write_and_commit`), `dit-core/src/unfinished.rs` (finishing a save that was killed), `dit-core/tests/core/saves.rs` |
| The merge driver | `crates/dit-vcs/src/merge_driver.rs` | The I6 test in `tests/invariants.rs` — read it first |
| Sync (fetch, rebase, push) | `crates/dit-vcs/src/sync.rs` | `dit-core/src/coordination.rs` (`Dit::sync`) |
| History (`field_events`) | `crates/dit-vcs/src/history.rs` | `dit-index/src/events.rs` (the table, ordered by `seq` — I9) |
| What the index stores or how it catches up | `crates/dit-index/src/` — `schema.rs` for the tables, then one file per table family | `dit-core/src/maintenance.rs` (`reindex`, `catch_up`) |
| A new operation on a workspace | The context's file in `crates/dit-core/src/` — `issues.rs`, `docs.rs`, `releases.rs`, `coordination.rs`, `activity.rs`, `maintenance.rs`, … — each its own `impl Dit` / `impl Transaction` | Then expose it in `dit-cli` and `dit-server`. `lib.rs` keeps only the two types, opening a workspace and the shared write pipeline |
| Issue relations, backlinks, dependency paths and hubs (ADR 0033) | `crates/dit-core/src/relations.rs` | `dit-index/src/links.rs` and `relations.rs` (the derived rows), `dit-parse/src/links.rs` (reading `[[…]]`), `dit-cli/src/commands/relations.rs` |
| A team server: accounts, sessions, sign-in, roles (ADR 0037) | `crates/dit-core/src/team.rs` (accounts, sessions), `crates/dit-server/src/team.rs` (the guard, sign-in, the `Who` extractor) | `dit-server/src/security.rs` (where team mode takes over), `dit-cli/src/commands/workspace.rs` (`dit serve`) |
| The background sync loop and its supervisor (ADR 0036) | `crates/dit-core/src/sync_loop.rs` | `dit-core/src/registry.rs` (the per-machine switch), `dit-cli/src/commands/workspace.rs` (`serve_hub` starts it), `dit-cli/src/commands/coordination.rs` (`dit sync --watch`) |
| What arrived in a sync, `dit wait` (ADR 0036) | `crates/dit-core/src/arrivals.rs` | `dit-index/src/events.rs` (`field_events_in_commits`), `dit-vcs/src/git.rs` (`commits_between`, `added_paths`), `dit-cli/src/commands/coordination.rs` |
| The board, flows, readiness, lanes, claims | `crates/dit-core/src/board.rs`, `flow.rs`, `coordination.rs` | `dit-model/src/readiness.rs`, `flowshape.rs` |
| Doc pages, document templates, attachments | `crates/dit-core/src/docs.rs`, `doc_templates.rs`, `attachment.rs` | `dit-model/src/doc.rs` (`DocPath`), `dit-core/templates/docs/` |
| The workspaces on a machine | `crates/dit-core/src/registry.rs` | `dit-server/src/hub.rs` (one server, many workspaces) |
| When DIT refuses its own cache folder (DESIGN.md §17.4) | `crates/dit-core/src/cache.rs` | `dit-vcs/src/git.rs` (`tracked_at`), `dit-vcs/src/sync.rs` (before the rebase), `dit-core/tests/core/cache.rs` |
| `dit doctor` | `crates/dit-core/src/maintenance.rs` (`Dit::doctor`) | `dit-core/src/diagnostics.rs` |
| The context page (`dit ai page`, ADR 0039) | `crates/dit-core/src/page/` — `mod.rs` (the projection and its budget), `render.rs` (text and JSON), `brief.rs` (the AI context), `decisions.rs`, `code.rs` | `dit-core/src/followup.rs` (the commands it names), `dit-core/tests/core/page.rs`, `dit-cli/src/commands/ai.rs` |
| An issue's AI context (ADR 0041) | `crates/dit-model/src/ai_context.rs` (its rules), `crates/dit-parse/src/ai_context.rs` (reading and writing the block and its text form) | `dit-core/src/ai_context.rs`, `dit-core/src/page/brief.rs`, `dit-cli/src/commands/issue_context.rs`, the I5 and I7 tests |
| What an actor can pick up, for programs (`dit ready --format json`, ADR 0039) | `crates/dit-core/src/ready.rs` | `dit-core/src/coordination.rs` (readiness and the claim guard it shares), `dit-core/tests/core/coordination.rs`, `dit-cli/src/commands/coordination.rs` |
| The agent guide (`dit ai spec`) | `crates/dit-core/src/agent.rs` | — |
| Morse: scenarios and specs | `crates/dit-model/src/morse.rs`, `dit-parse/src/morse.rs` | `dit-core/src/morse/` (`mod.rs` reads and reindexes, `plan.rs`, `run.rs`, `edit.rs`, `env.rs`, `import.rs`); sending lives only in `dit-morse` (I11) |
| Morse: sending requests, environments | `crates/dit-morse/src/` (`run.rs`, `template.rs`, `local.rs`) | — |
| The code map | `crates/dit-code/src/` (extraction per language) | `dit-core/src/code.rs`, `dit-model/src/code.rs` |
| A CLI command | `crates/dit-cli/src/cli.rs` (its arguments and help), then `commands/<context>.rs` (what it does) | `output.rs` for printing several commands share; `dit-cli/tests/cli.rs` |
| `dit upgrade` | `crates/dit-cli/src/upgrade.rs` | — |
| An HTTP endpoint | `crates/dit-server/src/routes/<area>.rs` — its handlers and its `router()`; `routes/mod.rs` merges the areas and holds the middleware order | `dit-server/src/dto/<area>.rs` (wire types → TypeScript via `ts-rs`, the same areas as `routes/`), `error.rs` (how a failure becomes a status), `dit-server/tests/api.rs` |
| The token, `Host` check or CSP | `crates/dit-server/src/security.rs` | `dit-server/tests/security.rs` — test-first is mandatory here |
| Serving many workspaces | `crates/dit-server/src/hub.rs` | `dit-server/tests/hub.rs` |
| The macOS menu bar app | `crates/dit-tray/src/app.rs` | `server.rs` (the child `dit ui`), `update.rs`, `git.rs` |
| How a team server is installed and run | `docs/team-server.md` | `packaging/systemd/dit.service`, `packaging/caddy/Caddyfile`; record what you ran in `docs/team-server-verification.md` |
| Packaging and releases | `scripts/build-macos-app.sh`, `packaging/homebrew/dit.rb` | `.github/workflows/ci.yml` (`release-artifact`, `macos-app`) |

## The web app (`apps/web/src`)

| You are changing… | Start in |
| --- | --- |
| A request to the server | `lib/api.ts` — the only module that calls `fetch` (held by `lib/api.rules.test.ts`) |
| Data loading and caching | `lib/queries.ts` (react-query hooks) — a screen reads server data only through these. A one-off action that must not be retried or cached (an editor's image upload, the system folder dialog, a preview on click) calls `lib/api.ts` directly |
| The types the server sends | Change the Rust DTO, then `cargo test -p dit-server`; never edit `lib/schema/` by hand |
| The shell: activity bar, side panel, status bar | `components/AppShell.tsx`, `ActivityBar.tsx`, `SidePanel.tsx`, `StatusBar.tsx` |
| A screen | `views/<Name>View.tsx`; its side panel in `components/panes/<Name>Pane.tsx` |
| The rich editor | `editor/RichEditor.tsx`, `editor/extensions.ts`; Markdown goes through `editor/bridge.ts` (Rust compiled to wasm) |
| An issue's relations and neighbourhood graph (ADR 0033) | `components/issue/relations.tsx`; layout in `lib/relgraph.ts` |
| The flow diagram | `views/FlowView.tsx` (the screen), `views/flow/` (model, canvas, diagram parts, finder, story, guide, minimap, legend); layout math in `lib/flowgraph.ts` |
| Morse screens | `views/morse/` — `RequestTab.tsx` with its panes in `views/morse/request/` |
| The code map screen | `views/CodeView.tsx`, `views/code/` |
| Workspaces, the first-run page | `components/Workspaces.tsx`, `lib/workspace.ts` |
| Styles | `styles/<area>.css`, listed in cascade order by `styles.css`; `editor/editor.css` for the editor |

## Tests

| Kind | Where |
| --- | --- |
| The eleven invariants | `tests/invariants.rs` |
| Dependency direction | `tests/architecture.rs` |
| Conventions: glossary words, doc comments in `dit-core` | `tests/conventions.rs` |
| A crate's behaviour | `crates/<crate>/tests/` (real git repositories in tempdirs, no mocks) |
| The `dit-core` facade | `crates/dit-core/tests/core/` — one file per context, the same names as `dit-core/src`; shared fixtures in `main.rs` |
| The CLI end to end | `crates/dit-cli/tests/cli.rs` (runs the real binary with its own config directory) |
| The HTTP API | `crates/dit-server/tests/api.rs`, `hub.rs`, `security.rs` |
| The web app | `*.test.ts(x)` beside the file they test (vitest) |
