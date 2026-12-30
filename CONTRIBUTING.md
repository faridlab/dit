# Contributing to DIT

Thank you for helping. DIT keeps project management in Markdown files inside git; SQLite is only a
disposable index. That one idea explains most of the rules below — read `DESIGN.md` §3 if you want
the why.

Everything in this repository is written in **English**: code, comments, documents, issues and pull
requests.

## Before you start

| Read | For |
| --- | --- |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | The eleven invariants, the crate layering, and the rules behind them |
| [`docs/module-map.md`](docs/module-map.md) | Where a change belongs |
| [`DESIGN.md`](DESIGN.md) | What DIT is and why (Appendix D is the glossary) |
| [`docs/adr/`](docs/adr/README.md) | Decisions already taken, and their alternatives |

If a change would break one of the eleven invariants, stop and open an issue first: that is a
design change and needs an ADR, not a pull request.

## Setup

| Tool | Version | Used for |
| --- | --- | --- |
| Rust | 1.89 or newer (`rustup`) | Everything in `crates/` |
| `wasm32-unknown-unknown` target | — | `rustup target add wasm32-unknown-unknown` |
| [`just`](https://github.com/casey/just) | any | `just check` and the other recipes |
| Node.js | 22 | The web app in `apps/web` |
| [`wasm-pack`](https://rustwasm.github.io/wasm-pack/) | any | The editor's Markdown bridge (`just wasm-build`) |
| git | 2.28 or newer | DIT runs git as a program; `dit doctor` reports an older one |

```bash
git clone https://github.com/faridlab/dit && cd dit
rustup target add wasm32-unknown-unknown
just check                       # every Rust gate — this must pass before you open a PR
just wasm-build                  # once, and after any change to dit-parse or dit-wasm
npm ci --prefix apps/web
just web-test                    # the web app's tests
```

To run DIT with the web UI built in:

```bash
npm run build --prefix apps/web
cargo run -p dit-cli --features embed-ui -- ui
```

For UI work, `npm run dev --prefix apps/web` serves the app with hot reload and proxies `/api` to a
`dit ui` you start separately.

## The checks

| Command | What it guards | In CI |
| --- | --- | --- |
| `just check` | fmt, clippy (warnings are errors), all Rust tests, dependency direction, invariants, wasm32 purity | yes |
| `just web-test` | The web app's tests (vitest) | yes |
| `just check-linux` | Clippy and all Rust tests on Linux, in a container (needs Docker) | no |
| `just deny` | Licences and advisories of Rust dependencies | yes |
| `just web-license` | Licences of JavaScript dependencies | yes |
| `just web-size` | The size of the UI bundle that ships inside the binary | yes |

Running `cargo test -p dit-server` regenerates the TypeScript types in `apps/web/src/lib/schema/`.
Commit them with your change: CI fails when they differ from what the Rust types produce.

## How we work

1. **Find where the change goes** in [`docs/module-map.md`](docs/module-map.md), and read the
   relevant section of `DESIGN.md`.
2. **Check the invariants** the change touches (`ARCHITECTURE.md` §1).
3. **Write a failing test first** in the core crates (`dit-model`, `dit-parse`, `dit-query`,
   `dit-store`, `dit-vcs`, `dit-index`, `dit-core`) and on `dit-server`'s security paths. Make sure it
   fails for the right reason. Elsewhere a test after the change is fine. A test goes in the file
   named after its context — `docs/module-map.md` lists where each kind lives.
4. **Make it pass** with the smallest change.
5. **Run `just check`** (and `just web-test` for web changes).

Rules that review will hold you to:

- **Every bug fix ships with a test that reproduces the bug.** No exceptions.
- **Use real fixtures, not mocks**: a git repository in a tempdir, SQLite in memory.
- **No `unwrap`, `expect` or `panic!` outside tests** in library crates; return a `Result` whose
  error says what the person can do about it.
- **No new trait unless it has two real implementors.** `ARCHITECTURE.md` §4.5 explains why.
- **Use the glossary's words** (`issue`, `short_ref`, `seq`, `field_events`, `workspace`) — never a
  synonym.
- **A new dependency needs a reason** in the pull request; a pre-1.0 crate is pinned exactly and
  recorded in `DESIGN.md` §9.

## Commits

- **One commit, one reason.** Group a change by what it does; keep unrelated edits apart.
- **A message a newcomer can follow.** A short subject (72 characters at most, for example `Stop a
  sync from uploading half-finished merges`), an empty line, then a few plain sentences: what the
  problem was and what happens now. No ticket numbers or internal shorthand as the whole message.
- **Sign off every commit** (`git commit -s`). The `Signed-off-by` line certifies the
  [Developer Certificate of Origin](https://developercertificate.org/): that you wrote the change or
  have the right to submit it under the project's licence (Apache-2.0). CI checks every commit in a
  pull request.

## Pull requests

- Keep them small. A refactor that only moves code is a pull request of its own, never mixed with a
  behaviour change.
- Fill in the template: what changed, why, which invariants it touches, how you tested it.
- A pull request that touches more than three crates explains why in its description
  (`ARCHITECTURE.md` §4.1).
- A decision that future contributors will need to know is an ADR in `docs/adr/` — see
  `ARCHITECTURE.md` §7 for when one is required.

## Getting help

Open an issue with your question, or a draft pull request with what you have so far. Issues labelled
**good first issue** are small, mechanical and safe starting points.

## Layout

```
crates/
  dit-model  dit-parse  dit-query      pure core — no I/O, compiles to wasm32
  dit-store  dit-index  dit-vcs  dit-ai  adapters — touch the outside world
  dit-morse  dit-code                   adapters — API scenarios, the code map
  dit-core                              facade — the only public API
  dit-cli    dit-server  dit-wasm       delivery
  dit-tray                              delivery — the macOS menu bar app
docs/
  adr/                                 the decisions, one file each
  guide/                               how to use DIT, one page each
  images/                              the pictures of the README and the guide
  module-map.md                        where a change belongs
  plans/                               work in progress across many pull requests
tests/
  architecture.rs   dependency direction
  invariants.rs     invariants I1–I11
apps/web/                               React + TypeScript UI
scripts/
  install.sh                           the curl | bash installer
  build-macos-app.sh                   assembles DIT.app (CI runs it on release)
  check-release-files.sh               no release goes public with a file missing
packaging/
  homebrew/dit.rb                      the cask template for faridlab/homebrew-tap
  systemd/  caddy/                     the team server's example unit and Caddyfile
```
