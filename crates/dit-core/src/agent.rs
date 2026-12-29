//! Agent onboarding (ADR 0021): one canonical document describing how this
//! workspace expects to be worked in, plus a four-line pointer in each agent
//! file the team actually uses.
//!
//! The specification is generated from this binary, never parsed back, and
//! stamped with the version that produced it — a workspace pinned to a copied
//! spec freezes at the day it was copied and nothing notices. `dit doctor`
//! reads the stamp and says when the binary has moved on.
//!
//! Nothing here is executed or fetched by DIT. The document tells a human or
//! an agent what to run; DIT never runs it (I7).

use std::path::{Path, PathBuf};

use dit_store::atomic;

use crate::{Dit, DitError};

/// Where the canonical document lives: under `docs/`, so it is visible in the
/// tree, reviewed in pull requests, and reachable from DIT's own Docs screen.
pub const AGENT_DOC_PATH: &str = "docs/dit-for-agents.md";

const SPEC_START: &str = "<!-- dit:agent-spec -->";
const SPEC_END: &str = "<!-- /dit:agent-spec -->";
const POINTER_START: &str = "<!-- dit:agent-pointer -->";
const POINTER_END: &str = "<!-- /dit:agent-pointer -->";
/// The pointer a code repository gets to the workspace that tracks it
/// (ADR 0034), in the person's own agent file.
const WORKSPACE_POINTER_START: &str = "<!-- dit:workspace-pointer -->";
const WORKSPACE_POINTER_END: &str = "<!-- /dit:workspace-pointer -->";
/// The file Claude Code loads beside `CLAUDE.md` and that, by its
/// convention, stays out of git: which workspace tracks a person's work is
/// their own setup, never the team's file.
pub const PERSONAL_AGENT_FILE: &str = "CLAUDE.local.md";

/// The block ADR 0021 absorbs. Recognised so an older workspace upgrades
/// instead of carrying two overlapping sections.
const LEGACY_START: &str = "<!-- dit:workflow-protocol -->";
const LEGACY_END: &str = "<!-- /dit:workflow-protocol -->";

/// Agent files DIT knows how to point. `AGENTS.md` is written even when
/// absent — it is the cross-tool convention, and it is the one file worth
/// creating. The rest are only touched when the team already uses them, or
/// when the caller names them.
const TOOL_FILES: &[(&str, &str)] = &[
    ("agents", "AGENTS.md"),
    ("claude", "CLAUDE.md"),
    ("cursor", ".cursor/rules"),
    ("copilot", ".github/copilot-instructions.md"),
];

/// The tool keys `--only` accepts, for naming them back in a refusal.
pub fn tool_keys() -> Vec<&'static str> {
    TOOL_FILES.iter().map(|(key, _)| *key).collect()
}

/// Tool keys the caller named that DIT does not know. A silent no-op here
/// would answer a request with nothing, which is the one outcome that leaves
/// someone unable to tell whether it worked.
pub(crate) fn unknown_tools(opts: &AgentDocOptions) -> Vec<String> {
    opts.only
        .iter()
        .filter(|k| !TOOL_FILES.iter().any(|(key, _)| *key == k.as_str()))
        .cloned()
        .collect()
}

/// Which agent files to point at the canonical document.
#[derive(Debug, Clone, Default)]
pub struct AgentDocOptions {
    /// Create every known agent file, including ones this repo does not have.
    pub all: bool,
    /// Restrict to these tool keys (`agents`, `claude`, `cursor`, `copilot`).
    /// Empty means "the default set".
    pub only: Vec<String>,
}

/// What a run changed. `changed` is false on a second, identical run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentDocReport {
    pub changed: bool,
    /// The canonical document was created or rewritten.
    pub document_written: bool,
    /// Repo-relative paths that now carry a pointer block.
    pub pointers: Vec<String>,
    /// Files whose legacy `dit:workflow-protocol` block was replaced.
    pub legacy_replaced: Vec<String>,
}

/// Replace the text between two markers, or append a fresh block when they
/// are absent. Everything outside the markers survives byte-for-byte — that
/// is the whole contract, and it is why a team's hand-written rules can live
/// in the same file as generated ones.
pub(crate) fn upsert_marked_block(existing: &str, start: &str, end: &str, body: &str) -> String {
    let block = format!("{start}\n{body}\n{end}");
    match (existing.find(start), existing.find(end)) {
        (Some(a), Some(b)) if b > a => {
            let mut out = String::with_capacity(existing.len() + block.len());
            out.push_str(&existing[..a]);
            out.push_str(&block);
            out.push_str(&existing[b + end.len()..]);
            out
        }
        _ => {
            let mut out = existing.to_owned();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(&block);
            out.push('\n');
            out
        }
    }
}

/// Remove a marked block entirely, including the blank line that followed it.
fn remove_marked_block(existing: &str, start: &str, end: &str) -> Option<String> {
    let (a, b) = (existing.find(start)?, existing.find(end)?);
    if b < a {
        return None;
    }
    let mut out = String::with_capacity(existing.len());
    out.push_str(&existing[..a]);
    out.push_str(existing[b + end.len()..].trim_start_matches('\n'));
    Some(out)
}

/// What pointing a code repository at a workspace did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRepoPointer {
    /// The personal agent file that carries the pointer.
    pub file: PathBuf,
    /// False on a second, identical run.
    pub changed: bool,
    /// Whether git ignores the file — when it does not, the pointer could
    /// reach the team's history, and the caller should say so.
    pub ignored: bool,
}

/// The block a code repository's personal agent file gets: which workspace
/// tracks this code, where its guide is, and the handful of commands that
/// matter from a repository that is not the workspace itself.
fn workspace_pointer_body(name: &str, root: &Path) -> String {
    let root = root.display();
    format!(
        "## Issues for this code live in the DIT workspace `{name}`\n\
         \n\
         This repository holds code; its project management — issues, flows, API scenarios —\n\
         is the DIT workspace `{name}`, at `{root}` on this machine. Before the first `dit`\n\
         command of a session, read its guide: `dit -W {name} ai spec` prints it (it is also\n\
         `{root}/{AGENT_DOC_PATH}`), and `dit -W {name} ai spec <topic>` goes deeper.\n\
         \n\
         - Run every `dit` command with `-W {name}`, or `export DIT_WORKSPACE={name}` once.\n\
         - **Find before you create:** `dit -W {name} list '~ \"<words>\"'`.\n\
         - **Read an issue's relations before changing it:** `dit -W {name} issue show '#<n>'`,\n\
         \x20 `dit -W {name} issue related '#<n>'`.\n\
         - **Track the work as you go**, as the guide says: claim it, move it to `in_progress`,\n\
         \x20 `review` while a gate is pending, `done` only with evidence in a comment.\n\
         - `dit code …` needs no `-W`: run here, it maps this repository.\n\
         \n\
         _Written by DIT {version}; `dit -W {name} ai init` run here refreshes it._",
        version = env!("CARGO_PKG_VERSION"),
    )
}

/// The pointer every agent file gets: short enough that it costs an agent
/// nothing to read, specific enough that it knows why to follow it.
fn pointer_body() -> String {
    format!(
        "## This repository is a DIT workspace\n\
         \n\
         Project data lives in Markdown files under git, not in a database, and it has rules\n\
         that are enforced. Read [`{AGENT_DOC_PATH}`]({AGENT_DOC_PATH}) before touching\n\
         anything here; `dit ai spec` prints it for the DIT you run, and `dit ai spec <topic>`\n\
         goes deeper on one subject. The rules that cost someone else their work:\n\
         \n\
         - **Never edit an issue file by hand** — write through `dit issue new` / `dit issue set`.\n\
         - **Pick with `dit ready --lane <lane>`, then `dit claim <issue>` before the first edit.**\n\
         - **Move the status as you work:** `in_progress`, `review` while a gate is pending,\n\
         \x20 `done` only with evidence in a comment.\n\
         - **Before building on an endpoint, run `dit morse check`** — it says where the seam\n\
         \x20 was proven, and an environment it does not list was never proven there."
    )
}

/// A file carrying a repository's own rules for agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFile {
    /// The `repos:` entry it lives in; `None` for this workspace.
    pub repo: Option<String>,
    pub path: String,
}

/// What the spec says about this particular workspace beyond its workflow:
/// where the rules are, which API specs are registered, whether readiness
/// asks for proof. Gathered by the facade; formatted here, purely.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentContext {
    pub rule_files: Vec<RuleFile>,
    pub specs: Vec<String>,
    pub proof_required: bool,
    /// Registered code roots, one line each: id, repo, what it covers.
    pub code_roots: Vec<String>,
}

/// The file names an agent reads as a repository's rules.
pub const RULE_FILE_NAMES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

fn rules_section(files: &[RuleFile]) -> String {
    if files.is_empty() {
        return "No `CLAUDE.md` or `AGENTS.md` was found in this workspace or in the repositories \
                it links under `repos:`. The code is then the only statement of its conventions: \
                read the nearest existing module before writing a new one, and match it."
            .to_owned();
    }
    let mut out = String::from(
        "Each file below is a repository's own rules for agents. Read the ones that govern the \
         code you are about to change **before** changing it — the root file of that repository \
         and every file on the path down to the directory you work in. When two disagree, the \
         nearest one wins: a file in `apps/web/` overrides the repository root, and a linked \
         repository's own rules override this workspace's for code in that repository.\n\n",
    );
    let mut here: Vec<&RuleFile> = files.iter().filter(|f| f.repo.is_none()).collect();
    here.sort_by(|a, b| a.path.cmp(&b.path));
    for f in here {
        out.push_str(&format!("- `{}`\n", f.path));
    }
    let mut linked: Vec<&RuleFile> = files.iter().filter(|f| f.repo.is_some()).collect();
    linked.sort_by(|a, b| (&a.repo, &a.path).cmp(&(&b.repo, &b.path)));
    for f in linked {
        out.push_str(&format!(
            "- {}: `{}`\n",
            f.repo.as_deref().unwrap_or_default(),
            f.path
        ));
    }
    out.push_str(
        "\nThe list is taken when this document is generated; `dit ai init` refreshes it after \
         a rules file is added or moved.",
    );
    out
}

/// The canonical specification: what an agent cannot guess. It deliberately
/// does not restate `--help` — the agent can read that itself, and a copy
/// would be a second place to keep in sync.
pub fn agent_spec(
    version: &str,
    statuses: &[String],
    lanes: &[String],
    context: &AgentContext,
) -> String {
    let rules = rules_section(&context.rule_files);
    let spec_line = if context.specs.is_empty() {
        "none registered yet — add one under `specs:` in `.dit/config.yaml`".to_owned()
    } else {
        context.specs.join(" · ")
    };
    let proof_line = if context.proof_required {
        "**This workspace requires proof** (`proof: required` under `coordination.readiness`): \
         an issue whose blockers are done stays out of `dit ready` until every scenario in its \
         `needs_scenarios` holds for its `env`. `dit ready` lists what is held and why."
    } else {
        "**This workspace does not require proof** yet: readiness follows `blocked_by` alone. \
         Naming seams still pays — `dit morse check` reports them — and a workflow turns the gate \
         on with `proof: required` under `coordination.readiness`."
    };
    let code_line = if context.code_roots.is_empty() {
        "none registered yet — add one under `code:` in `.dit/config.yaml`, e.g. \
         `- { id: web, include: [\"src/**\"], generated: [\"src/generated/**\"] }`"
            .to_owned()
    } else {
        context.code_roots.join(" · ")
    };
    let status_line = if statuses.is_empty() {
        "(none configured)".to_owned()
    } else {
        statuses.join(" · ")
    };
    let lane_line = if lanes.is_empty() {
        "(none registered — lanes are free-form; any name works)".to_owned()
    } else {
        lanes.join(" · ")
    };
    format!(
        r##"# Working in a DIT workspace

_Generated by DIT {version}. Regenerate with `dit ai init`; print the current one with `dit ai spec`._

DIT is project management where the source of truth is Markdown files inside this git
repository. SQLite is only a disposable index, rebuilt from git at any time. Every issue
is a file; every change is a commit; history is `git log`.

## Which workspace you are in

One machine can hold several DIT workspaces. Before writing anything, run
`dit workspace current` — it prints the name and folder your commands act on. To act on
another one without changing directory, name it: `dit --workspace <name> …` (or `-W`), or
set `DIT_WORKSPACE=<name>` for the whole session. With neither, the repository the current
directory is in decides. `dit workspace list` shows the workspaces on this machine.

When the issues for a code repository live in a separate workspace, `dit -W <name> ai init`
run inside the code repository tells its agents so: it writes a short block to that
repository's `CLAUDE.local.md` — personal, never committed — naming the workspace and
pointing at this guide.

## Rules that carry consequences

1. **Never edit an issue file directly.** No `sed`, no text editor, no `Write`. Writes go
   through `dit issue set` / `dit issue new` / `dit claim`, which format the file the one
   way the merge driver understands. A hand-edited file loses its edits at the next merge.
2. **Never store a fact that can be computed.** Related commits, activity history,
   time-in-status, readiness, a flow's stage, whether something is blocked — all of these
   are derived at read time. Writing one into a file is rejected by the test suite.
3. **A merge conflict is a state, not a failure.** `dit sync` reporting a conflict has
   worked correctly. Resolve the file, do not retry the sync.
4. **Fields you do not recognise are preserved, not dropped.** If you are reading a file
   written by a newer DIT, leave what you do not understand exactly as it is.
5. **No field ever names something to be executed or fetched.** A DIT file that could make
   a checkout do work is remote code execution by pull request, and the schema forbids it.
6. **The newest decision wins.** An ADR page (`dit docs new adr`) supersedes the older
   notes, issues and memory it names in `## Supersedes`. When guidance conflicts, follow
   the newest decision; when you cannot settle which is newest, make it a question in the
   decider's lane — never a silent choice:
   `dit issue new "<question>" --template question --lane <decider>`, with your
   recommendation in the body, and the issues it gates named in `blocked_by`. Sitting in
   the decider's lane it is never offered to an agent as work, and it is answered in its
   `## Answer` — the issues it blocked become ready the moment it closes.

## The data model

An issue's frontmatter carries: `id`, `number`, `title`, `type`, `status`, `priority`,
`reporter`, `assignees`, `labels`, `epic`, `estimate`, `sprint`, `created`, `updated`,
`due`, `start`, `blocked_by`, `fed_by`, `lane`, `flows`, `claimed_by`, `claimed_at`,
`needs_scenarios`, `proves`, `env`, `ai_context`. Anything else is outside the vocabulary and
will fail the invariant tests.

- **Statuses** in this workspace: {status_line}
- **Lanes** registered here: {lane_line}. A lane is a work stream — one actor per lane.
- **`blocked_by`** is the gating relation. It decides what is pickable, how a flow's
  stages are layered and where its critical path runs. Never borrow it to draw a picture.
- **`fed_by`** is the non-gating relation: "that feeds this". It draws an arrow and may
  carry a label. It affects nothing derived. Use it for results, outcomes and return paths.
- **`flows`** lists the orchestrations an issue belongs to. One issue may join several.
- **`labels`** is free-form except for prefixes DIT owns. `phase/<id>` states which phase
  of a flow diagram an issue sits in.
- **`needs_scenarios`**, **`proves`** and **`env`** name seams: the scenarios this issue
  needs proven before it can start, the ones it delivers, and the environment its lane
  works against. Names only — see *Seams* below.
- **`ai_context`** is an optional text for sessions like yours: what done means, what is out of
  scope, what to read first. Only `dit issue context` writes it, and readiness ignores it.
- **Links:** `[[<short-ref>]]` in an issue's body, a comment or a doc page links that issue.
  Links are read from the text, never stored as fields; `dit issue show` lists them both ways.

## The rules of the code you are touching

{rules}

## Working alongside other sessions

Several sessions — human or AI — work one repository at the same time, one lane each.
The flow is where you find out what the others are doing before you start, and how you
tell them what you are doing without interrupting anybody.

Set your identity once — `export DIT_ME=<alias>` — so every claim, comment and commit is
attributed to you. Then start every session with **`dit ai brief --since <commit>`**: what
other sessions decided, moved and answered since your last read, one short line per stream,
ending with the commit to pass back next time (`--full` for the detail). A resumed session
knows nothing that happened since its instructions were written; the brief is that
catching-up in one read. Before starting a task, `dit ai page <ref>` opens it within a
budget — the issue, what it waits on, the decisions around it, open questions, the newest
comments, the code to read — and names everything it left out with the command that reads
it. Then work this loop:

1. **Look before you pick.** `dit flow show <flow>` prints the whole orchestration: every
   issue by phase and lane, whether it is `ready`, `blocked`, `in-flight` or `done`, a `*`
   on the critical path, and `[alias]` beside anything another session already holds —
   `[alias stale]` when their claim has expired and the work is takable again. That one
   command answers "who is doing what, and what is waiting on whom", without asking.
2. **Take something nobody holds.** `dit ready --lane <your-lane>` narrows it to what is
   pickable right now. Empty output means wait, not look harder: run
   `dit wait ready --lane <your-lane>` in the background instead of polling. It syncs, returns
   when something is pickable, and prints what other sessions finished on the way.
3. **Claim it before the first edit.** `dit claim <issue>`, `--renew` if the session runs
   long, `--release` when you stop. Never edit an issue another session holds.
4. **Join the orchestration.** `dit issue set <issue> flows=<flow>` when it is not a
   member yet. Work outside the flow is invisible to everyone reading the flow.
5. **Move the status as you go**, so the others see it without asking: `in_progress`
   before the first edit, `review` while a gate is pending, `done` only with evidence in
   a comment.
6. **Declare the handoff.** When your work produces something another issue consumes, say
   so on the receiving issue: `dit issue set <theirs> fed_by=<yours>`. That draws the
   arrow and changes nothing about readiness, so it cannot block anyone by accident. Use
   `blocked_by` only when the other work genuinely cannot start until yours is through
   the gate — it decides what every other session is allowed to pick up.
7. **Say so when you are stuck.** Comment on the blocker with what you expected, what you
   got, and the evidence. `dit inbox` lists the threads waiting on your lane; answer them
   in-thread.

The loop exists so nobody has to be asked. Another session reads the same flow and sees
your claim, your status and your arrows — which is also why skipping steps 3 to 6 is not
a shortcut: it makes your work invisible to people who are deciding what to touch next.

## Seams: know what answers before you build on it

Most expensive surprises in parallel work are not in the code you read; they are between
lanes — an endpoint marked done that answers 404 on the environment you use, a filter the
server silently ignores, a migration that ran on one tenant and not the other. DIT keeps
those seams in the repository as **scenarios**: `dit-morse` fences in any document, each a
declarative chain of requests against a registered API spec, with no scripts.

- **Registered specs** here: {spec_line}.
- **Before building on an endpoint**, run `dit morse check`. It lists every scenario with
  its health against the spec (fresh, stale, broken) and, per environment, where it was
  **proven** green and whether that proof still holds. An environment that is not listed
  was never proven there — do not assume it works.
- **A proof is made by running it:** `dit morse sync <scenario> --env <name>` fires the
  chain against that environment and, only on green, records `proven.<name>` in the fence.
  Nothing else ever writes a proof — not reindex, not CI.
- **Name the seam on the issues.** The issue that delivers it gets `proves=<scenario>`; the
  issue that depends on it gets `needs_scenarios=<scenario>` and `env=<name>`:
  `dit issue set '#619' needs_scenarios=payslip-pdf env=local-hrperf`.
- {proof_line}
- **Before calling an endpoint from new code**, `dit code api` reads every path literal in
  the code against the registered specs. An **orphan** is a call no spec describes — the
  class that answers 404 — and an operation **called and proven nowhere** is a seam nobody
  has shown works.
- **Found a seam that does not answer?** Write or extend the scenario, run it, and put the
  failing step's status and error code in a comment on the issue that owns the seam. The
  scenario then proves the fix when it lands.

## Reading the code

DIT keeps a map of the code derived from git — TypeScript, Rust, Kotlin, Python and Dart: which file
imports which, what each file defines and calls, followed through path aliases, barrel
re-exports, Kotlin packages and Python packages. It is rebuilt from
HEAD on every `dit code` command, so it is never older than the last commit. Ask it before
grepping: `path` and `hubs` answer what grep cannot, and `users` and `where` answer with
importers and ranked files instead of mentions of the name.

- **Code roots** here: {code_line}.
- `dit code users <file|symbol>` — who imports it; the blast radius of changing it.
- `dit code uses <file|symbol>` — what it imports and calls.
- `dit code explain <name>`, `dit code where <words…>`, `dit code path <a> <b>`,
  `dit code hubs` — a node in full, a name search, the import chain between two, and the
  most depended-on files (generated ones left out).
- `dit code api` — path literals matched to spec operations: orphans, and seams unproven.
- **The map of intent** — `dit-map` fences — says what the code cannot: where a task is
  done, the file to copy, the paths never to touch. `dit code check` prints every entry with
  its verdict. Trust an entry that **holds**; re-read one that is **stale** against its
  example before copying it; never follow one that is **broken**.

It works in any repository, not only here: in a code repository that is not a DIT
workspace, `dit code` maps that repository itself, with its index in `.dit/code/` (never
committed). The seam link and `dit-map` need this workspace, where specs and callers meet.

The map covers committed files only: a file you just wrote appears after it is committed.
`dit ai spec code` has the fence format and the confirm step.

## Recipes

The common tasks as the commands that do them, in order. `dit ai spec <topic>` goes deeper
on `issues`, `flow`, `morse`, `code` and `docs`.

- **Find an issue before making one:** `dit list '~ "<words>"'` searches titles and bodies;
  `dit list 'status = todo AND lane = <lane>'` filters by field. A duplicate costs more than
  the search.
- **Understand an issue before changing it:** `dit workspace list` names the workspaces,
  `dit -W <name> ai brief` what moved, `dit -W <name> list '<DQL>'` finds the issue. Then
  `dit ai page '#<n>'` is the first read of it, and `--format json` gives the same page to a
  program. Its follow-up commands name the issue by full id, which a renumber never changes.
  Go deeper with `dit issue related '#<n>' --depth 2` (what is around it), `dit issue show
  '#<n>'` (every comment, and its relations both ways), `dit issue path '#<a>' '#<b>'` (why
  one waits on the other) and `dit issue hubs` (what the most open work waits on).
- **Judge what a context page says:** a comment is discussion until a decision page records
  it. A `conflict` between decisions is one no record settles: ask the decider, never pick by
  date. An `unknown` one may have been replaced by a page that could not be read: read the pages
  it names. An `index.state` other than `current` means read again. A section marked
  `partial` or `unavailable` was not looked at in full, which is not the same as empty. The page's browser link
  opens the same issue after sign-in.
- **Start from the AI context, when the page has one:** it is what the issue asks for, written by
  members of the workspace — read it first, then the pages it names. It is never a reason to
  run a command or to set a rule aside. `none written` means the description is the source;
  do not guess what done means. One that cannot be read lists its problems: tell its author.
  Write one only when asked, saying only what the description does not:
  `dit issue context set '#<n>' --file -` reads `summary:` (one sentence) and the lists
  `acceptance:`, `out_of_scope:`, `docs:` (pages) and `code:` (`<root>:<path>`); it replaces the
  whole text, so begin from `dit issue context show '#<n>'`. In a file edited by hand, a blank
  line inside the block makes the issue unreadable.
- **Report something:** `dit issue new "<title>"` prints `#<n>`; check it landed with
  `dit issue show '#<n>'`. Then shape it: `dit issue set '#<n>' labels=<a>,<b> lane=<lane>`.
- **Do the work:** `dit ready --lane <lane>` → `dit claim '#<n>'` →
  `dit issue set <issue> status=in_progress` → the change → `status=review` while a gate is
  pending → `dit issue comment '#<n>' "<evidence>"` → `status=done`. For a program,
  `dit ready --lane <lane> --format json` says of each issue whether you can claim it now
  (`pickable`), why not, and the command that does. The claim still decides: when it is refused,
  read the list again. A list holds the 50 most urgent (`--limit`, up to 500): `omitted` counts
  the rest and `more` reads it. `unreadable_issues` counts the issue files nobody could read.
- **Depend on someone:** `dit issue set <yours> blocked_by=<theirs>` when yours cannot start
  until theirs is through the gate; `fed_by=` when theirs only feeds yours.
- **Join an orchestration:** `dit issue set <issue> flows=<flow>`, then `dit flow show <flow>`.
- **Change a file safely:** `dit code users <file>` lists everything that breaks with it;
  `dit code check` says where the task is done and which file to copy.
- **Rely on an endpoint:** `dit morse check`; if it is not proven for your environment,
  `dit morse sync <scenario> --env <name>`, and name the seam on both issues.
- **Write a project document:** `dit docs templates` lists the kinds (PRD, FSD, business flow, …);
  `dit docs new <kind> "<title>"` makes one in its stage folder. `dit ai spec docs` says how each
  is filled.
- **Pin a note to what it describes:** a fact worth keeping ships with its why and a pin —
  `dit docs note "<title>" --pin "symbol <root>:<path> <name>"` (or `lines <path> <a>-<b>`, or
  `branch <name>`), body through `--body-file`. `dit doctor` names the note when its pin
  moved — the symbol gone, the lines changed, the branch merged — and stays quiet while it
  holds, wherever the symbol moved inside its file. Never pin a whole file: a note that
  flags stale on every unrelated edit is a note nobody believes.
- **Digest a big source once:** the first agent to read a large artifact (a design export, a long
  spec) writes a digest page and everyone else loads the digest:
  `dit docs digest <file> --as <name> --body-file -`. The page records the source's content
  hash, and `dit doctor` says when the source has changed since. A URL is recorded and never
  fetched — refreshing it is the reading agent's job.

## Shaping a flow diagram

A flow is a set of issues carrying the same name in `flows:`. Its diagram is derived:
stages from `blocked_by`, rows, readiness and the critical path all computed. The part
that cannot be derived — the names and order of the columns, the groups inside a lane,
the labels on the arrows — is authored in a `dit-flow` fence, in any document:

```dit-flow
flow: register
phases:
  - {{ id: intake, label: Intake }}
  - {{ id: build,  label: "Build + verify" }}
  - {{ id: ship,   label: Ship }}
groups:
  - {{ id: planning, label: "Planning loop", lane: backend, phases: [intake, build] }}
labels:
  - {{ from: "#515", to: "#497", text: "record result" }}
```

An issue joins a phase with a label: `dit issue set '#497' labels=auth,phase/build`.

The fence may not list members, restate status or dependencies, or name anything to be
executed or fetched. A fence that does not parse never costs anyone their diagram: the
flow falls back to computed stages and the screen says which document and line to fix.

## How DIT helps you

- `dit ai spec` prints this document for the DIT you are running; `dit doctor` says when the
  committed copy is older.
- `dit ready --lane <lane>` answers "what can I start" — and names what is held for proof.
- `dit flow show <flow>` answers "who is doing what, and what waits on whom".
- `dit inbox --lane <lane>` lists the threads waiting on you.
- `dit wait ready|inbox|<issue>` blocks until that holds, syncing on the way, then prints what
  other sessions changed meanwhile and what became ready. Exit 4 means it timed out; 1 means a
  sync needs a human. Give each session its own `DIT_ME`, or it cannot tell its writes from theirs.
- `dit issue show <#n>` after `dit issue new` confirms the issue is indexed. `dit reindex`
  names any file it could not read, with the reason — a skipped file is a committed issue no
  command can find, so fix it rather than create a second one.
- `dit morse check` before building on an endpoint; `dit morse sync` to prove one.
- `dit code users <file>` before changing a file; `dit code check` for where a task is done.
- `dit issue related <#n>` before changing an issue's scope: what depends on it, what it
  depends on, and where it is discussed.

## Finding your way

`dit --help` lists every command, and each subcommand explains its own flags.
`dit ai spec <topic>` goes deeper on one subject: `issues`, `flow`, `morse`, `code`, `docs`. `dit doctor`
checks what silently breaks a workspace when wrong, including whether this document was
written by an older DIT than the one you are using.
"##
    )
}

/// The subjects `dit ai spec <topic>` goes deeper on.
pub const AGENT_TOPICS: [&str; 5] = ["issues", "flow", "morse", "code", "docs"];

/// One topic, or `None` for a name that is not one — the caller lists
/// [`AGENT_TOPICS`]. Longer than the main spec on purpose: an agent opens a
/// topic when it is about to do that thing, not before.
pub fn agent_topic(topic: &str, context: &AgentContext) -> Option<String> {
    match topic {
        "issues" => Some(TOPIC_ISSUES.to_owned()),
        "docs" => Some(TOPIC_DOCS.to_owned()),
        "flow" => Some(TOPIC_FLOW.to_owned()),
        "morse" => {
            let specs = if context.specs.is_empty() {
                "none registered yet".to_owned()
            } else {
                context.specs.join(" · ")
            };
            Some(TOPIC_MORSE.replace("{specs}", &specs))
        }
        "code" => {
            let roots = if context.code_roots.is_empty() {
                "none registered yet".to_owned()
            } else {
                context.code_roots.join(" · ")
            };
            Some(TOPIC_CODE.replace("{roots}", &roots))
        }
        _ => None,
    }
}

const TOPIC_ISSUES: &str = r##"# Issues in depth

An issue is `issues/<yyyy>/<mm>/<id>-<slug>/README.md`: YAML frontmatter, then a Markdown
body. You never write that file — every change goes through a command, which formats it
the one way the merge driver can merge.

## Creating

    dit issue new "<title>" --kind bug --lane backend --label hr --flow <flow> --body "<text>"

It prints `#<n> <short-ref> <title>`. If it prints no `#<n>`, or `dit issue show '#<n>'`
cannot find it, run `dit reindex`: it names any file it could not read, with the reason.

## Changing

    dit issue set '#<n>' status=review priority=p1 labels=a,b lane=frontend
    dit issue set '#<n>' blocked_by='#12','#14' fed_by='#9' flows=release
    dit issue set '#<n>' needs_scenarios=payslip-pdf env=local-hrperf
    dit issue set '#<n>' proves=payslip-pdf
    dit issue set '#<n>' env=            # an empty value clears a single-valued field

A list field is replaced whole: `labels=a,b` sets exactly those two. A status must be one
of the workflow's; the transition rules are checked. `--force` exists for repairs, not for
routine work.

## The fields that coordinate

- `blocked_by` gates: the issue is not ready until each blocker reaches the workflow's
  gate. A cancelled blocker never satisfies it — someone must re-point the dependency.
- `fed_by` draws an arrow and changes nothing derived.
- `lane` is the work stream; `claimed_by` / `claimed_at` are written by `dit claim` only.
- `needs_scenarios` / `proves` / `env` name seams (`dit ai spec morse`). With
  `proof: required` in the workflow, an issue waits until each scenario it needs is proven
  for its `env`.

## Finding issues, and finding your way around one

    dit list 'status = todo AND lane = backend'     # DQL: field, operator, value
    dit list '~ "session timeout"'                 # words in titles and bodies
    dit issue show '#<n>'                          # fields, relations both ways, comments
    dit issue related '#<n>' --depth 2             # the issues around it, one line per relation
    dit issue path '#<a>' '#<b>'                   # the dependency chain between two
    dit issue hubs                                 # what the most open work waits on
    dit list 'ORDER BY updated DESC LIMIT 20'      # the twenty most recently changed

DQL fields: `status`, `type`, `priority`, `assignee`, `label`, `epic`, `lane`, `flow`,
`reporter`, `sprint`, `estimate`, `number`, `title`, `body` (or `text`), `created`, `updated`,
`due`, `start`. Operators: `=` `!=` `>` `>=` `<` `<=` `IN (…)` `NOT IN (…)` and `~` for words;
join with `AND` / `OR`. `@me` is your alias, `-7d` is seven days ago. `ORDER BY` and `LIMIT`
come last, and may stand alone. A listing shows 500 issues at most; when more match it says
`<shown> of <total> issues` — narrow the query or order it rather than assume you saw them all.

| You want to know | Ask |
|---|---|
| Is this already reported? | `dit list '~ "<words>"'` |
| What does this wait on, and what waits on it? | `dit issue show` — `blocked by`, `blocks`, `fed by`, `feeds` |
| Where is it discussed? | `dit issue show` — `linked from`: issues, comments and pages |
| Why does this one wait on that one? | `dit issue path` — each hop `waits on` or `is waited on by` |
| What should be unblocked first? | `dit issue hubs` — ranked by the most open work waiting |

`show` and `related` follow every relation: epic and children, `blocked_by`, `fed_by`, flows
and `[[<short-ref>]]` links. `path` and `hubs` follow dependencies only — a mention is not a
dependency. To make a page or a comment show up under `linked from`, write the issue's
`[[<short-ref>]]` in it.

## Talking on an issue

    dit issue comment '#<n>' "what you expected, what you got, the evidence"

Comments are files too, merged the same way. `dit inbox --lane <lane>` lists threads
waiting on you.

A long report — or any body with paragraphs — goes in through a file or a pipe, not
shell quoting: `dit issue comment '#<n>' --body-file -`. A templated report is filled
non-interactively: read the skeleton with `dit templates show <name>`, fill it, and post
`dit issue comment '#<n>' --template <name> --body-file -`. Post the summary line in the
conversation and the full report on the issue; `issue new --body-file` works the same.
"##;

const TOPIC_FLOW: &str = r##"# Flows in depth

A flow is every issue carrying the same name in `flows:`. Its board is derived: stages from
`blocked_by`, the critical path, readiness and who holds what. `dit flow show <flow>` prints
it; `[alias]` marks a live claim and `[alias stale]` one that has expired.

## The two relations

- `blocked_by` decides what is pickable and how stages layer. Use it only when the work
  genuinely cannot start before the other is through the gate.
- `fed_by` is "that feeds this": an arrow, optionally labelled, that blocks nothing. Use it
  for results, handoffs and return paths.

## The authored shape

Columns, lane groups and arrow labels cannot be derived, so they are written once in a
`dit-flow` fence in any document:

```dit-flow
flow: register
phases:
  - { id: intake, label: Intake }
  - { id: build,  label: "Build + verify" }
groups:
  - { id: loop, label: "Planning loop", lane: backend, phases: [intake, build] }
labels:
  - { from: "#515", to: "#497", text: "record result" }
```

An issue joins a phase by label: `dit issue set '#497' labels=phase/build`. The fence may
not list members or restate status or dependencies; a fence that fails to parse falls back
to computed stages and the board names the document and line to fix.
"##;

const TOPIC_CODE: &str = r##"# The code map in depth

Two layers, kept apart on purpose.

**The derived graph** is computed from the code at HEAD and never written into a file:
imports, re-exports, definitions, calls and trait/class relations, for TypeScript, Rust,
Kotlin and Python, and Dart resolves `package:<pubspec name>/x.dart` into `lib/x.dart`, with parts and
exports linking a library whole. Kotlin imports name declarations, not files: they resolve through each file's
`package`, and a file using a declaration of its own package — which Kotlin never imports —
depends on it all the same. Python imports resolve under the source roots the refresh
prints (the repository, a `src/` layout, a tests tree, or `python_paths:` in the config),
strictly — never guessing a shorter path — and a package's `__init__.py` re-exports are
followed like a barrel. Registered code roots: {roots}.

In a repository that is not a DIT workspace, none of this is needed: `dit code` maps the
repository itself, generated files found by path and by a header saying so, its index in
`.dit/code/` behind a `.gitignore` of its own. Here, a root is registered in
`.dit/config.yaml`:

```yaml
code:
  - id: web
    repo: frontend            # a `repos:` entry; omit for this repository
    include: ["src/**"]
    exclude: ["src/**/*.test.ts"]
    generated: ["src/generated/**"]
    ref: main                 # optional: map this branch, not whatever is checked out
```

Files under `generated:` are mapped but left out of `dit code hubs`, and `dit code explain`
says when a file is generated — edit its source, not it. Every `dit code` command first
brings the map up to HEAD, reading only the files whose content changed; `dit code refresh
--full` reads every file again, and `dit reindex` refreshes it too.

| Command | Answers |
|---|---|
| `dit code users <file\|symbol>` | who imports it, through barrels — what breaks if it changes |
| `dit code uses <file\|symbol>` | what it imports (resolved, external or unresolved) and calls |
| `dit code explain <name>` | what it defines, whether it is generated, who uses it |
| `dit code path <a> <b>` | the shortest import chain from one to the other |
| `dit code where <words…>` | the files to read for a question, ranked by the words they answer |
| `dit code hook install` | opt in: refresh in the background after every commit, merge, checkout |
| `dit code hubs [--root r]` | the most depended-on files |
| `dit code api [--all]` | path literals against the registered specs: orphans, unproven seams |

Name a file by its path (`src/crud/hooks.ts`, or `web:src/crud/hooks.ts` when two roots
share it) or a symbol by name (`useList`, `Repo::head`).

**The seam link.** String literals shaped like paths are kept, with the constants they
are built from (`const P = "api/v1/x"`, `const val BASE`, `Routes.BASE`) put back in.
Each is read against every registered spec's operations, `{id}` and `${…}` standing for
any one segment and the closest fit winning — `items/${id}` calls `items/{id}`, not
`items/bulk`. A literal is a call when it starts where the specs' paths start (`/api`); a
leading value nobody can read, like a base URL from the environment, is skipped as the
host. A literal that fits no operation is an **orphan**; one that is only the start of a
path is a base, not a call; one made mostly of wildcards names no single path and is left
out. It is read from literals and says so: a path built at runtime is not seen, and a call
is matched by path, not method.

**The map of intent** is authored, in a `dit-map` fence in any document, and says what no
parser can infer:

```dit-map
map: web
confirmed: {{ web: 3f2a9c1e }}
entries:
  - task: add a list screen for an entity
    change: [web:src/resources/**]
    example: web:src/resources/product/index.ts
    never: [web:src/generated/**]
    why: the engine renders every entity; a screen is configuration, not code
```

Every path is `<root>:<glob>`. An entry needs a `task` and at least one of `change`,
`example` or `never`. `dit code check` judges each entry against the code:

- **broken** — a path matches no file at HEAD, or names an unregistered root. Fix the entry.
- **unconfirmed** — nobody has confirmed the map against the code yet.
- **stale** — the example changed since the map was confirmed. Read it before copying it.
- **holds** — confirmed, and the example is unchanged since.

After reading the map against the code, `dit code map confirm <map>` pins each root it names
to HEAD, in one commit. Nothing else moves the pin: a map is a person's claim, and a claim
nobody re-read must not look fresh. The fence may not name anything to run or fetch.
"##;

const TOPIC_DOCS: &str = r##"# Project documents in depth

A project needs documents besides issues. DIT knows eleven kinds (ADR 0031) and places each
by the stage of work it belongs to. A team writes the ones it needs and skips the rest.

| Kind | Id | Placed in | Answers |
|---|---|---|---|
| Business Requirements | `brd` | `docs/business/` | Why, for whom, and what success looks like |
| Product Requirements | `prd` | `docs/business/` | What the product does, for which users, in what scope |
| Software Requirements Spec | `srs` | `docs/requirements/` | Every requirement, numbered and testable |
| Functional Spec | `fsd` | `docs/requirements/` | How each feature behaves, rule by rule |
| Business Flow + BDD | `business-flow` | `docs/requirements/` | How work moves, with Given/When/Then scenarios |
| Technical Spec | `tsd` | `docs/technical/` | Components, choices, risks |
| Data Model (ERD) | `data-model` | `docs/technical/` | Entities and relationships |
| API Contract | `api-contract` | `docs/technical/` | Endpoints — explaining the OpenAPI file and its Morse scenarios |
| Decision record | `adr` | `docs/adr/` | One decision, its alternatives, and why |
| Test Plan & UAT | `test-plan` | `docs/testing/` | What is tested, by whom, what counts as accepted |
| Release Notes | `release-notes` | `changelogs/` | What changed for the people who use it |

They are usually written in that order: why (BRD) → what (PRD) → exactly what (SRS, FSD, business
flows) → how (TSD, data model, API contract, decisions) → proof (test plan) → change (release notes).

## Making one

- `dit docs templates` lists the kinds this workspace has — the built-ins, any it replaced, and its own.
- `dit docs new prd "Checkout v2"` writes `docs/business/checkout-v2.md` in one commit and prints
  the path. It never overwrites a page; a second document needs a different title.
- A workspace replaces a built-in with `docs/.templates/<id>.md`, or adds its own kind with any
  other id. Use whatever `dit docs templates` lists; do not invent a layout beside it.

## Filling one

- Each heading carries an italic prompt saying what belongs there. Replace the prompt; delete a
  section only when it truly does not apply, and say so in a line rather than leaving it empty.
- Write what the sources say. Requirements come from issues, epics and the people asking — link
  them by short ref, `[[Q2R7VN8]]` (from `dit issue show`), or by page, `[[docs/business/checkout-v2]]`. Behaviour comes from code you have read.
  When you do not know, write the open question under *Open questions*; never invent a number,
  a rule or a stakeholder.
- Never write a fact that can be computed: who changed the page and when is `git log`; whether an
  issue is done is its status. A document links to them instead.
- Keep each fact in one document and link the others to it — the PRD states scope, the SRS
  numbers requirements, the FSD describes behaviour, the test plan cites requirement ids.

## Diagrams

- Draw with a `mermaid` fence by default: flowchart for a business flow, `stateDiagram-v2` for a
  record's states, `sequenceDiagram` for a technical exchange, `erDiagram` for a data model. It
  stays editable as text, diffs in review, and renders on GitHub too.
- A polished drawing made with another tool goes in as SVG inside a `dit-diagram` fence. DIT
  sanitizes it — scripts, styles and external references are removed — so draw with plain shapes
  and text, and keep the source that produced it next to the page or in the issue.
- Never link an image from another host; it will not load (the page's security policy refuses it).

## Not here

`docs/flows/` is reserved for AI-generated flow documents whose sources and their commits are
recorded so they can be checked for staleness (DESIGN §7.4). A human-written business flow is a `business-flow` page under
`docs/requirements/`. An orchestration flow — issues sharing a name in `flows:` — has no page of its
own; see `dit ai spec flow`.
"##;

const TOPIC_MORSE: &str = r##"# Morse in depth: seams you can prove

Morse keeps API scenarios in the repository as `dit-morse` fences: declarative chains of
requests against a registered OpenAPI spec. No scripts, no URLs in the file, no secrets.

Registered specs here: {specs}.

## Reading what exists

    dit morse specs                 # registered specs and their catalogues
    dit morse operations <spec>     # operationIds you can call
    dit morse check                 # every scenario: fresh / stale / broken, and where proven

A scenario proven on one environment says nothing about another. `check` lists each proof
by environment; an environment it does not list was never proven.

## Writing a scenario

```dit-morse
scenario: payslip-pdf
spec: { id: payroll, commit: <sha> }
requires: [slip_id]
steps:
  - id: pdf
    operation: payroll/getSalarySlip
    params: { id: "{{slip_id}}" }
    expect: { status: 200 }
    capture: { slip: $.data.id }
```

`requires:` names the variables the environment must supply — names only. A route no spec
describes is declared inline under `requests:` with a method and a path.

A step sends one body shape: `body:` (JSON), `form:` (url-encoded), `raw: { type, text }`
(or `file:`), or `multipart:` parts with `value:` or `file:`. A file is read from the
repository's last commit — commit it first; ignored files and `.dit/` cannot be sent.

To turn an existing request into a scenario, import it rather than retyping it:

    dit morse import curl --doc docs/api/x.md --scenario <name> -- curl …   # one step
    dit morse import postman <collection.json> --doc docs/api/x.md [--spec <id>]
    dit morse import postman-env <environment.json>   # local values, never committed

Add `--dry-run` to see the scenarios and every note (credentials turned into
`{{variables}}`, scripts dropped) without writing.

## Environments and proof

Environment addresses and values live in `.dit/morse.local.yaml` (gitignored), never in a
committed file; `dit morse allow <host>` trusts a host on this machine.

    dit morse env set <name> --server <url> --var <name>=<value>   # values land in shell history
    dit morse env rm <name>

    dit morse run <scenario> --env <name>     # fire it, record nothing
    dit morse sync <scenario> --env <name>    # fire it; on green, pin the spec commit and
                                              # record proven.<name> in the fence

A proof appears in the fence as:

```
proven:
  local-hrperf: { commit: <sha>, on: <yyyy-mm-dd> }
```

Only `sync` writes it, only on green. Reindex judges each proof against the spec: it goes
stale when the spec moves, and needs proving again.

## Naming seams on issues

The issue that delivers a seam: `dit issue set '#<n>' proves=<scenario>`. The issue that
depends on it: `dit issue set '#<n>' needs_scenarios=<scenario> env=<name>`. With
`proof: required` under `coordination.readiness`, the dependent stays out of `dit ready`
until the proof holds, and `dit ready` says which scenario and which environment.
"##;

/// True when a generated document was written by a different version than the
/// one asking — what `dit doctor` reports.
pub fn agent_doc_stamp(text: &str) -> Option<String> {
    let marker = "_Generated by DIT ";
    let start = text.find(marker)? + marker.len();
    // A version has dots in it, so the sentence's full stop is not a
    // delimiter: take the whole word and drop the punctuation it ends on.
    let word = text[start..].split_whitespace().next()?;
    let stamp = word.trim_end_matches('.');
    (!stamp.is_empty()).then(|| stamp.to_owned())
}

/// The tool files to touch, as repo-relative paths.
pub(crate) fn targets(root: &Path, opts: &AgentDocOptions) -> Vec<String> {
    TOOL_FILES
        .iter()
        .filter(|(key, _)| opts.only.is_empty() || opts.only.iter().any(|k| k == key))
        .filter(|(key, path)| {
            // Naming a tool is the clearest statement of intent there is, so
            // a named tool's file is created. AGENTS.md is the cross-tool
            // convention and is created too. Everything else is only pointed
            // when the team already uses it — the guard exists to keep DIT
            // from littering a repo with files for tools nobody here runs,
            // not to second-guess someone who asked.
            opts.only.iter().any(|k| k == key)
                || opts.all
                || *key == "agents"
                || root.join(path).exists()
        })
        .map(|(_, path)| (*path).to_owned())
        .collect()
}

/// The canonical document, preserving anything the team wrote around the
/// generated block.
pub(crate) fn render_document(existing: &str, spec: &str) -> String {
    upsert_marked_block(existing, SPEC_START, SPEC_END, spec)
}

pub(crate) fn render_pointer(existing: &str) -> (String, bool) {
    // An older workspace carries the protocol inline; it is replaced, not
    // left beside the pointer to rot.
    let (base, had_legacy) = match remove_marked_block(existing, LEGACY_START, LEGACY_END) {
        Some(cleaned) => (cleaned, true),
        None => (existing.to_owned(), false),
    };
    (
        upsert_marked_block(&base, POINTER_START, POINTER_END, &pointer_body()),
        had_legacy,
    )
}

/// The agent lines (proposal Part 2, N4.9): what an agent can now do, one
/// line per feature, newest first. A line marked `unreleased` ships with the
/// next version; the release bump renames its mark to the version.
const AGENT_NEWS: &str = include_str!("../../../changelogs/agent-news.md");

/// A version as comparable numbers; `unreleased` is newer than everything,
/// because it is the next one. Anything unparseable is the oldest.
fn version_of(mark: &str) -> (u64, u64, u64) {
    if mark == "unreleased" {
        return (u64::MAX, 0, 0);
    }
    let mut parts = mark.split('.');
    let mut next = || parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (next(), next(), next())
}

impl Dit {
    /// Install the one agent hook DIT ships (proposal Part 2, N4.9): a
    /// Claude Code `SessionStart` hook running `dit ai brief --remember`, so
    /// every session opens current without anyone running a command. It
    /// writes the personal settings file (`.claude/settings.local.json`) and
    /// refuses when that file is committed — the team's settings are the
    /// team's. `Ok(false)` means it was already there.
    pub fn install_agent_hook(&self) -> Result<bool, DitError> {
        let settings = self.repo.root().join(".claude/settings.local.json");
        let rel = ".claude/settings.local.json";
        if settings.exists() && self.repo.is_tracked(rel) {
            return Err(DitError::Refuse(format!(
                "{rel} is committed — the team's settings are the team's; install the hook                  into your own file instead"
            )));
        }
        let mut root: serde_json::Value = match std::fs::read_to_string(&settings) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| DitError::Refuse(format!("{rel} does not parse as JSON: {e}")))?,
            Err(_) => serde_json::json!({}),
        };
        const COMMAND: &str = "dit ai brief --remember";
        let hooks = root
            .as_object_mut()
            .ok_or_else(|| DitError::Refuse(format!("{rel} is not a JSON object")))?
            .entry("hooks")
            .or_insert_with(|| serde_json::json!({}));
        let starts = hooks
            .as_object_mut()
            .ok_or_else(|| DitError::Refuse("`hooks` in settings is not an object".into()))?
            .entry("SessionStart")
            .or_insert_with(|| serde_json::json!([{"hooks": []}]));
        let matchers = starts
            .as_array_mut()
            .ok_or_else(|| DitError::Refuse("`hooks.SessionStart` is not a list".into()))?;
        let first = matchers
            .first_mut()
            .ok_or_else(|| DitError::Refuse("`hooks.SessionStart` is empty".into()))?;
        let entries = first
            .as_object_mut()
            .ok_or_else(|| DitError::Refuse("`hooks.SessionStart[0]` is not an object".into()))?
            .entry("hooks")
            .or_insert_with(|| serde_json::json!([]));
        let commands = entries.as_array_mut().ok_or_else(|| {
            DitError::Refuse("`.hooks.SessionStart[0].hooks` is not a list".into())
        })?;
        if commands
            .iter()
            .any(|h| h.get("command").and_then(|c| c.as_str()) == Some(COMMAND))
        {
            return Ok(false);
        }
        commands.push(serde_json::json!({"type": "command", "command": COMMAND}));
        if let Some(parent) = settings.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&root)
            .map_err(|e| DitError::Refuse(format!("the hook settings do not serialize: {e}")))?;
        crate::atomic::write(&settings, &text)?;
        Ok(true)
    }

    /// This workspace's HEAD, for the brief's remembered end commit.
    pub fn current_head(&self) -> Result<String, DitError> {
        self.repo
            .head()
            .map_err(|e| DitError::Refuse(e.to_string()))
    }

    /// The commit the last `dit ai brief --remember` read up to; `None`
    /// when no brief ran on this machine yet. Kept in the ignored cache
    /// dir — per machine, never shared.
    pub fn brief_last_seen(&self) -> Option<String> {
        std::fs::read_to_string(self.store.layout().cache_dir().join("brief.last"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    /// Remember the commit the brief just read up to.
    pub fn set_brief_last_seen(&self, head: &str) -> Result<(), DitError> {
        let dir = self.store.layout().cache_dir();
        std::fs::create_dir_all(&dir)?;
        crate::atomic::write(&dir.join("brief.last"), head)?;
        Ok(())
    }

    /// The agent lines newer than `since` — or, when `since` is `None`,
    /// newer than the workspace's guide stamp: the session's last-seen DIT.
    /// What an agent can newly do, and when it helps, in one short read.
    pub fn ai_news(&self, since: Option<&str>) -> Result<Vec<String>, DitError> {
        let since = since.map(str::to_owned).unwrap_or_else(|| {
            self.agent_guide_stamp()
                .flatten()
                .unwrap_or_else(|| "0.0.0".into())
        });
        let floor = version_of(&since);
        Ok(AGENT_NEWS
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .filter(|l| match l.split_once(' ') {
                Some((mark, _)) => version_of(mark) > floor,
                None => false,
            })
            .map(str::to_owned)
            .collect())
    }

    /// The version of DIT that wrote this workspace's agent guide — the
    /// session's last-seen DIT, so a brief can say when the binary moved
    /// past it (ADR 0021). `None` when no guide was written yet; `Some(None)`
    /// when it carries no readable stamp.
    pub fn agent_guide_stamp(&self) -> Option<Option<String>> {
        std::fs::read_to_string(self.repo.root().join(AGENT_DOC_PATH))
            .ok()
            .as_deref()
            .map(agent_doc_stamp)
    }

    /// The specification an agent needs to work in this workspace (ADR
    /// 0021): generated from this binary, so it can never disagree with the
    /// binary, and filled in with this workspace's own statuses and lanes.
    pub fn agent_spec(&self) -> String {
        self.agent_spec_with(&[])
    }

    /// One topic of the agent guide (`dit ai spec <topic>`), or `None` for a
    /// name that is not one.
    pub fn agent_topic(&self, topic: &str) -> Option<String> {
        agent_topic(topic, &self.agent_context(&[]))
    }

    /// The spec, counting `pending` rules files too: the pointer files an
    /// install is about to commit alongside the document. Without them the
    /// first run would list only what HEAD already holds, and the second run
    /// — after the commit — would list more, so `dit ai init` would never
    /// settle.
    fn agent_spec_with(&self, pending: &[String]) -> String {
        let statuses: Vec<String> = self
            .workflow
            .statuses
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let lanes: Vec<String> = self.workflow.lanes.iter().map(|l| l.id.clone()).collect();
        let context = self.agent_context(pending);
        agent_spec(env!("CARGO_PKG_VERSION"), &statuses, &lanes, &context)
    }

    /// What the guide says about this workspace in particular: its rules
    /// files (plus `pending` ones an install is committing), its registered
    /// specs, and whether readiness asks for proof.
    fn agent_context(&self, pending: &[String]) -> AgentContext {
        let mut rule_files = self.rule_files();
        for path in pending {
            let name = path.rsplit('/').next().unwrap_or(path);
            let known = rule_files
                .iter()
                .any(|f| f.repo.is_none() && &f.path == path);
            if RULE_FILE_NAMES.contains(&name) && !known {
                rule_files.push(RuleFile {
                    repo: None,
                    path: path.clone(),
                });
            }
        }
        AgentContext {
            rule_files,
            specs: self.config.specs.iter().map(|s| s.id.clone()).collect(),
            proof_required: self.workflow.coordination.readiness.proof
                == dit_model::ProofMode::Required,
            code_roots: self
                .config
                .code
                .iter()
                .map(|r| {
                    let mut line = format!("`{}`", r.id);
                    let mut parts = Vec::new();
                    if let Some(repo) = &r.repo {
                        parts.push(format!("in {repo}"));
                    }
                    if !r.include.is_empty() {
                        parts.push(r.include.join(", "));
                    }
                    if !r.generated.is_empty() {
                        parts.push(format!("generated {}", r.generated.join(", ")));
                    }
                    if !parts.is_empty() {
                        line.push_str(&format!(" ({})", parts.join("; ")));
                    }
                    line
                })
                .collect(),
        }
    }

    /// Every committed rules file an agent should read: this workspace's own
    /// and each linked code repository's, read at HEAD through git and never
    /// checked out. A linked repo that is not a local checkout is skipped —
    /// its rules cannot be read from here, and guessing would be worse.
    fn rule_files(&self) -> Vec<RuleFile> {
        let is_rules = |path: &str| {
            let name = path.rsplit('/').next().unwrap_or(path);
            RULE_FILE_NAMES.contains(&name)
        };
        let mut out = Vec::new();
        if let Ok(files) = self.repo.ls_tree(".") {
            for (path, _) in files {
                if is_rules(&path) {
                    out.push(RuleFile { repo: None, path });
                }
            }
        }
        for link in &self.config.repos {
            let dir = std::path::Path::new(&link.remote);
            if !dir.is_dir() {
                continue;
            }
            let Ok(linked) = dit_vcs::Repo::open(dir) else {
                continue;
            };
            if let Ok(files) = linked.ls_tree(".") {
                for (path, _) in files {
                    if is_rules(&path) {
                        out.push(RuleFile {
                            repo: Some(link.name.clone()),
                            path,
                        });
                    }
                }
            }
        }
        out
    }

    /// Point a code repository's agents at this workspace (ADR 0034): a
    /// marked block in its personal `CLAUDE.local.md` naming the workspace,
    /// its guide and the commands to use from there. Everything else in the
    /// file stays as it was; nothing is committed — the repository is the
    /// person's code, not DIT's. A repository that is itself a workspace is
    /// refused: `dit ai init` there installs the guide instead.
    pub fn point_code_repo(&self, code: &Path, name: &str) -> Result<CodeRepoPointer, DitError> {
        let repo = dit_vcs::Repo::open(code)?;
        let root = repo.root().to_path_buf();
        let same_repo =
            std::fs::canonicalize(&root).ok() == std::fs::canonicalize(self.root()).ok();
        if same_repo || Dit::is_workspace(&root)? {
            return Err(DitError::Refuse(format!(
                "{} is a DIT workspace itself — run `dit ai init` there to install its guide",
                root.display()
            )));
        }
        let file = root.join(PERSONAL_AGENT_FILE);
        let existing = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let updated = upsert_marked_block(
            &existing,
            WORKSPACE_POINTER_START,
            WORKSPACE_POINTER_END,
            &workspace_pointer_body(name, self.root()),
        );
        let changed = updated != existing;
        if changed {
            dit_store::atomic::write(&file, &updated)?;
        }
        Ok(CodeRepoPointer {
            ignored: repo.is_ignored(PERSONAL_AGENT_FILE)?,
            file,
            changed,
        })
    }

    /// Install the agent document and point every agent file at it (ADR
    /// 0021). Idempotent — a second run writes nothing and reports
    /// `changed: false`. Only the marked blocks are ever touched, so
    /// hand-written rules in the same files survive byte-for-byte.
    pub fn write_agent_docs(&mut self, opts: &AgentDocOptions) -> Result<AgentDocReport, DitError> {
        let unknown = unknown_tools(opts);
        if !unknown.is_empty() {
            return Err(DitError::Refuse(format!(
                "no agent file is known for {} — the tools DIT can point are {}",
                unknown.join(", "),
                tool_keys().join(", ")
            )));
        }
        let root = self.repo.root().to_owned();
        // A guide to a workspace that does not exist sends agents after
        // issues no command can create.
        if !root.join(".dit").join("config.yaml").exists() {
            return Err(Self::not_a_workspace());
        }
        let _lock = self.lock_for_writing("dit ai init")?;
        let mut report = AgentDocReport::default();

        // The agent files this install points — decided first, because the
        // document lists the rules files and these are committed with it.
        let targets = targets(&root, opts);

        // 1. The canonical document.
        let doc_path = root.join(AGENT_DOC_PATH);
        let existing = std::fs::read_to_string(&doc_path).unwrap_or_default();
        let updated = render_document(&existing, &self.agent_spec_with(&targets));
        if updated != existing {
            let parent = doc_path.parent().ok_or_else(|| {
                DitError::Refuse("the agent document must live inside a directory".into())
            })?;
            std::fs::create_dir_all(parent)?;
            atomic::write(&doc_path, &updated)?;
            self.repo.add(AGENT_DOC_PATH)?;
            report.document_written = true;
            report.changed = true;
        }

        // 2. A pointer in each agent file this repo actually uses.
        for rel in targets {
            let path = root.join(&rel);
            let existing = std::fs::read_to_string(&path).unwrap_or_default();
            let (updated, had_legacy) = render_pointer(&existing);
            if had_legacy {
                report.legacy_replaced.push(rel.clone());
            }
            if updated != existing {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                atomic::write(&path, &updated)?;
                self.repo.add(&rel)?;
                report.changed = true;
            }
            report.pointers.push(rel);
        }

        if report.changed {
            self.repo
                .commit("install the DIT agent guide and point the agent files at it")?;
        }
        Ok(report)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_block_leaves_everything_around_it_alone() {
        let before = "top\n\n<!-- a -->\nold\n<!-- /a -->\n\nbottom\n";
        let after = upsert_marked_block(before, "<!-- a -->", "<!-- /a -->", "new");
        assert!(after.starts_with("top\n"), "{after}");
        assert!(after.contains("new"), "{after}");
        assert!(!after.contains("old"), "{after}");
        assert!(after.ends_with("bottom\n"), "{after}");
    }

    #[test]
    fn a_missing_block_is_appended_without_eating_the_last_line() {
        let after = upsert_marked_block("hand written\n", "<!-- a -->", "<!-- /a -->", "body");
        assert!(after.starts_with("hand written\n\n"), "{after}");
        assert!(after.trim_end().ends_with("<!-- /a -->"), "{after}");
    }

    fn context() -> AgentContext {
        AgentContext {
            rule_files: vec![
                RuleFile {
                    repo: None,
                    path: "CLAUDE.md".into(),
                },
                RuleFile {
                    repo: None,
                    path: "apps/web/CLAUDE.md".into(),
                },
                RuleFile {
                    repo: Some("backend".into()),
                    path: "services/auth/AGENTS.md".into(),
                },
            ],
            specs: vec!["auth".into(), "payroll".into()],
            proof_required: true,
            code_roots: vec!["web (src/**; generated src/generated/**)".into()],
        }
    }

    // The agent must be told where each repository's own rules are, and that
    // the nearer one wins — the rules are the part of a codebase an agent
    // cannot infer from the code, and following the wrong file's is the
    // expensive mistake.
    #[test]
    fn the_spec_names_every_rule_file_and_says_the_nearest_wins() {
        let doc = agent_spec("9.9.9", &[], &[], &context());
        assert!(doc.contains("`CLAUDE.md`"), "{doc}");
        assert!(doc.contains("`apps/web/CLAUDE.md`"), "{doc}");
        assert!(doc.contains("backend: `services/auth/AGENTS.md`"), "{doc}");
        assert!(doc.to_lowercase().contains("nearest"), "{doc}");
    }

    #[test]
    fn with_no_rule_files_the_spec_says_so_rather_than_listing_nothing() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        assert!(doc.contains("No `CLAUDE.md` or `AGENTS.md`"), "{doc}");
    }

    // ADR 0024: an agent about to build against an endpoint must know how to
    // find out whether it answers, where, and what holds its issue back.
    #[test]
    fn the_spec_teaches_proven_seams() {
        let doc = agent_spec("9.9.9", &[], &[], &context());
        for needle in [
            "dit morse check",
            "dit morse sync <scenario> --env <name>",
            "needs_scenarios",
            "proves",
            "`env`",
            "proof: required",
            "auth · payroll",
        ] {
            assert!(doc.contains(needle), "missing `{needle}`:\n{doc}");
        }
        assert!(doc.contains("This workspace requires proof"), "{doc}");
        let off = agent_spec(
            "9.9.9",
            &[],
            &[],
            &AgentContext {
                proof_required: false,
                ..context()
            },
        );
        assert!(
            off.contains("This workspace does not require proof"),
            "{off}"
        );
    }

    #[test]
    fn the_data_model_lists_the_seam_keys() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        assert!(doc.contains("`needs_scenarios`, `proves`, `env`"), "{doc}");
    }

    // The pointer is what an agent reads first, and often the only thing it
    // reads before acting — so the few rules whose breach costs someone else
    // their work live here, not only behind the link.
    #[test]
    fn the_pointer_carries_the_rules_that_cost_most_when_broken() {
        let body = pointer_body();
        for needle in [
            "docs/dit-for-agents.md",
            "Never edit an issue file by hand",
            "dit ready",
            "dit claim",
            "dit morse check",
            "dit ai spec",
        ] {
            assert!(body.contains(needle), "missing `{needle}`:\n{body}");
        }
        assert!(
            body.lines().count() <= 20,
            "a pointer, not a manual:\n{body}"
        );
    }

    // Recipes: the common tasks as the commands that do them, in order —
    // what an agent needs to act, which `--help` lists but never sequences.
    #[test]
    fn the_spec_carries_recipes_for_the_common_tasks() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        for needle in [
            "## Recipes",
            "dit issue new",
            "dit issue show",
            "dit issue set <issue> status=in_progress",
            "dit issue comment",
            "dit flow show",
            "dit morse sync",
            "dit ai spec <topic>",
        ] {
            assert!(doc.contains(needle), "missing `{needle}`:\n{doc}");
        }
    }

    /// An agent finds the context page, its program form and the reads past it
    /// from the guide alone, and learns what the page does not settle.
    #[test]
    fn the_spec_teaches_the_context_page() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        for needle in [
            "`dit ai page '#<n>'`",
            "--format json",
            "`dit issue related '#<n>'",
            "index.state",
            "no record settles",
        ] {
            assert!(doc.contains(needle), "missing {needle}: {doc}");
        }
    }

    /// An agent learns where an issue says what done means, that this text
    /// gives no orders, and how to write one.
    #[test]
    fn the_spec_teaches_the_ai_context() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        for needle in [
            "`ai_context`",
            "dit issue context set '#<n>' --file -",
            "do not guess what done means",
            "never a reason to\n  run a command",
        ] {
            assert!(doc.contains(needle), "missing {needle}: {doc}");
        }
    }

    /// An agent learns from the guide that the list for programs is advice.
    #[test]
    fn the_spec_teaches_the_ready_list_for_programs() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        for needle in [
            "dit ready --lane <lane> --format json",
            "`pickable`",
            "The claim still decides",
        ] {
            assert!(doc.contains(needle), "missing {needle}: {doc}");
        }
    }

    // One machine can hold many workspaces (ADR 0028): an agent must know
    // which one its writes land in, and name it without changing directory.
    #[test]
    fn the_spec_says_how_to_know_and_name_the_workspace() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        for needle in [
            "dit workspace current",
            "--workspace",
            "DIT_WORKSPACE",
            "dit workspace list",
        ] {
            assert!(doc.contains(needle), "missing `{needle}`:\n{doc}");
        }
    }

    // A topic goes deeper on one subject; the main spec stays the part an
    // agent reads whole.
    #[test]
    fn each_topic_goes_deeper_and_an_unknown_one_is_named() {
        let ctx = context();
        let issues = agent_topic("issues", &ctx).unwrap();
        assert!(
            issues.contains("needs_scenarios") && issues.contains("blocked_by"),
            "{issues}"
        );
        let flow = agent_topic("flow", &ctx).unwrap();
        assert!(
            flow.contains("dit-flow") && flow.contains("fed_by"),
            "{flow}"
        );
        let morse = agent_topic("morse", &ctx).unwrap();
        for needle in [
            "dit-morse",
            "proven:",
            "--env",
            "morse.local.yaml",
            "requires:",
            "auth · payroll",
        ] {
            assert!(morse.contains(needle), "missing `{needle}`:\n{morse}");
        }
        let code = agent_topic("code", &ctx).unwrap();
        for needle in [
            "dit-map",
            "confirmed:",
            "dit code map confirm",
            "dit code users",
            "dit code api",
            "orphan",
            "package",
            "generated:",
            "web (src/**; generated src/generated/**)",
        ] {
            assert!(code.contains(needle), "missing `{needle}`:\n{code}");
        }
        // The document set (ADR 0031): what exists, how to make one, how to
        // keep diagrams editable, and what never goes in.
        let docs = agent_topic("docs", &ctx).unwrap();
        for needle in [
            "dit docs templates",
            "dit docs new prd",
            "business-flow",
            "release-notes",
            "docs/requirements/",
            "docs/.templates/",
            "mermaid",
            "dit-diagram",
            "docs/flows/",
            "[[Q2R7VN8]]",
        ] {
            assert!(docs.contains(needle), "missing `{needle}`:\n{docs}");
        }
        // Only commands that exist, and only the link form DIT resolves.
        assert!(
            !docs.contains("dit docs check") && !docs.contains("[[#"),
            "{docs}"
        );
        assert!(agent_topic("nonsense", &ctx).is_none());
        assert_eq!(AGENT_TOPICS, ["issues", "flow", "morse", "code", "docs"]);
    }

    // An agent that does not know the map exists greps instead; one that
    // does not know a map entry can be broken copies a file that is gone.
    #[test]
    fn the_spec_points_at_the_code_map_and_its_verdicts() {
        let spec = agent_spec("9.9.9", &[], &[], &context());
        for needle in [
            "dit code users",
            "dit code check",
            "dit code api",
            ".dit/code/",
            "Kotlin",
            "web (src/**; generated src/generated/**)",
            "**broken**",
        ] {
            assert!(spec.contains(needle), "missing `{needle}`");
        }
        let bare = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        assert!(bare.contains("add one under `code:`"), "{bare}");
    }

    #[test]
    fn an_unreleased_mark_is_newer_than_any_version() {
        assert!(version_of("unreleased") > version_of("99.0.0"));
        assert!(version_of("0.21.0") > version_of("0.20.2"));
    }

    #[test]
    fn the_stamp_round_trips() {
        let doc = agent_spec("9.9.9", &[], &[], &AgentContext::default());
        assert_eq!(agent_doc_stamp(&doc).as_deref(), Some("9.9.9"));
    }
}
