# DIT: Done in Git

<img src="apps/web/assets/dit-logo.png" alt="DIT" height="72">

**Plan it. Prove it. Done in Git.**

Project management that lives in your repository, for developers and the AI agents that work beside them. Issues, docs, plans and
API tests are Markdown files in git, and every change is a commit. One program on your machine serves the terminal and the browser.
There is no server to run and no account to make.

![The board: one column per status, with what is to do, in progress, in review and done](docs/images/board.png)

| Command | What it does |
|---|---|
| `dit init` | Make a folder a workspace |
| `dit ui` | Open it in the browser: board, flows, docs, timeline, Morse and code |
| `dit issue new`, `show`, `set`, `comment` | Work on an issue; each change is one commit |
| `dit list "status != done"` | Find issues, in words or with a query |
| `dit board` | The board in the terminal |
| `dit ready` | What can start right now: nothing blocks it |
| `dit claim <issue>` | Say that you work on it; the claim runs out when you go quiet |
| `dit inbox`, `dit wait` | Questions that wait for you, and waiting for work without polling |
| `dit flow show <flow>` | The whole plan: who holds what, what is blocked, and the critical path |
| `dit morse run`, `sync` | Run an API scenario, and record where it was proven |
| `dit code users <name>` | Who uses this file or function, without grep |
| `dit docs new prd "<title>"` | A page from a template: PRD, ADR, test plan and 8 more |
| `dit ai init`, `dit ai page <issue>` | Teach AI agents the rules, and give them one issue with its context |
| `dit sync` | Fetch, rebase and push; two edits to one issue merge field by field |
| `dit serve` | One DIT for a whole team, with accounts and roles |
| `dit doctor` | Check everything that can quietly break a workspace |

```text
$ dit flow show checkout
Build (build)
 * #4        backend  done     Cart API: create, read, add items
 * #5        backend  done     Place an order from a cart
   #6        backend  in-flight Open a card payment for an order [leo]
 * #8        frontend in-flight Place order button and confirmation screen [web-agent]
   #7        frontend done     Cart page with live totals
 * #9        frontend blocked  Pay by card step

critical path (*): #2 -> #4 -> #5 -> #8 -> #9 -> #10 -> #11
```

People and agents read the same plan. `[web-agent]` holds issue 8, so nobody else starts it. The browser draws the same flow:

![The flow as a diagram: lanes for product, backend, frontend and quality, with the critical path in green](docs/images/flow.png)

| | |
|---|---|
| [![An issue open beside the list: its status, who has it, and a small graph of what it waits on](docs/images/issue.png)](docs/guide/features.md)<br>**Issues** with what they wait on, and what waits on them | [![An API scenario of four steps that all passed](docs/images/morse.png)](docs/guide/morse.md)<br>**Morse:** API scenarios, proven before you build on them |
| [![A product page in the editor, with its outline and the pages beside it](docs/images/docs.png)](docs/guide/features.md)<br>**Docs** edited in place, saved as Markdown commits | [![Issues as bars on a calendar, grouped by epic, with the critical path](docs/images/gantt.png)](docs/guide/features.md)<br>**Gantt:** drag a bar, and the dates change in the file |
| [![Every change of the last thirty days, read from git](docs/images/timeline.png)](docs/guide/features.md)<br>**Timeline:** every change, and the board as it was on any date | [![The files of DIT's own source, drawn as a network of imports](docs/images/code.png)](docs/code-map.md)<br>**Code map:** who imports what, always at the last commit |

The shop in these pictures is invented; the code map shows DIT's own source. The full tour, as a video:

https://github.com/user-attachments/assets/c0d8a26e-35c0-49c5-971b-5082a2fe9d86

**It is not at 1.0 yet.** DIT is used every day on real workspaces, but a new version may change the file format. It brings a
migration when it does.

## Why git

| You need | Git already has it |
|---|---|
| Change history | `git log`, `git blame` |
| Who changed what | Every commit has an author |
| Sync and offline work | Every clone is the whole workspace |
| Review | Pull requests |
| Permissions | Who can push |
| Backup | Every clone, again |

A local index makes queries fast. It is rebuilt from git at any time and is never the truth.

## What is new

**0.23.0** (30 December 2026)

- AI agents see the newest comments of an issue in full, so they need one read instead of two.
- When a sync stops, running `dit sync` again names the files that still wait for you.
- `dit list | head` ends quietly, and a title can no longer clear your screen.

The [changelog](CHANGELOG.md) has every version.

## Install

On a Mac, with Homebrew. This installs the menu bar app and the `dit` command:

```bash
brew install --cask faridlab/tap/dit
```

The command alone, on a Mac or Linux. The installer checks the checksum of what it downloads:

```bash
curl -fsSL https://github.com/faridlab/dit/releases/latest/download/install.sh | bash
```

[Install DIT](docs/guide/install.md) has the downloads for each platform and how to build from source.

To update, run `dit upgrade`.

### On Linux

Any distribution works, with git 2.28 or newer. There is no menu bar app, so run `dit ui --all` in a terminal.
[More about Linux](docs/guide/install.md#on-linux).

## Start

```bash
mkdir my-tracker && cd my-tracker    # or a repository you already have
dit init --ai                        # the workspace, and the guide for AI agents
dit issue new "Fix the login flow" -P p1
dit list "status != done"
dit ui                               # opens your browser
```

## Fewer tokens for AI agents

Four questions an agent asks before a change, on a React and TypeScript app of 6,371 files:

| Question | grep | graphify | `dit code` |
|---|---:|---:|---:|
| Who imports `useResourceList`? | 1,889 tokens | 1,598 tokens, 28 of 30 | **286 tokens, 30 of 30** |
| What does `OrderListPage.tsx` import? | 358 tokens, unresolved | 481 tokens, 13 of 16 | **201 tokens, 16 of 16** |
| How does `AppShell` reach `tokenStore`? | Can't answer | 37 tokens | **21 tokens** |
| Where is token refresh handled? | 5,283 tokens | 1,609 tokens | **154 tokens** |

Measured on 27 September 2026 with DIT 0.9.0; tokens are bytes ÷ 4. [How it was measured](docs/code-map.md). It reads TypeScript,
Rust, Python, Kotlin and Dart, in any git repository, with no setup.

## Run a team server

`dit serve` runs one DIT for a whole team. Everyone opens a web address and signs in, and every change is saved in their name.
Product people, designers and clients install nothing and never see git. Developers and their agents keep working from their own
clones. You need a Linux server, a domain name and [Caddy](https://caddyserver.com).

The [team server guide](docs/team-server.md) goes from an empty server to the first invite, with backup, upgrades and repair.

## Read more

| Page | What is in it |
|---|---|
| [What is in DIT](docs/guide/features.md) | Every feature, in short |
| [Flows](docs/guide/flow.md) | Lanes, claims, what is ready, and handoffs between people and agents |
| [Morse](docs/guide/morse.md) | API scenarios: writing, running and proving them |
| [The code map](docs/code-map.md) | `dit code`, and what it costs against grep and graphify |
| [Install DIT](docs/guide/install.md) | Every download, Linux, and building from source |
| [More than one machine](docs/guide/machines.md) | A laptop and a desktop on one workspace, synced in the background |
| [Team server](docs/team-server.md) | Install, HTTPS, people, backup, upgrades and troubleshooting |
| [Changelog](CHANGELOG.md) | What changed in each version |
| [Design](DESIGN.md) | What is being built and why, with a glossary |
| [Architecture](ARCHITECTURE.md) | The eleven rules the code must keep |
| [Decisions](docs/adr/README.md) | The choices made so far, and what else was considered |

## Help

Report a problem or ask for a feature in an [issue](https://github.com/faridlab/dit/issues/new/choose), with the output of
`dit --version` and how you installed DIT. A security problem goes [here](SECURITY.md), not into an issue.

[CONTRIBUTING.md](CONTRIBUTING.md) says how to start with the code.

## License

[Apache 2.0](LICENSE)
