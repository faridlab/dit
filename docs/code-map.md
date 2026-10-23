# The code map

`dit code` answers the questions an agent — or a person — asks before changing code:
who imports this, what does it depend on, how does one file reach another, which files
answer a question. It reads the code from git and keeps an index next to it. What it is
worth, measured against the grep a person would actually type: the name questions
(`users`, `where`) come back about the same size as their grep — the gain is importers
only, resolved and ranked, not fewer tokens — while `path` and `hubs` answer questions
grep cannot answer at all. The design and its trade-offs are in
[ADR 0025](adr/0025-code-map-derived-graph-and-pinned-intent.md); this page is how to use
it and what it costs, measured.

## Two ways to run it

- **In any repository.** Run `dit code …` inside a git repository that is not a DIT
  workspace and it maps that repository: no `dit init`, no config. The index lives in
  `.dit/code/`, which carries its own `.gitignore`, so nothing is committed and the
  repository's `.gitignore` is left alone.
- **In a DIT workspace, across repositories.** Register code roots in
  `.dit/config.yaml` and the workspace maps them together — which is what the seam link
  (`dit code api`, calls in one repository read against the API specs of another) and the
  map of intent (`dit-map` fences) need.

```yaml
repos:
  - { name: webapp, remote: ../webapp }
code:
  - { id: web, repo: webapp, include: ["src/**"], generated: ["src/generated/**"], ref: main }
```

`ref:` is optional. Without it the map follows whatever the linked checkout has on HEAD;
with it, that branch or tag is read through git without checking it out.

## Commands

| Command | Answers |
|---|---|
| `dit code users <file\|symbol>` | Who imports it, through path aliases and barrel re-exports — what breaks if it changes. |
| `dit code uses <file> [--calls]` | What it imports, by the file each import reaches; `--calls` adds the calls it makes. |
| `dit code path <a> <b>` | The shortest import chain between two files or symbols. |
| `dit code explain <name>` | What a file defines, whether it is generated, and who uses it. |
| `dit code where <words…>` | The files to read for a question in words, best first. |
| `dit code hubs` | The most depended-on files, generated ones left out. |
| `dit code api [--all]` | Path literals in the code against the registered specs: orphan calls, unproven seams. |
| `dit code check` / `dit code map confirm <map>` | The map of intent, judged against the code; confirm it after reading it. |
| `dit code refresh [--full]` | Bring the map up to HEAD now (every command above does this first). |
| `dit code hook install` | Opt in: refresh in the background after every commit, merge, checkout and rebase. |

Languages: TypeScript, TSX and JavaScript, Rust, Kotlin, Python, Dart. The map covers committed
code: a file written but not committed appears after its commit.

### Python

Python imports resolve under **source roots**, kept to what is unambiguous: the repository
itself, a `src/` layout (code under `src/` with no `src/__init__.py`), and the parent of
every `tests/__init__.py` or `test/__init__.py` (a tests tree that imports itself as
`tests.…`). Anything else is named in the config — `python_paths: ["", "testing", "airbyte"]`
replaces detection — and **every refresh prints the roots it used**, so a missing root shows
up instead of silently answering wrong. Resolution is strict, like the interpreter: a stale
import is unresolved, never shortened to the folder above it; a namespace package (a
directory with no `__init__.py`, PEP 420) resolves as a package, counted next to unresolved
imports in the refresh summary. Dependencies read from every `requirements*.txt` and
`pyproject.toml` at any depth never resolve locally — so a local folder named like an
installed package (`airbyte/` next to the PyAirbyte dependency) does not swallow its
imports. A package's `__init__.py` re-exports are followed like a barrel, and `from x
import Y as Y` plus anything listed in `__all__` are re-exports too.

What the map does not see in Python:

1. `importlib.import_module("…" + name)` and other string-built imports.
2. `getattr(module, name)`, plugin registries, entry points in `pyproject.toml`.
3. pytest fixtures, injected by parameter name — a `conftest.py` fixture shows no importers.
4. A module imported and then used through it: `from pkg import module` then `module.X`
   records the module, so `users X` does not list that file.
5. `TYPE_CHECKING` imports are real edges — `path` may show a chain that does not exist at
   run time.
6. ~~FastAPI routes declared with `@router.get("/x")` are not API calls~~ — declared routes
   are matched since the FastAPI seam landed; a prefix given where the router is mounted
   (`include_router(…, prefix=…)`) is still not resolved.
7. `mock.patch("pkg.mod.Name")` names a module without importing it.

### Dart

Dart imports are URIs: `package:<pubspec name>/x.dart` resolves into `lib/x.dart` for the
workspace's own package (the name read from `pubspec.yaml`), `dart:` and other packages are
external, and everything else is relative to the importing file — including a `part`, whose
directive links the part and its owner both ways, so generated files stay attached to the
library they belong to. An `export` is a re-export, followed like a barrel. Symbols are the
top-level declarations, private under Dart's leading underscore. The codegen suffixes
(`.g.dart`, `.freezed.dart`, `.config.dart`, `.mocks.dart`) mark a file generated beside
any header or config glob.

### FastAPI routes as declared operations

A route decorator declares an operation: `@router.get("/{job_id}/assets")`, with the
router's own `APIRouter(prefix=…)` in front. Declared routes join `dit code api` beside
path literals — a route no registered spec describes is an **orphan**, and an operation no
route or literal serves is listed as having **no handler at all**. A prefix given where the
router is mounted (`include_router(…, prefix=…)`) lives in another file and is not
resolved: such routes keep their in-file path.

## In the browser

`dit ui` has a **Code** screen over the same index.

- **Folder view.** One folder at a time: its subfolders and files as nodes, sized by the
  files they hold, and the imports between them. Only the 30 heaviest imports are drawn
  until you hover a node; a folder of more than 30 units is laid out in layers, left to
  right along the imports, so names never collide. Wheel to zoom, drag to pan, double-click
  to fit. Generated code is drawn muted.
- **All view.** The whole root at once: every file a dot sized by how many import it,
  coloured by its top folder so the clusters show, every import a faint line. Drawn on a
  canvas with the layout computed in a worker, so the screen pans while it settles.
  Generated files are hidden until you ask for them, tests can be hidden, and a minimum
  number of importers thins the picture; hover a file to light its neighbours, click it to
  focus it, click a folder in the legend to isolate its cluster. The 6,296 files and 17,653
  imports of acme-webapp settle in under five seconds.
- **Focus view.** One file between the files that import it and the files it imports, the
  twelve most depended-on on each side first, with what it defines, the packages it uses,
  and — in a workspace with registered specs — every API path it calls: the operation it
  reaches, whether a scenario has proven it and where, or that no spec describes it.
- **Choosing what to look at.** In a workspace the root selector lists its code roots. In a
  repository that is not a workspace, `dit ui` opens the Code screen alone, read-only: the
  rest of DIT is hidden, every write is refused, and its session token stays in
  `.dit/code/` so nothing lands in the repository.

## What it costs, measured

`bench/code-map/bench.py` asks four questions an agent asks before a change, answers each
with grep, graphify and `dit code`, and judges every answer against a key the script
computes from the source itself — never from any tool's output. Tokens are estimated as
bytes ÷ 4, the same for every tool. A row's winner is the cheapest answer that is
correct and complete: an answer that misses part of the key cannot win, however small.

The run below: acme-webapp (6,371 tracked files, React and TypeScript), dit 0.9.0,
dit 0.8.0 as the baseline, graphify's code graph (`graphify update`), 2026-09-27 on a
shared machine at load average 4–14. The raw output is
[`bench/code-map/RESULTS.md`](../bench/code-map/RESULTS.md).

### The questions

| Question | grep | graphify | dit code |
|---|---|---|---|
| Who imports `useResourceList` | 1,889 tokens, 2 calls — all 30 importers plus 4 files that only mention the name | `query` 1,598 tokens, 28 of 30; `explain` 462 tokens, 17 of 30 | **286 tokens, 30 of 30** |
| What `OrderListPage.tsx` imports | 358 tokens, all 16, specifiers unresolved | 481 tokens, 13 of 16 — packages not recorded | **201 tokens, 16 of 16, resolved to files** |
| How `AppShell` reaches `tokenStore` | — | 37 tokens | **21 tokens** |
| Where token refresh is handled | 5,283 tokens | 1,609 tokens | **154 tokens**, both files a person reads in the top five |

`dit code` gave the cheapest correct answer to all four. graphify's `query` answers from
a breadth-first slice under a ~2,000-token budget and says when it truncated — here 66 of
709 nodes — so a complete answer can take another call; `explain` on the symbol listed
17 of the 30 importing files among its edges.

### Python on acme-backend, against fair baselines (2026-10)

The acme run above races full-text grep, which no one would use for a name question. The
Python run races what an agent would actually type — for `where`, a path grep (`git
ls-files | grep`), because `where` matches names and paths only; for `users`, `git grep
-lw`, the files that mention the name — plus the full-text grep for scale. The key is
computed from the source with Python's `ast` module, never from any tool's output: it
says 65 files import `OrderService`; dit answered 65 of 65. The raw output is
[`bench/code-map/RESULTS-acme.md`](../bench/code-map/RESULTS-acme.md) (1,842 tracked
files, `dev`, 2026-10-23).

| Question | Fair baseline | dit code | Cheapest correct |
|---|---|---|---|
| Who imports `OrderService` | `grep -lw` 1,086 tokens, 65 importers among the mentions | 1,041 tokens, 65 of 65 importers | **dit**, barely — the sizes tie; the difference is importers only, no checking which file merely mentions the name |
| What `list_orders.py` imports | import-block grep 178 tokens, specifiers unresolved | 242 tokens, 11 of 11, resolved to files | **grep** — dit's value is the files, not the size |
| How the orders router reaches the order repository | none (several whole-file reads, 1,000+ tokens each) | 84 tokens, a chain of 3 hops | **dit** — grep has no equivalent |
| Where is the export gate | path grep 312 tokens, unranked | 442 tokens, defining file ranked first | **path grep** — dit's value is the ranking and the defined names, not the size |

The honest summary the numbers support: `users` and `where` are about the size of their
fair grep baselines — the gain is quality (importers only, ranked, names shown), not
tokens. `uses` is slightly larger than its grep and worth it only when the resolved files
save a follow-up. `path` and `hubs` are the questions grep cannot answer at all.

Keeping the map current on this repository: cold build 2.6 s, warm refresh 0.31 s, 40
commits back 1.09 s, and return 0.71 s.

### Keeping the map current

Seconds, each tool in a fresh clone of its own, run back to back:

| | Cold build | Warm, nothing changed | 40 commits back | And return |
|---|---:|---:|---:|---:|
| **dit 0.9.0** | **3.2** | **0.15** | **0.32** | **0.27** |
| dit 0.8.0 | 13.2 | 0.23 | 1.01 | 1.09 |
| `graphify update` | 73.3 | 84.4 | 78.2 | 80.8 |

Every `dit code` command refreshes first, reading only blobs it has not seen, so the map is
never older than the last commit. graphify rebuilds on `update` and keeps the graph from
the last time someone ran it; in the repositories this was measured beside, the graphs
agents were reading were two and three weeks old.

### Per call

graphify's search hook, installed as a Claude Code `PreToolUse` hook on `Bash|Grep`, adds
67 tokens to every such call and tells the agent it must run `graphify query` before
grepping. `dit code` installs nothing into the agent: no cost until it is asked.

### What the benchmark changed

Running it found three costs in `dit code` itself, fixed in 0.9.0:

- `dit code uses` repeated every specifier beside its target and listed every call:
  525 tokens for the file above, now 201, with calls behind `--calls`.
- A single root printed its name on every line of every answer.
- Four per-file tables had no `(root, path)` index, so replacing one file's rows scanned
  whole tables: a build grew with the square of the file count. Indexing them took a cold
  build of the same 6,299 files from 11.0 s to 2.5 s.

## What it does not do

- Answer a question in prose. `dit code where` returns the files to read; reading them is
  still the work.
- See a path built at runtime (`dit code api` reads literals), or tell calls apart by
  HTTP method.
- Map files it has no grammar for — schema YAML, SQL, Markdown. They are not indexed.

## Re-running it

```bash
python3 bench/code-map/bench.py --repo <repo> --dit target/release/dit \
  --dit-baseline <older dit> --graphify <graphify> --preset webapp|service \
  --out bench/code-map/RESULTS.md
```

The questions are data, one preset per repository (acme-webapp in TypeScript,
acme-backend in Python); add a preset in `QUESTIONS` in the script to point it at
another repository. The key for a Python question is computed with the `ast` module, and
the grep competitors are fair baselines matched to what each command reads.
[`bench/code-map/README.md`](../bench/code-map/README.md) explains the judging and its
limits.
