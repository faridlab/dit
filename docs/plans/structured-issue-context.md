# Plan: a structured, navigable issue context

**Status:** accepted 2026-12-29 · **Decision:** [ADR 0039](../adr/0039-structured-issue-context.md)

`dit ai page <ref>` becomes one projection of an issue with two renderers: the text people read
today, and a versioned JSON document for integrations. The projection names every pointer with
a typed locator, says which commit it describes, and counts what it left out. A second, separate
change gives `dit ready` a JSON form.

This document is the implementation spec. File and line references are to the source at commit
`d4e87c2`.

## 1. Summary of decisions

| | Decision |
| --- | --- |
| **Shape** | `Dit::issue_context(&ContextRequest) -> IssueContext`, rendered by `to_text()` and `to_json()`. |
| **Old signature** | `Dit::ai_page(&self, reference: &str, budget: usize) -> Result<String, DitError>` stays and returns the text form. |
| **CLI** | `dit ai page <ref> [--budget N] [--format text\|json]`. Text is the default. JSON is compact, one line. |
| **Schema** | `schema: "dit.issue-context"`, `version: 1`. Unknown keys and sections are ignored by readers. |
| **Reference** | Resolved with `Dit::resolve` (ADR 0018). An ambiguous reference is refused. |
| **Revision** | The index's `state` watermark, checked before and after the read and against `HEAD`. |
| **Not current** | `issue_context_current` catches up and retries, 3 attempts, then `DitError::NotCurrent` (CLI exit 3). |
| **Budget** | Tokens = compact JSON bytes of an item / 4, rounded up. Covers section content only. Min 0, default 3000, max 20000. Hard cap 262144 bytes per rendered answer. |
| **Commands** | Built from constants, the workspace name, full ids, validated paths, filtered words. POSIX single-quoted. |
| **Dependencies** | No new crate, no new cross-crate edge, no index schema change. |

Crates touched: `dit-model` (one pure function), `dit-parse` (one pure function), `dit-core`,
`dit-cli`. `dit-server` and `apps/web` are not changed, except one web test that pins the
permalink shape.

## 2. What the source does today

Each row was checked in the source; the rows marked *run* were also reproduced with
`dit 0.21.0` in a throwaway workspace (outputs are in ADR 0039, Verification).

| Area | Today | Where |
| --- | --- | --- |
| Reference | `self.get(reference)`: first hit on a shared number | `crates/dit-core/src/page.rs:26`; `issues.rs:79-86` |
| Header | An unnumbered issue prints a bare `#` | `page.rs:44-50` |
| Blockers | Missing blocker skipped; any exit status hidden, so a cancelled blocker disappears (*run*) | `page.rs:56-61` |
| Blocker handle | Unnumbered blocker prints nothing where the handle goes | `page.rs:65-69` |
| Decisions | Backlinks and outgoing links are appended to one list with no dedupe (*run*) | `page.rs:85-108` |
| Page names | A target is a page only if `read_doc` accepts it, which needs `.md` (*run*) | `page.rs:95-100`, `:210-221`; `docs.rs:93-104` |
| Page text | Read from the working tree, not from a commit | `docs.rs:93-104` |
| Comments | Not read at all (*run*) | `page.rs` (no call to `comments`) |
| Code hints | Title words longer than 3 bytes, `code_where(&words, 5)`; no root state | `page.rs:111-121` |
| Budget | Header always spent; sections cut whole; `tokens()` rounds down | `page.rs:15-17`, `:51-52`, `:142-158` |
| Retry line | `dit ai page {reference} --budget {budget * 2}`: unquoted, unchecked multiply (*run*) | `page.rs:200-205` |
| Format | No `--format` (*run*) | `crates/dit-cli/src/cli.rs:341-348` |
| `dit ready` | `ready(lane, until)` then `unproven(lane)` with the configured gate (*run*) | `crates/dit-cli/src/commands/coordination.rs:177-183`; `crates/dit-core/src/coordination.rs:308-315` |
| Claim guard | Always the configured gate, no proof check | `coordination.rs:455` |

## 3. What the index can prove about freshness

Facts, from the source:

1. The index keeps a `state` watermark: the commit its state tier (issues, comments, links,
   flow shapes, releases) was brought to (`crates/dit-index/src/state.rs:9-27`).
2. A state rebuild wipes, refills and sets that watermark inside one index transaction
   (`crates/dit-core/src/maintenance.rs:611-616`, `:759`). Another connection sees the old
   index or the new one, never a mix.
3. A write through `Transaction` commits to git first (`crates/dit-core/src/lib.rs:503`),
   then updates index rows one statement at a time, and moves the watermark last, only from
   the previous head (`lib.rs:505`, `:546-626`, `:621-625`). During that window another
   process can read rows of the new commit under the old watermark.
4. `Dit::open` catches the index up (`lib.rs:211`); a long-lived `Dit` relies on the watcher.
5. The history tier has its own `events` watermark (`maintenance.rs:618-624`). The projection
   does not read `field_events`.
6. The code map is refreshed separately (`crates/dit-core/src/code.rs:355`) and follows other
   repositories. `workflow.yaml` and `config.yaml` are read from the working tree at open
   (`lib.rs:313-341`).

From 2 and 3: if the watermark read **before** the content equals the watermark read **after**
it, and equals `HEAD` read **last**, every row read belongs to that commit. A rebuild in the
window either changes the watermark or rebuilds the same commit. A write in the window moved
`HEAD` before it touched a row. No index change is needed to make this claim.

What the revision does not cover is said in the JSON documentation: code hints, and the
workflow and config in memory.

### 3.1 The observation helper

In `crates/dit-core/src/maintenance.rs`:

```rust
/// Where the index stood while a read ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSnapshot {
    pub state: IndexState,
    /// The commit the state tier matched before the read began.
    pub revision: Option<String>,
    /// The repository's HEAD after the read ended.
    pub head: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexState { Current, Behind, Rebasing, Unindexed }   // "current" | "behind" | "rebasing" | "unindexed"

impl Dit {
    /// Run a read and say which commit it describes. The closure is given the
    /// revision, so it can read committed pages at exactly that commit.
    pub(crate) fn observed<T>(
        &self,
        read: impl FnOnce(Option<&str>) -> Result<T, DitError>,
    ) -> Result<(T, IndexSnapshot), DitError>;
}
```

Order inside `observed`: `before = index.watermark("state")`; run `read(before)`;
`after = index.watermark("state")`; `head = repo.head().ok()`;
`rebasing = repo.rebase_in_progress()` (`crates/dit-vcs/src/git.rs:765`). State:

| Condition, first match wins | State |
| --- | --- |
| `rebasing` | `rebasing` |
| `before` is `None` | `unindexed` |
| `before == after` and `before == head` | `current` |
| otherwise | `behind` |

### 3.2 The settled read

```rust
pub const CURRENT_ATTEMPTS: usize = 3;
const CURRENT_PAUSE: Duration = Duration::from_millis(200);

impl Dit {
    /// The context of one issue, from an index that matches HEAD.
    pub fn issue_context_current(&mut self, request: &ContextRequest) -> Result<IssueContext, DitError>;
}
```

Loop up to `CURRENT_ATTEMPTS` times: sleep `CURRENT_PAUSE` before every attempt but the first;
`self.catch_up()?`; `let ctx = self.issue_context(request)?`; return it when
`ctx.index.state == IndexState::Current`. After the last attempt return

```rust
/// The index could not be brought to HEAD. Retry; nothing is wrong with the request.
#[error("the index does not match HEAD yet ({state}: indexed {indexed}, HEAD {head}) — retry \
         shortly; if it persists run `dit reindex`, or finish the rebase `dit sync` stopped on")]
NotCurrent { state: String, indexed: String, head: String },
```

`indexed` and `head` are the first 12 characters, or `none`. `crates/dit-cli/src/main.rs:30`
maps `NotCurrent` to exit code 3, the code `Busy` already has ("try again"). `dit-server`
needs no change: its error mapping has a fallback arm (`crates/dit-server/src/error.rs:112`).

Clients compare two answers by `index.revision`: equal revisions mean the same issues,
comments, links and decision pages. A client refreshes by asking again; there is no
conditional request in version 1.

`ready_list` in section 9 needs the same loop. It is written inside `issue_context_current`
until then; the change that adds `ready_list` extracts it.

## 4. Rust types and where they live

| File | Holds |
| --- | --- |
| `crates/dit-model/src/readiness.rs` | `BlockerState`, `blocker_state` (pure) |
| `crates/dit-parse/src/links.rs` | `links_under_heading` (pure) |
| `crates/dit-core/src/followup.rs` (new) | `FollowUp`, `shell_quote` |
| `crates/dit-core/src/maintenance.rs` | `IndexSnapshot`, `IndexState`, `observed`, `index_snapshot` |
| `crates/dit-core/src/error.rs` | `DitError::NotCurrent` |
| `crates/dit-core/src/page/mod.rs` (was `page.rs`) | request, projection types, constants, `issue_context`, `issue_context_current`, `ai_page`, the budget spender |
| `crates/dit-core/src/page/decisions.rs` (new) | reading pages at a revision, dedupe, supersession, conflicts |
| `crates/dit-core/src/page/render.rs` (new) | `IssueContext::to_text`, `IssueContext::to_json` |
| `crates/dit-core/src/coordination.rs` | `readiness_of`, `unanswered` (extracted helpers) |
| `crates/dit-core/src/lib.rs` | `pub use` of the new public names |
| `crates/dit-cli/src/cli.rs`, `commands/ai.rs`, `commands/mod.rs`, `main.rs` | the flag, the output, the workspace name, exit 3 |

Tests for the projection go in a new `crates/dit-core/tests/core/page.rs` (add `mod page;` to
`tests/core/main.rs`). Move `the_context_page_reads_within_a_budget_and_names_its_cuts` there
from `tests/core/agent.rs`.

`dit-core` has `serde_json` but not `serde` (`crates/dit-core/Cargo.toml`). The JSON renderer
builds `serde_json::Value` with `json!`. Do not add `serde` derives to `dit-core`.

### 4.1 Public types

```rust
pub const CONTEXT_SCHEMA: &str = "dit.issue-context";
pub const CONTEXT_VERSION: u32 = 1;
pub const MIN_BUDGET: usize = 0;
pub const DEFAULT_BUDGET: usize = 3_000;
pub const MAX_BUDGET: usize = 20_000;
pub const MAX_CONTEXT_BYTES: usize = 262_144;

pub struct ContextRequest {
    pub reference: String,
    pub budget: usize,
    /// The name delivery serves this workspace under (`-W <name>`, `/w/<name>/`).
    pub workspace: Option<String>,
    /// The public origin of a server, e.g. `https://dit.example.com`. `None` on the CLI.
    pub base_url: Option<String>,
    /// The reader's clock, for claim liveness.
    pub now: OffsetDateTime,
}
impl ContextRequest {
    /// `workspace` and `base_url` empty, `now` the current time.
    pub fn new(reference: &str, budget: usize) -> ContextRequest;
}

pub enum Locator {
    Issue { id: IssueId },
    Doc { path: String },
    Comment { id: IssueId, issue: IssueId },
    Code { root: String, path: String, symbol: Option<String>, line: Option<u32> },
}
pub enum Unreachable { Missing, Unreadable, NotIndexed, Confined, NotRegistered }
pub struct Pointer { pub locator: Locator, pub unreachable: Option<Unreachable> }

pub enum Availability { Complete, Partial, Omitted, Unavailable }
pub struct Section<T> {
    pub reason: Option<&'static str>,   // set only when unavailable
    pub total: Option<usize>,           // None only when unavailable
    pub items: Vec<T>,                  // what is shown
    pub omitted_budget: usize,
    pub omitted_limit: usize,
    pub more: Vec<FollowUp>,
}
impl<T> Section<T> { pub fn availability(&self) -> Availability; }

pub struct IssueContext {
    pub workspace: Option<String>,
    pub index: IndexSnapshot,
    pub issue: ContextIssue,
    pub readiness: ContextReadiness,
    pub budget: BudgetReport,
    pub blockers: Section<BlockerItem>,
    pub decisions: Section<DecisionItem>,
    pub conflicts: Vec<DecisionConflict>,
    pub questions: Section<QuestionItem>,
    pub comments: Section<CommentItem>,
    pub body: BodySection,
    pub related: Section<RelatedItem>,
    pub unresolved_links: usize,
    pub code: Section<CodeItem>,
    pub code_roots: Vec<CodeRootState>,
}
impl IssueContext {
    pub fn to_text(&self) -> Result<String, DitError>;
    pub fn to_json(&self) -> Result<serde_json::Value, DitError>;
}
```

The item types carry what the JSON tables of section 5 need, typed rather than flattened: a
blocker holds `found: Option<BlockerFacts>` (`None` when it is not in the index), a code hint is
an enum with one variant per `basis`, and readiness holds `dit_model::Readiness`. The renderer
fills the keys a variant does not have with `null`. Each item type implements a private trait

```rust
trait Entry { fn json(&self) -> serde_json::Value; fn text(&self) -> String; }
```

It has six implementors, so the "no trait with one implementor" rule holds.

`availability()`: `Unavailable` when `total` is `None`; `Complete` when `items.len() == total`
(this includes 0 of 0); `Omitted` when `items` is empty; otherwise `Partial`.

Both renderers return `Err(DitError::Refuse("the context is larger than 262144 bytes — lower
--budget"))` if the rendered string would exceed `MAX_CONTEXT_BYTES`. Section 7 shows the bound
keeps this unreachable; the check is there so a future field cannot break the published cap
silently.

### 4.2 `ai_page` and its callers

```rust
pub fn ai_page(&self, reference: &str, budget: usize) -> Result<String, DitError> {
    self.issue_context(&ContextRequest::new(reference, budget.min(MAX_BUDGET)))?.to_text()
}
```

The signature is unchanged. It clamps instead of refusing, so a caller passing a large number
keeps working. It does not retry (`&self`); when the index is not current the text says so on
its third line. The only callers today are the CLI (`commands/ai.rs:55`) and two tests
(`tests/core/agent.rs:443`, `:461`).

### 4.3 Follow-up commands

`crates/dit-core/src/followup.rs`:

```rust
/// A command a reader can run next, as an argument list. Built by DIT from
/// constants, validated names and ids; never copied from workspace content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp { pub argv: Vec<String> }
impl FollowUp {
    /// `dit [-W <workspace>] <rest…>`.
    pub fn dit(workspace: Option<&str>, rest: &[&str]) -> FollowUp;
    /// The command as one POSIX shell line.
    pub fn shell(&self) -> String;
}
/// One argument as a POSIX shell word.
fn shell_quote(arg: &str) -> String;
```

`shell_quote`: when `arg` is not empty and every byte is in `A-Z a-z 0-9 _ @ % + = : , . / -`,
return it unchanged. Otherwise return `'` + `arg` with every `'` replaced by `'\''` + `'`. The
empty string becomes `''`. `shell()` joins the quoted arguments with one space.

What may enter an `argv`:

| Value | Why it is safe |
| --- | --- |
| The words `dit`, `-W`, `ai`, `page`, `issue`, `context`, `show`, `related`, `code`, `where`, `refresh`, `--budget`, `--depth`, `2` | constants |
| The workspace name | `[a-z][a-z0-9_-]{0,47}` (`crates/dit-core/src/registry.rs:63-77`); quoted anyway |
| A full issue id | 26 Crockford characters |
| A budget | an integer |
| Search words | output of `search_terms` (`code.rs:308-318`): alphanumerics and `_` only |

A title, a body, a comment, an alias or a page title never enters an `argv`.

The follow-ups used:

| Purpose | `rest` |
| --- | --- |
| The issue with its whole discussion and history | `issue show <id>` |
| The issues around it | `issue related <id> --depth 2` |
| The same page with a larger budget | `ai page <id> --budget <next>` |
| Code for the title's words | `code where <word>…` |
| Bring the code map up to date | `code refresh` |

Follow-ups are format-neutral: a JSON client appends `--format json` itself.

## 5. JSON schema, version 1

Compact JSON, UTF-8, one object. "Nullable" means the key is always present and may be `null`.
No key is ever absent except where a table says so. Key order is not part of the contract.
Array order is, and is given per array. A reader ignores keys it does not know, and sections it
does not know.

### 5.1 Envelope

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `schema` | string | no | Always `"dit.issue-context"` |
| `version` | integer | no | `1` |
| `workspace.name` | string | yes | The name the caller serves the workspace under; `null` when it has none |
| `index.state` | enum | no | `current`, `behind`, `rebasing`, `unindexed` |
| `index.revision` | string | yes | 40-hex commit the indexed content matches |
| `index.head` | string | yes | 40-hex `HEAD` |
| `issue` | object | no | 5.2 |
| `readiness` | object | no | 5.3 |
| `budget` | object | no | 5.4 |
| `sections` | object | no | Keys in version 1: `blockers`, `decisions`, `questions`, `comments`, `body`, `related`, `code` |

### 5.2 `issue`

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `id` | string | no | Full id, 26 characters. The permanent name |
| `short_ref` | string | no | 7 characters |
| `number` | integer | yes | `null` for an unnumbered issue |
| `title` | string | no | At most 240 characters |
| `title_truncated` | boolean | no | |
| `kind` | enum | no | `task`, `bug`, `story`, `spike`, `chore` |
| `status` | string | no | A status id of the workflow |
| `priority` | enum | yes | `p0` … `p4` |
| `lane` | string | yes | |
| `assignees` | string[] | no | Authored order, at most 16 |
| `assignees_omitted` | integer | no | How many more there are |
| `claim` | object | yes | 5.5; `null` when nobody claimed it |
| `locator` | object | no | `{"kind":"issue","id":…}` |
| `permalink.path` | string | no | `/w/<name>/#/issue/<id>`, or `/#/issue/<id>` without a workspace name |
| `permalink.url` | string | yes | `base_url` + `path`; `null` when the caller has no public origin |

### 5.3 `readiness`

Judged with the workspace's configured gate and proof mode. Derived; never stored.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `state` | enum | no | `ready`, `not_pickable`, `blocked`, `unproven` |
| `gate` | string | no | `terminal`, or a status id |
| `pick_from` | enum | no | `todo`, `doing`, `done`: the status category an issue is picked from |
| `proof` | enum | no | `off`, `required` |
| `unproven_scenarios` | string[] | no | Sorted, at most 16; empty unless `state` is `unproven` |
| `unproven_omitted` | integer | no | How many more there are |
| `env` | string | yes | |

### 5.4 `budget`

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `unit` | string | no | `"tokens"` |
| `requested` | integer | no | |
| `used` | integer | no | Never more than `requested` |
| `min`, `default`, `max` | integer | no | `0`, `3000`, `20000` |
| `max_bytes` | integer | no | `262144` |
| `next` | integer | yes | A budget worth asking for; `null` when nothing was cut by the budget or `requested` is already `max` |
| `retry` | follow-up | yes | `ai page <id> --budget <next>`; `null` exactly when `next` is |

`next = min(max(requested × 2, 3000), 20000)`, with a saturating multiply.

### 5.5 Shared shapes

**Follow-up:** `{"argv": string[], "shell": string}`.

**Locator**, exactly one of:

| `kind` | Other fields |
| --- | --- |
| `issue` | `id` (string) |
| `doc` | `path` (string, e.g. `docs/decisions/gate.md`) |
| `comment` | `id` (string), `issue` (string: the full id of the issue it belongs to) |
| `code` | `root` (string), `path` (string; a glob when the item's `basis` is `pinned`), `symbol` (string, nullable), `line` (integer, nullable: where the symbol is defined) |

A locator is relative to `workspace.name`.

**Reachability**, two keys beside every locator: `reachable` (boolean) and
`unreachable_reason` (nullable enum: `missing`, `unreadable`, `not_indexed`, `confined`,
`not_registered`). `unreachable_reason` is `null` exactly when `reachable` is `true`.

**Claim:**

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `by` | string | no | |
| `at` | string | yes | As authored |
| `expires_at` | string | yes | RFC 3339 UTC, `at` + the workspace's claim TTL; `null` when `at` does not parse |
| `state` | enum | no | `live`, `stale`, `malformed` (no timestamp, or one that does not parse) |

`state` uses the request's `now` (`claim_liveness`, `crates/dit-model/src/readiness.rs:118`).

**Section**, the common fields of every value in `sections`:

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `availability` | enum | no | `complete`, `partial`, `omitted`, `unavailable` |
| `reason` | string | yes | Set only when `unavailable` |
| `total` | integer | yes | `null` only when `unavailable` |
| `shown` | integer | no | |
| `omitted.budget` | integer | no | Dropped because the budget ran out |
| `omitted.limit` | integer | no | Dropped by the section's fixed limit |
| `items` | array | no | Absent in `body` |
| `more` | follow-up[] | no | Where to read the rest; at most 3 |

`total = shown + omitted.budget + omitted.limit` whenever `total` is not `null`. `total` counts
what could be read. When part of what a section is made from could not be, the section says how
much in a field of its own and is `partial` even if everything counted is shown, or nothing was.

### 5.6 `sections.blockers`

Every entry of the issue's `blocked_by`. Limit 50. Never `unavailable`.
`more`: `issue show <id>`, `issue related <id> --depth 2`.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `locator`, `reachable`, `unreachable_reason` | | | `issue`; unreachable as `missing`, or as `unreadable`: its file is there and does not parse |
| `short_ref` | string | no | Derived from the id, so present even when the issue is missing |
| `number` | integer | yes | |
| `title` | string | yes | `null` when missing or unreadable; at most 240 characters |
| `status` | string | yes | `null` when missing or unreadable |
| `lane` | string | yes | |
| `state` | enum | no | `missing`, `unreadable`, `cancelled`, `waiting`, `satisfied` |
| `claim` | claim | yes | |

Order: `state` in the order `missing` and `unreadable` together, `cancelled`, `waiting`,
`satisfied`; then `id` ascending.

`state` comes from `dit_model::blocker_state` (section 6.1) with the configured gate. An unreadable
blocker is judged like a missing one, broken for whoever wants to claim the issue, and named for
what it is.

### 5.7 `sections.decisions`

Pages of `kind: adr` that the issue links, that link the issue, or that supersede one of those.
Limit 20. `unavailable` with `reason: "no_revision"` when `index.revision` is `null`.
`more`: `issue show <id>`.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `locator`, `reachable`, `unreachable_reason` | | | `doc`; always reachable (a page is known to be a decision only by reading it) |
| `title` | string | no | Frontmatter `title`, else the path; at most 240 characters |
| `authored_status` | string | yes | Frontmatter `status`, when the page has one |
| `linked` | enum[] | no | Subset of `from_issue`, `from_page`, `successor`, in that order |
| `applies_to` | boolean | no | The page's `## Applies to` section links this issue |
| `state` | enum | no | `conflict`, `unknown`, `active`, `superseded` (6.2). `unknown`: nothing read replaces it, and a page linking to it could not be read |
| `supersedes` | string[] | no | Page paths it names under `## Supersedes`, sorted |
| `superseded_by` | string[] | no | ADR pages naming it under `## Supersedes`, sorted |
| `unread_links` | string[] | no | Pages linking to it that were not read or do not parse, sorted, at most 8. Any of them may supersede it. Given for every `state` |
| `unread_links_omitted` | integer | no | How many more there are |

Order: `state` in the order `conflict`, `unknown`, `active`, `superseded`; then `path` ascending.

Extra section fields, not charged to the budget:

| Field | Type | Notes |
| --- | --- | --- |
| `pages_not_read` | integer | Pages past the read limit of 6.2. A decision among them is not listed as one |
| `pages_unreadable` | integer | Pages asked for whose frontmatter does not parse |
| `conflicts` | object[] | At most 8. Each: `kind` (`cycle` or `competing_successors`), `paths` (string[], sorted, at most 16), `paths_omitted` (integer), `over` (string, nullable: the superseded page the records compete over). Sorted by `kind`, then `paths` |
| `conflicts_omitted` | integer | How many more there are |

The section is `partial` when `pages_not_read` or `pages_unreadable` is not 0.

### 5.8 `sections.questions`

Threads on this issue whose latest comment is not from the lane's own voice: the inbox rule
(`crates/dit-core/src/coordination.rs:56-99`). Limit 5. `more`: `issue show <id>`.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `locator`, `reachable`, `unreachable_reason` | | | `comment`: the thread's first comment |
| `author` | string | no | Who opened the thread |
| `last_author` | string | no | |
| `last_at` | string | no | RFC 3339 as authored |
| `replies` | integer | no | |

Order: `last_at` descending, then the root comment's `id` descending. The section is `partial`
when `sections.comments.unreadable` is not 0: the question may be in a file nobody can read.

### 5.9 `sections.comments`

`total` is every comment on the issue that could be read. Limit 5: the most recent. `more`:
`issue show <id>`, always present when `total > 0`, also when every excerpt was dropped; and
`reindex`, which names each file it skips, when `unreadable` is not 0.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `locator`, `reachable`, `unreachable_reason` | | | `comment` |
| `author` | string | no | |
| `at` | string | no | RFC 3339 as authored |
| `reply_to` | string | yes | The id of the comment it answers |
| `excerpt` | string | yes | The start of the whole comment, every run of whitespace as one space, at most 160 characters; `null` when the budget did not allow it |
| `excerpt_truncated` | boolean | no | The comment goes on past the excerpt |
| `text` | string | yes | The whole comment as written, when the excerpt is cut and the budget that every other section left had room for it (ADR 0043); `null` otherwise |

Extra section fields: `order`, always `"newest_first"`; `unreadable` (integer), the comment
files of this issue that do not parse. The section is `partial` when that is not 0.
Order: `at` descending, then `id` descending (the reverse of `Index::comments_for`).

`availability` counts comments, not excerpts: a comment shown without its excerpt is still shown.
An excerpt or a whole comment the budget dropped sets `budget.next`, like any other cut. A
comment that costs more than the largest budget does not: asking for more would not show it.

A comment is discussion. It is never treated as a decision.

### 5.10 `sections.body`

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| common fields | | | `total` and `shown` count lines; no `items`; `omitted.limit` is always 0 |
| `unit` | string | no | `"lines"` |
| `text` | string | no | The first `shown` lines joined with `\n`; `""` when none |
| `source` | locator | no | `{"kind":"issue","id":…}` |

`more`: `issue show <id>`. Lines are never split, so the text always ends on a character
boundary.

### 5.11 `sections.related`

From `Dit::relations` (`crates/dit-core/src/relations.rs:136`), without the decision pages and
without links to or from a blocker, which have their own sections. An epic, child or feeding
issue that is also a blocker stays: that it is the epic is not said anywhere else. Limit 30.
`more`: `issue related <id> --depth 2`, `issue show <id>`.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `relation` | enum | no | `epic`, `child`, `blocks`, `fed_by`, `feeds`, `links_to`, `linked_from` |
| `locator`, `reachable`, `unreachable_reason` | | | `issue`, `doc`, or `comment` (a comment on another issue that links this one) |
| `short_ref` | string | yes | Issues only |
| `number` | integer | yes | Issues only |
| `title` | string | yes | Issue title, or page title; at most 240 characters; `null` for a comment and for a page that was not read or has none |
| `status` | string | yes | Issues only |
| `doc_kind` | string | yes | Pages only: frontmatter `kind` (`digest`, `note`, `prd`, …); `null` when the page was not read |

Order: `relation` in the order listed; then locator kind (`issue`, `doc`, `comment`); then
`id` or `path` ascending. Duplicates of the same `relation` and locator are merged.

Extra section field: `unresolved_links` (integer): links the issue makes whose target is
neither an issue nor a full page path, such as a bare page name or a short ref no issue has.
A link to a page path that does not exist is an item with `reachable: false`,
`unreachable_reason: "missing"`.

### 5.12 `sections.code`

`unavailable` with `reason: "no_code_roots"` when the workspace registers none, and with
`reason: "no_indexed_roots"` when none of them is indexed. The revision does not cover this
section. It is `partial` when a root is not `indexed` or `maps_unreadable` is not 0, even with
nothing found. `more`: `code where <words>` when something was found and the title has search
words; `code check` when `maps_unreadable` is not 0; `code refresh` when a root is `not_indexed`. `total` counts every match the search found
(it looks at a bounded number of candidates a word), not only the five listed.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `basis` | enum | no | `pinned` (an entry of a `dit-map` in a page linked with the issue, ADR 0025), `title_match` (a search on the title's words) |
| `locators` | object[] | no | Each `{locator, reachable, unreachable_reason}`. `pinned`: the entry's `example` first, then its `change` paths, at most 8. `title_match`: exactly one |
| `locators_omitted` | integer | no | How many places the entry names past those 8 |
| `never` | string[] | yes | `pinned` only: where the entry says not to make the change, as written (`root:glob`), all of them |
| `why` | string | yes | `pinned` only: the entry's reason, whole |
| `map` | string | yes | `pinned` only |
| `task` | string | yes | `pinned` only; at most 240 characters |
| `health` | enum | yes | `pinned` only: `holds`, `unconfirmed`, `stale`, `broken` |
| `source` | locator | yes | `pinned` only: the page holding the map |
| `terms` | integer | yes | `title_match` only: how many title words the file answers |
| `users` | integer | yes | `title_match` only: files importing it |
| `generated` | boolean | yes | `title_match` only |

Order: `pinned` items first, by `map` then by entry position; then `title_match` in the order
`code_where` ranks them. Limits: 5 `pinned`, 5 `title_match`.

Extra section fields, not charged:

| Field | Type | Notes |
| --- | --- | --- |
| `roots` | object[] | Every registered code root, sorted by `id`, at most 16. Each: `id` (string), `repo` (string, nullable: the linked repository), `state` (`indexed`, `not_indexed`, `confined`) |
| `roots_omitted` | integer | |
| `maps_unreadable` | integer | `dit-map` fences in linked pages that do not parse. One bad path makes a whole map unreadable |

### 5.13 Full example

Pretty-printed here; the CLI prints it on one line.

```json
{
  "schema": "dit.issue-context",
  "version": 1,
  "workspace": { "name": "acme" },
  "index": {
    "state": "current",
    "revision": "9f2c1e7a4b6d8035c1a2e4f60718293a4b5c6d7e",
    "head": "9f2c1e7a4b6d8035c1a2e4f60718293a4b5c6d7e"
  },
  "issue": {
    "id": "01MB0KJCS4MH855CXQ2R7VN8AB",
    "short_ref": "MH855CX",
    "number": 12,
    "title": "Pulihkan draf faktur — restore an unsubmitted invoice draft",
    "title_truncated": false,
    "kind": "story",
    "status": "todo",
    "priority": "p1",
    "lane": "backend",
    "assignees": ["farid"],
    "assignees_omitted": 0,
    "claim": {
      "by": "be-1",
      "at": "2026-12-29T09:40:00Z",
      "expires_at": "2026-12-29T09:55:00Z",
      "state": "live"
    },
    "locator": { "kind": "issue", "id": "01MB0KJCS4MH855CXQ2R7VN8AB" },
    "permalink": { "path": "/w/acme/#/issue/01MB0KJCS4MH855CXQ2R7VN8AB", "url": null }
  },
  "readiness": {
    "state": "blocked",
    "gate": "terminal",
    "pick_from": "todo",
    "proof": "off",
    "unproven_scenarios": [],
    "unproven_omitted": 0,
    "env": null
  },
  "budget": {
    "unit": "tokens",
    "requested": 3000,
    "used": 2996,
    "min": 0,
    "default": 3000,
    "max": 20000,
    "max_bytes": 262144,
    "next": 6000,
    "retry": {
      "argv": ["dit", "-W", "acme", "ai", "page", "01MB0KJCS4MH855CXQ2R7VN8AB", "--budget", "6000"],
      "shell": "dit -W acme ai page 01MB0KJCS4MH855CXQ2R7VN8AB --budget 6000"
    }
  },
  "sections": {
    "blockers": {
      "availability": "complete",
      "reason": null,
      "total": 3,
      "shown": 3,
      "omitted": { "budget": 0, "limit": 0 },
      "items": [
        {
          "locator": { "kind": "issue", "id": "01MB0KJ9ZZK3MA1Q2W5ESKPHTR" },
          "reachable": false,
          "unreachable_reason": "missing",
          "short_ref": "K3MA1Q2",
          "number": null,
          "title": null,
          "status": null,
          "lane": null,
          "state": "missing",
          "claim": null
        },
        {
          "locator": { "kind": "issue", "id": "01MB0KJCFQWB38NSZW5ESKPHTR" },
          "reachable": true,
          "unreachable_reason": null,
          "short_ref": "WB38NSZ",
          "number": 7,
          "title": "Upstream draft API",
          "status": "cancelled",
          "lane": "backend",
          "state": "cancelled",
          "claim": null
        },
        {
          "locator": { "kind": "issue", "id": "01MB0KJCM75N2VT9JE197F7CMP" },
          "reachable": true,
          "unreachable_reason": null,
          "short_ref": "5N2VT9J",
          "number": null,
          "title": "Keep drafts for seven days?",
          "status": "todo",
          "lane": "product",
          "state": "waiting",
          "claim": null
        }
      ],
      "more": [
        {
          "argv": ["dit", "-W", "acme", "issue", "show", "01MB0KJCS4MH855CXQ2R7VN8AB"],
          "shell": "dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB"
        },
        {
          "argv": ["dit", "-W", "acme", "issue", "related", "01MB0KJCS4MH855CXQ2R7VN8AB", "--depth", "2"],
          "shell": "dit -W acme issue related 01MB0KJCS4MH855CXQ2R7VN8AB --depth 2"
        }
      ]
    },
    "decisions": {
      "availability": "complete",
      "reason": null,
      "total": 2,
      "shown": 2,
      "omitted": { "budget": 0, "limit": 0 },
      "conflicts": [],
      "conflicts_omitted": 0,
      "pages_not_read": 0,
      "pages_unreadable": 0,
      "items": [
        {
          "locator": { "kind": "doc", "path": "docs/decisions/draft-retention-v2.md" },
          "reachable": true,
          "unreachable_reason": null,
          "title": "Drafts are kept for seven days",
          "authored_status": null,
          "linked": ["from_page"],
          "applies_to": true,
          "state": "active",
          "supersedes": ["docs/decisions/draft-retention.md"],
          "superseded_by": [],
          "unread_links": [],
          "unread_links_omitted": 0
        },
        {
          "locator": { "kind": "doc", "path": "docs/decisions/draft-retention.md" },
          "reachable": true,
          "unreachable_reason": null,
          "title": "Drafts are kept until submitted",
          "authored_status": null,
          "linked": ["from_issue", "from_page"],
          "applies_to": true,
          "state": "superseded",
          "supersedes": [],
          "superseded_by": ["docs/decisions/draft-retention-v2.md"],
          "unread_links": [],
          "unread_links_omitted": 0
        }
      ],
      "more": [
        {
          "argv": ["dit", "-W", "acme", "issue", "show", "01MB0KJCS4MH855CXQ2R7VN8AB"],
          "shell": "dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB"
        }
      ]
    },
    "questions": {
      "availability": "complete",
      "reason": null,
      "total": 0,
      "shown": 0,
      "omitted": { "budget": 0, "limit": 0 },
      "items": [],
      "more": []
    },
    "comments": {
      "availability": "partial",
      "reason": null,
      "total": 7,
      "shown": 5,
      "omitted": { "budget": 0, "limit": 2 },
      "order": "newest_first",
      "unreadable": 0,
      "items": [
        {
          "locator": {
            "kind": "comment",
            "id": "01MB0KJZKY7Q4T2N8V6C3H5D1E",
            "issue": "01MB0KJCS4MH855CXQ2R7VN8AB"
          },
          "reachable": true,
          "unreachable_reason": null,
          "author": "pm-1",
          "at": "2026-12-28T09:55:00Z",
          "reply_to": null,
          "excerpt": "Changed requirement: the draft now expires after seven days, not on submit.",
          "excerpt_truncated": false,
          "text": null
        }
      ],
      "more": [
        {
          "argv": ["dit", "-W", "acme", "issue", "show", "01MB0KJCS4MH855CXQ2R7VN8AB"],
          "shell": "dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB"
        }
      ]
    },
    "body": {
      "availability": "partial",
      "reason": null,
      "total": 214,
      "shown": 188,
      "omitted": { "budget": 26, "limit": 0 },
      "unit": "lines",
      "text": "## Ringkasan\n\nPengguna kehilangan draf faktur saat editor ditutup. 下書きを復元する。\n…",
      "source": { "kind": "issue", "id": "01MB0KJCS4MH855CXQ2R7VN8AB" },
      "more": [
        {
          "argv": ["dit", "-W", "acme", "issue", "show", "01MB0KJCS4MH855CXQ2R7VN8AB"],
          "shell": "dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB"
        }
      ]
    },
    "related": {
      "availability": "omitted",
      "reason": null,
      "total": 2,
      "shown": 0,
      "omitted": { "budget": 2, "limit": 0 },
      "unresolved_links": 1,
      "items": [],
      "more": [
        {
          "argv": ["dit", "-W", "acme", "issue", "related", "01MB0KJCS4MH855CXQ2R7VN8AB", "--depth", "2"],
          "shell": "dit -W acme issue related 01MB0KJCS4MH855CXQ2R7VN8AB --depth 2"
        },
        {
          "argv": ["dit", "-W", "acme", "issue", "show", "01MB0KJCS4MH855CXQ2R7VN8AB"],
          "shell": "dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB"
        }
      ]
    },
    "code": {
      "availability": "unavailable",
      "reason": "no_indexed_roots",
      "total": null,
      "shown": 0,
      "omitted": { "budget": 0, "limit": 0 },
      "roots": [{ "id": "billing", "repo": "billing-service", "state": "not_indexed" }],
      "roots_omitted": 0,
      "maps_unreadable": 0,
      "items": [],
      "more": [
        {
          "argv": ["dit", "-W", "acme", "code", "refresh"],
          "shell": "dit -W acme code refresh"
        }
      ]
    }
  }
}
```

(The example shows one of the five comment items.)

### 5.14 Room for later changes

- A new section, for instance an authored brief, is a new key in `sections` with the common
  fields. Version stays 1.
- A server that serves this document sets `workspace.name` and `permalink.url` from its own
  route and public origin. Nothing else in the projection depends on the caller.
- The version rises only when a field is removed, renamed, or changes meaning.

## 6. Behaviour, section by section

`issue_context` does this, all inside `self.observed(|revision| …)`:

1. Refuse a budget above `MAX_BUDGET`: `DitError::Refuse("the budget is 0 to 20000 tokens")`.
2. `let id = self.resolve(&request.reference)?` then `self.index.get_issue(&id)`. An ambiguous
   reference returns `DitError::Ambiguous`; an unknown one `DitError::NotFound`.
3. Build every section's ranked candidate list (6.1 to 6.7), apply its limit.
4. Spend the budget over the sections in the order of section 7.
5. Fill `budget`, `more`, the permalink.

### 6.1 Blockers: missing, cancelled, unnumbered

New in `crates/dit-model/src/readiness.rs`:

```rust
/// What one `blocked_by` entry means for the issue waiting on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockerState { Satisfied, Waiting, Cancelled, Missing }

/// Judge one blocker. `status` is `None` when the blocker is not in the index.
/// `gate` overrides the workflow's configured gate, as in [`readiness`].
pub fn blocker_state(status: Option<&str>, workflow: &Workflow, gate: Option<&Gate>) -> BlockerState;
```

Rules, first match wins: `None` → `Missing`; status in `workflow.gate_statuses(gate)` →
`Satisfied`; status in `workflow.exit_statuses()` → `Cancelled`; else `Waiting`. Change the
loop in `readiness` (`readiness.rs:85-94`) to call it, so there is one engine: `Cancelled` and
`Missing` go to `broken`, `Waiting` to `unsatisfied`. `readiness` takes each blocker's
status as an `Option`: `ready` and `claim` used to pass a missing blocker as the literal status
`cancelled`, which a workflow without a `*` transition to it counts as finished.

`claim_liveness` adds the TTL to an authored timestamp. The sum panicked for a date near year
9999, and this read would have reached it from any issue file; it now uses `checked_add`.

In the projection, each `blocked_by` id is looked up with `self.index.get_issue`. A missing one
still gets a locator, a `short_ref` (derived from the id) and `state: "missing"`. An unnumbered
one has `number: null`; the text renderer prints its `short_ref` where a number would go. The
same rule fixes the header.

A blocker or a comment whose file does not parse is not in the index either. The index keeps the
list of such files (`Dit::unreadable_files`); an issue is recognised in it by the start of its
folder's name, a comment by the folder it is in. An issue file moved by hand to a folder not named
after its id is therefore still reported `missing`.

`readiness` for the issue itself: extract from `judge_readiness`
(`coordination.rs:319-383`) a helper

```rust
pub(crate) fn readiness_of(&self, issue: &Issue) -> Result<Readiness, DitError>;
```

that looks up the blockers' statuses with `get_issue`, calls `dit_model::readiness` with the
configured gate, and applies proof. `claim` uses the same lookup.
`judge_readiness` keeps its bulk path; both call the same model functions.

### 6.2 Decisions: dedupe, supersession, conflict

In `crates/dit-core/src/page/decisions.rs`. Nothing here reads the working tree.

**Page names.** `fn page_path(target: &str) -> Option<String>`: the target must contain `/`;
strip one trailing `.md`, append `.md`, and accept it only if `DocPath::parse` does. So
`docs/decisions/gate` and `docs/decisions/gate.md` are the same page.

**Repository paths.** The index stores a page's links under its repository path
(`maintenance.rs:718-729`), which under the `dotdir` layout starts with `.dit/`. Convert both
ways with the layout: page path → repository path by replacing the first segment with
`self.store.layout().content_root_rel(<first segment>)`; the reverse by stripping the layout's
content prefix. Locators always carry the page path (`docs/…`).

**Reading a page.**

```rust
struct PageHead { kind: Option<String>, title: Option<String>, status: Option<String>,
                  supersedes: BTreeSet<String>, applies_to: Vec<String> }
enum PageRead { Read(PageHead), Missing, Unreadable, NotRead }
/// The pages one answer has read, each once.
struct Pages<'a> { … }
```

`Repo::texts_at(revision, paths)`, new in `crates/dit-vcs/src/git.rs`: one `ls-tree` and one
`cat-file --batch` for all the paths. A path with no file is `None`; an unknown revision or an
object git cannot read is an error, which the answer passes on instead of calling the page
missing. Then `dit_parse::Document::parse`, `get_str("kind" | "title" | "status")`, and
`dit_parse::links_under_heading(body, "Supersedes")` / `(body, "Applies to")`. `Missing` when
the blob is absent, `Unreadable` when its frontmatter does not parse. At most
`MAX_PAGES_READ = 128` pages are read per call. Linked pages are read 16 at a time in ascending
path order, and before the next 16, the pages that may supersede the decisions found so far. A
page past that cap was not read, so its kind is unknown: it is
listed in `related` with `doc_kind: null` and `title: null`, is never guessed to be a decision,
and is counted in `pages_not_read`.

New in `crates/dit-parse/src/links.rs`:

```rust
/// The wiki-link targets written under one heading: from a heading whose text
/// equals `heading` (ASCII case ignored, surrounding space trimmed) to the next
/// heading of the same or a higher level. Code is an example, not a link.
pub fn links_under_heading(markdown: &str, heading: &str) -> Vec<String>;
```

**Candidates.** Normalised page paths from:

- `self.index.links_from_issue(&id)` targets that `page_path` accepts → `from_issue`;
- `self.index.links_to(short_ref)` rows with `source_kind == Doc` → `from_page`.

Keep them in a `BTreeMap<String, …>` keyed by page path: one entry per page, with the set of
ways it is linked. That is the dedupe. A page whose `kind` is `adr` is a decision; every other
linked page goes to `related`.

**Successors.** For each decision `P`, find the pages that link to it:
`self.index.links_to(t)` for both spellings of `P` (with and without `.md`), rows with
`source_kind == Doc`. Read each; when its `kind` is `adr` and its `supersedes` (normalised with
`page_path`) contains `P`, it supersedes `P`. Add it to the map with `successor` if it was not
already there, and repeat for it, until no new page appears or the page cap is reached. A page
linking to `P` that is not read, or does not parse, is one of `P`'s `unread_links`.

**State.** Let `S(P)` be the decisions that supersede `P`, and `U(P)` all those reached from `P`
by following "is superseded by", however many steps. An end of `P` is a page of `U(P)` that
nothing supersedes, or a cycle in `U(P)` that nothing outside it supersedes.

- `cycle`: `P` can reach itself. Every page on the cycle gets `state: "conflict"`, and one
  conflict `{kind: "cycle", paths: [the pages], over: null}`.
- `competing_successors`: `P` has two or more ends. Each page of the ends gets
  `state: "conflict"`; one conflict `{kind: "competing_successors", paths: [those pages],
  over: P}`. Pages below `P` have the same ends; only the one closest to the split reports it.
  Looking at `S(P)` alone is not enough: when B and C supersede A and D supersedes B, C and D
  still compete over A. One record that supersedes every end leaves a single end and settles
  it.
- Otherwise `superseded` when `S(P)` is not empty.
- Otherwise `unknown` when `unread_links` is not empty, else `active`.

No date, file order, comment or authored status takes part. Two active decisions that do not
name each other are both `active`: nothing written says they disagree.

**`applies_to`**: the page's `applies_to` links contain this issue's `short_ref`.

### 6.3 Questions and comments

`let comments = self.comments(&id)?` (oldest first).

Comments: take the last 5, reverse. `excerpt`: the comment's words joined by single
spaces, cut to 160 characters with `chars().take(160)`. The first line alone hid the change in
comments that open with "Update after the call:".

Questions: extract from `inbox` (`coordination.rs:62-99`) a helper

```rust
pub(crate) fn unanswered(&self, issue: &Issue, comments: &[Comment]) -> Vec<(Comment, Vec<Comment>)>;
```

returning the first comment and the whole thread for each thread whose last comment is not from
`voice_of(issue)`. `inbox` calls it per issue; the projection calls it for one.

### 6.4 Body

`issue.body.lines()`. See section 7 for how lines are spent.

### 6.5 Related

`self.relations(&id)?` mapped to items: `epic` → `epic`; `children` → `child`; `blocks`,
`fed_by`, `feeds` → the same names; `links_out` → `links_to` (an issue when `issue` is set; a
page when `page_path(target)` accepts it, with `title`, `doc_kind` and `unreachable_reason` from
the page read of 6.2; otherwise one more in `unresolved_links`, each target once; when the
revision is `null` no page can be read, and every page item is `reachable: false`,
`unreachable_reason: "unreadable"`); `links_in` → `linked_from` (the owning issue for a body link, a `comment`
locator for a comment link, a `doc` locator for a page). Drop the issue itself, links to or
from a blocker's body, and the decision pages. An issue with `IssueBrief.gone` is `reachable: false`, `missing` or `unreadable` as in 6.1.

### 6.6 Code hints and code roots

`code_roots`: for each `self.config.code` entry, sorted by id: `confined` when
`self.confined && root.repo.is_some()`; else `indexed` when `self.index.code_roots()` lists its
id; else `not_indexed`. This reads the config and the index only. A linked root whose checkout
is absent on this machine has no rows, so it is `not_indexed`. A team server drops a linked
root's rows when it confines the workspace (`code.rs:335-350`), so it is `confined`.

A code locator is unreachable with `not_registered` when its root is not in `config.code`,
with `confined` or `not_indexed` from the root's state; otherwise reachable.

`pinned` items: `self.code_map_report()?` entries whose `path` (the page holding the map) is
one of the pages linked with the issue. `MapPath::parse` splits each `example` and `change`
string into root and glob.

`title_match` items: the words longer than 3 bytes of the title's first 240 characters, each
without a leading dash (they also go on the `code where` command line), joined by spaces and
passed to `self.code_where`, of which the first 5 are listed. The first symbol of a match fills `symbol` and `line`.

`code_where` sorts hits that come out of a `HashMap` and breaks ties by path only
(`code.rs:1651-1658`). Add `.then(a.root.cmp(&b.root))` so two roots holding the same path
cannot swap between runs.

### 6.7 Permalink

`path`: `/w/{name}/#/issue/{id}` with a workspace name, `/#/issue/{id}` without. No escaping is
needed: a workspace name is `[a-z][a-z0-9_-]*` and an id is Crockford base32. This is the
shape `workspaceHref` (`apps/web/src/lib/workspace.ts:29-31`) and `routeToHash`
(`apps/web/src/lib/router.ts:162-163`) produce; Rust cannot call them, so one web test pins the
shape (section 10, commit 9).

Full ids resolve end to end: the page's route hands the id to `GET /api/issues/{id}`
(`router.ts:182-189`), which resolves it with `Dit::resolve`
(`crates/dit-server/src/routes/issues.rs:74`). A renumber never changes an id (ADR 0038).

On a team server the page shell loads without a session and every API call answers 401 with
`sign_in: true` (`crates/dit-server/src/team.rs:137-153`). The page shows the sign-in form in
place and keeps the URL, so after signing in the same issue opens. Only `#/setup/…` and
`#/join/…` fragments are removed (`apps/web/src/components/TeamGate.tsx:14-18`). Document this
in the guide text of commit 8.

## 7. The budget contract

- **Unit.** A token is four bytes. An item costs `ceil(len / 4)` where `len` is the byte
  length of the item's compact JSON (`serde_json::to_string(&item.json())`). A body line costs
  `ceil(len / 4)` of the line as a JSON string. JSON escaping and multi-byte characters are
  therefore counted as the bytes they take on the wire. Nothing is free: an empty line is
  `""`, 2 bytes, 1 token.
- **What it covers.** Items of the seven sections, and body lines. The envelope (identity,
  index, readiness, budget, each section's counts, `more`, `conflicts`, `roots`) is always
  present and is not charged.
- **Range.** 0 to 20000. Default 3000. `issue_context` refuses a larger value; the CLI refuses
  it at parse time. A budget of 0 returns the envelope with every non-empty section
  `omitted`.
- **Order of spending.** `blockers`, `decisions`, `questions`, `comments`, `body`, `related`,
  `code`. Within a section, items are taken in the section's order until one does not fit;
  that one and all after it count in `omitted.budget`. The next section then spends what is
  left. So the shown items are always the first `shown` of the ranked list. What is left after
  `code` goes to whole comments.
- **Comments.** An item is first costed with its excerpt. If that does not fit, it is costed
  with `excerpt: null`. If that does not fit, the section stops. In the last step each shown
  comment whose excerpt is cut, newest first, is costed as its `text`; one that does not fit is
  skipped and the next is tried.
- **Body.** Lines in order until one does not fit.
- **Arithmetic.** `remaining` starts at `budget` and only decreases:
  `if cost <= remaining { remaining -= cost }`. `used = budget - remaining`. Counts use
  `saturating_add`; the suggested budget uses `saturating_mul`. No `Vec::with_capacity`,
  `String::with_capacity` or loop bound takes the requested number.
- **Byte cap.** No rendered answer is longer than 262144 bytes. The bound: charged content is
  at most `4 × 20000 = 80000` bytes plus one separator per item. The envelope is bounded because
  every authored string in it is cut (a title at 240 characters; a status, lane, alias, scenario
  or root name at 80), every list in it has a limit (16 assignees, 16 scenarios, 16 roots, 8
  conflicts of at most 16 paths of 200 bytes, 3 follow-ups per section), and each follow-up is
  built from bounded parts. At six JSON bytes a character, the worst case, that is under 110000
  bytes. The text form prints the same fields with shorter labels, but starts each line of the
  body and of a whole comment with a bar: a line break is 2 bytes of JSON and 5 of text, so
  charged content is at most `2.5 × 80000 = 200000` bytes there. With an envelope of about 52000
  that still fits; a larger maximum budget or a longer bar would not. Both renderers still check
  the final length and return `DitError::Refuse` above the cap.
- **Reading what was cut.** Every section with anything omitted lists `more`. `budget.retry`
  asks for the same page with `budget.next`.

All cutting is done with `chars()`, never byte slicing. In the text form, control characters in
an item become spaces, so an authored line break cannot forge a line of the page.

## 8. The text form

Text is for people. Tests assert substrings, never whole output. Layout:

```
#12 Pulihkan draf faktur — restore an unsubmitted invoice draft — todo, lane backend, farid
id 01MB0KJCS4MH855CXQ2R7VN8AB · MH855CX · /w/acme/#/issue/01MB0KJCS4MH855CXQ2R7VN8AB
readiness: blocked (gate terminal) · claimed by be-1, live until 2026-12-29T09:55:00Z

waits on (3):
  missing    K3MA1Q2 — not in the index (01MB0KJ9ZZK3MA1Q2W5ESKPHTR)
  cancelled  #7 Upstream draft API — cancelled, lane backend
  waiting    5N2VT9J Keep drafts for seven days? — todo, lane product

decisions that apply (2):
  active      docs/decisions/draft-retention-v2.md — Drafts are kept for seven days (supersedes docs/decisions/draft-retention.md)
  superseded  docs/decisions/draft-retention.md — Drafts are kept until submitted (superseded by docs/decisions/draft-retention-v2.md)

comments, newest first (5 of 7):
  2026-12-28T09:55:00Z pm-1 01MB0KJZKY: Changed requirement: the draft now expires after seven days, not on submit.
  2026-12-28T09:12:00Z farid 01MB0KGQ2T -> 01MB0KFM5C:
  | After the call with support:
  | …
  +2 more (0 over budget, 2 over the limit): dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB
  1 comment cut short: dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB

  | ## Ringkasan
  | …
  +26 body lines over budget: dit -W acme issue show 01MB0KJCS4MH855CXQ2R7VN8AB

related: 2 omitted (2 over budget, 0 over the limit): dit -W acme issue related 01MB0KJCS4MH855CXQ2R7VN8AB --depth 2

code to read: unavailable (no_indexed_roots)
  root billing (billing-service): not_indexed — dit -W acme code refresh

budget 2996/3000 tokens — more: dit -W acme ai page 01MB0KJCS4MH855CXQ2R7VN8AB --budget 6000
```

Rules:

- Line 1: `{#N or short_ref} {title} — {status}[, lane {lane}][, {assignees}]`.
- Line 2: `id {id} · {short_ref} · {permalink url, or path}`.
- An `index: {state} — indexed {12 chars or none}, HEAD {12 chars or none}` line follows only
  when the state is not `current`.
- The `readiness:` line is printed unless the state is `not_pickable` and there is no claim.
- Section labels, in spending order: `waits on`, `decisions that apply`, `open questions`,
  `comments, newest first`, the body, `related`, `code to read`. A related page
  ends with its `doc_kind` in brackets, so a digest shows as one without a group of its own.
- A `complete` section with `total` 0 prints nothing. A section entirely omitted prints one line with its
  counts and first follow-up. An unavailable section prints its reason.
- A comment is named by the first 10 characters of its id, which is what
  `dit issue comment --reply` takes (`crates/dit-cli/src/commands/issues.rs:130-133`).
- The body has no label. Each of its lines is printed after `  | `, control characters as
  spaces, so it cannot pass for a section, a follow-up command or a terminal escape.
- A conflict prints `  conflict: {paths} {each replace {over}|supersede each other} — no
  record names a winner; ask the decider`. A decision with `unread_links` ends with `(may be
  replaced by a page not read: {paths})`.
- `conflicts_omitted`, `pages_not_read` and `pages_unreadable` each print a line under the
  decisions when not 0.
- A `partial` section with `total` 0 prints `{label}: none found, but not everything could be
  read`.
- The last line appears only when `budget.next` is set.

## 9. `dit ready --format json` (a separate change)

Land this after the context change, as its own pull request.

### 9.1 The gate fix

`Dit::unproven(&self, lane: Option<&str>)` becomes
`Dit::unproven(&self, lane: Option<&str>, until: Option<&str>)` and passes `until` to
`judge_readiness`. Its one caller (`commands/coordination.rs:183`) passes the `--until` value.
Today an issue whose blocker is in review, and which needs a scenario that is not proven, is
in neither list under `--until review`: the ready list holds it back for proof, and the held
list judges it with the stricter configured gate and calls it blocked. This is a bug fix and
ships with its fixture.

### 9.2 Whether the caller can pick an issue

`pickable` must agree with what `dit claim` does. The guards live inline in `Dit::claim`
(`coordination.rs:430-513`). Extract them:

```rust
/// Why a plain claim would be refused.
pub(crate) enum ClaimRefusal {
    Terminal { status: String },
    Blocked { unsatisfied: Vec<IssueId>, broken: Vec<IssueId> },
    HeldLive { by: String, ttl: u32 },
    StaleRenew { by: String },
}
impl ClaimRefusal { fn message(&self) -> String; }   // the exact messages `claim` prints today

fn claim_refusal(&self, issue: &Issue, actor: &str, opts: ClaimOptions, now: OffsetDateTime)
    -> Result<Option<ClaimRefusal>, DitError>;
```

`claim` calls it and turns `Some(r)` into `Err(DitError::Refuse(r.message()))`. Its behaviour
and messages do not change; the existing tests in `tests/core/coordination.rs` must pass
untouched.

Two facts the JSON has to report honestly, because the guard and the list differ today:

- The claim guard always uses the configured gate (`coordination.rs:455` passes `None`). An
  issue that is ready only because of `--until` is refused by `dit claim` without `--force`.
- The claim guard does not look at proof. An issue held for proof can be claimed.

So: `pickable = (readiness under the effective gate is ready) && claim_refusal(default options)
is None`. `not_pickable_reason` is `unproven`, `terminal_status` (a workflow may pick from a
status it also counts as finished), `blocked_at_configured_gate`, `claimed_by_other` or `null`,
checked in that order. `unproven` is the one reason `dit claim` does not refuse for. An issue the caller already holds live is `pickable: true`.

### 9.3 The projection

```rust
pub struct ReadyRequest { pub lane: Option<String>, pub until: Option<String>, pub actor: String,
                          pub workspace: Option<String>, pub limit: usize, pub now: OffsetDateTime }
pub struct ReadyList { /* the fields of the table below */ }
impl Dit {
    pub fn ready_list(&self, request: &ReadyRequest) -> Result<ReadyList, DitError>;
    pub fn ready_list_current(&mut self, request: &ReadyRequest) -> Result<ReadyList, DitError>;
}
impl ReadyList { pub fn to_json(&self) -> serde_json::Value; }
```

`ready_list` runs `judge_readiness(lane, until)` once inside `observed` and splits the result.
`dit ready --format json` prints `to_json()` on one line. The text output is unchanged apart
from 9.1.

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `schema` | string | no | `"dit.ready"` |
| `version` | integer | no | `1` |
| `workspace.name` | string | yes | |
| `index` | object | no | As in 5.1 |
| `actor` | string | no | The alias `pickable` was judged for |
| `lane` | string | yes | The filter |
| `gate.effective` | string | no | `terminal` or a status id: the gate both lists used |
| `gate.configured` | string | no | |
| `gate.overridden` | boolean | no | |
| `pick_from` | enum | no | `todo`, `doing`, `done` |
| `proof` | enum | no | `off`, `required` |
| `claim_ttl_minutes` | integer | no | |
| `unreadable_issues` | integer | no | Issue files in the workspace that do not parse, whatever `lane` is: the lane is in the file |
| `ready` | section | no | As in 5.5, its `items` as below |
| `held` | section | no | The same. Blockers through the effective gate, a needed scenario not proven |

Each list is cut on its own, after sorting, at `--limit` (default 50, 1 to 500; refused outside
that range and together with text, which is never cut). `omitted.limit` counts what the limit left
out; `omitted.budget` is always 0. `availability` is `partial` when the list was cut or when
`unreadable_issues` is not 0, and those two counts tell which. `more` holds, as far as each applies:
the same question at a limit that fits the list; past 500, `workflow lanes` to narrow by lane, or
the text form when a lane is already named; and `reindex`, which names the unreadable files.

Item:

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `locator` | object | no | `issue` |
| `short_ref` | string | no | |
| `number` | integer | yes | |
| `title` | string | no | At most 240 characters |
| `title_truncated` | boolean | no | |
| `status` | string | no | |
| `priority` | enum | yes | |
| `lane` | string | yes | |
| `readiness` | enum | no | `ready` or `unproven` |
| `unproven_scenarios` | string[] | no | Sorted, at most 16 |
| `unproven_omitted` | integer | no | How many more there are |
| `env` | string | yes | |
| `claim` | claim | yes | As in 5.5 |
| `pickable` | boolean | no | |
| `not_pickable_reason` | enum | yes | `unproven`, `terminal_status`, `blocked_at_configured_gate`, `claimed_by_other` |
| `claim_command` | follow-up | yes | `--me=<actor> claim <id>`, so it claims for the actor it was judged for; `null` unless `pickable` |

Order of both arrays: `priority` ascending with `null` last; then `number` ascending with
`null` last; then `id` ascending.

`pickable` is advice from one moment. Two callers can both read `true`. The claim transaction
decides: the second `dit claim` is refused locally, and two claims made on different machines
meet as a conflict at sync (ADR 0016). No new write path is added.

## 10. Commits, in order

Every commit ends green on `just check`. Sign off each (`git commit -s`). In the crates where
test-first is mandatory, write the listed tests first and see them fail for the stated reason.
Fixtures are real: a git repository in a temporary directory (`crate::workspace`,
`tests/core/main.rs:42`), `crate::draft_with`, `crate::issue_with`, `crate::write_doc`.

Commits 1 to 9 are the context change. Commits 10 to 12 are the `dit ready` change.

### 1. Judge one blocker in one place

`dit-model`. Tests in `crates/dit-model/src/readiness.rs`:

- `a_blocker_is_missing_cancelled_waiting_or_satisfied`: default workflow. `None` → `Missing`;
  `"cancelled"` → `Cancelled`; `"todo"` → `Waiting`; `"done"` → `Satisfied`; `"review"` with
  `Some(&Gate::Until("review".into()))` → `Satisfied`, with `None` → `Waiting`.
- The existing readiness tests pass unchanged.

### 2. Read the links under one heading

`dit-parse`. Tests in `crates/dit-parse/src/links.rs`:

- `links_under_a_heading_stop_at_the_next_heading`: `"## Supersedes\n\n[[docs/a]] and
  [[docs/b.md]]\n\n## Applies to\n\n[[Q2R7VN8]]\n"` → `"Supersedes"` gives
  `["docs/a", "docs/b.md"]`, `"applies to"` gives `["Q2R7VN8"]`.
- `a_deeper_heading_stays_inside_the_section`: a `### Notes` with a link under `## Supersedes`
  is included.
- `a_missing_heading_has_no_links`, and code under the heading is not a link.

### 3. Follow-up commands that survive a shell

`dit-core`, new `followup.rs`. Unit tests in the file:

- `plain_words_are_left_alone`: `shell_quote("issue")`, `"01MB0KJCS4MH855CXQ2R7VN8AB"`,
  `"docs/a-b.md"` unchanged.
- `anything_else_is_single_quoted`: `#1` → `'#1'`; `a b` → `'a b'`; `it's` → `'it'\''s'`;
  `""` → `''`; `$(x)` → `'$(x)'`.
- `a_quoted_word_round_trips_through_sh` (`#[cfg(unix)]`): for `#1`, `a b`, `it's`, `$(echo x)`,
  `` `x` ``, a string with a newline, and `é 下書き`, run
  `sh -c "printf %s <quoted>"` and assert stdout equals the original.

### 4. Say which commit a read describes

`dit-core`: `IndexSnapshot`, `IndexState`, `observed`. Tests in `crates/dit-core/tests/core/maintenance.rs`, through a small
documented public read, `pub fn index_snapshot(&self) -> Result<IndexSnapshot, DitError>`
("where the index stands against HEAD"), which calls `observed` with an empty read:

- `a_fresh_workspace_reads_current`: one issue created through a transaction → `Current`,
  `revision == head`.
- `an_outside_commit_reads_behind_until_caught_up`: commit a file with `Repo::add` and
  `Repo::commit` outside any transaction → `Behind`, `revision != head`; after `catch_up()` →
  `Current`.
- `a_stopped_rebase_reads_rebasing`: make two branches that change the same line of a plain
  `notes.txt`, run `git rebase` through `Repo::git` so it stops on the conflict →
  `Rebasing`. `git rebase --abort` afterwards → `Current` after `catch_up()`.

### 5. One projection of an issue: identity, readiness, blockers, body, budget

`dit-core`: `page.rs` becomes `page/`; `issue_context`, `issue_context_current` with
`DitError::NotCurrent`, both renderers, `ai_page` delegating; `readiness_of`. `questions` and `comments` are present and
empty until commit 6. `decisions`, `related` and `code` carry today's rules in the new shape
(decision pages and digests found through the links as now, title matches only), so the moved
test below still passes; commits 7 and 8 replace those rules.

Tests in the new `crates/dit-core/tests/core/page.rs`:

- Move `the_context_page_reads_within_a_budget_and_names_its_cuts` here. Change only its
  closing-line assertion: at budget 40 the text contains
  `ai page <the issue's full id> --budget 3000` and does not contain `page #2`.
- `an_ambiguous_reference_is_refused`: two issues forced to one number (the helper
  `force_number` in `tests/core/numbers.rs:31`; lift it to `main.rs`) →
  `issue_context("#N")` is `Err(DitError::Ambiguous { .. })`; by full id it is `Ok`.
- `missing_cancelled_and_unnumbered_blockers_are_named`: A cancelled; B created under
  `Numbering::OnMerge` so it has no number, status todo; C created then removed with
  `delete_issue`; D done. The issue is blocked by all four. JSON `blockers.total == 4`;
  states by id are `cancelled`, `waiting`, `missing`, `satisfied`; order is missing, cancelled,
  waiting, satisfied; the missing one has `reachable == false`, `title == null`, a 7-character
  `short_ref`; B has `number == null`. Text contains B's short ref and no `" # "` or line
  starting with `# `. `readiness.state == "blocked"`.
- `an_unnumbered_issue_is_headed_by_its_short_ref`: text line 1 starts with the short ref.
- `a_zero_budget_returns_identity_and_omission_counts`: long body, 2 blockers, budget 0 →
  `budget.used == 0`; `issue.id` present; `blockers.availability == "omitted"`,
  `omitted.budget == 2`, `items == []`; `body.shown == 0`, `body.text == ""`,
  `body.omitted.budget == body.total`; `budget.next == 3000`; `budget.retry.shell` ends with
  `--budget 3000`. The text form contains the title and `--budget 3000`.
- `the_default_budget_shows_everything_that_fits`: same fixture, budget 3000 → blockers
  `complete`; `used <= 3000`.
- `an_empty_section_is_complete_not_omitted`: an issue with no blockers at budget 0 →
  `blockers.availability == "complete"`, `total == 0`.
- `a_unicode_body_is_cut_on_a_line`: body of 400 lines mixing Indonesian text, `下書きを復元`,
  emoji and `"quotes"`; budget 200 → `body.text` is a prefix of the body ending at a line end;
  `serde_json::from_str(&to_string(json))` round-trips; `used <= 200`.
- `every_body_line_costs_at_least_one_token`: a body of 300 one-character lines at budget 100
  shows exactly 100 lines.
- `the_budget_has_a_range`: `issue_context` with budget 20001 is `Err(Refuse)`;
  `ai_page(ref, usize::MAX)` is `Ok`.
- `no_answer_exceeds_the_byte_cap`: a title of 5000 `"`, 200 long assignees, a body of 300000
  bytes made of `"` and `\u{1}`, 60 blockers with long titles, budget 20000 → both forms are at
  most `MAX_CONTEXT_BYTES`.
- `the_same_revision_renders_the_same_bytes`: build the JSON twice from one `Dit`, and once
  from a second `Dit::open` on the same path, with the same request (`now` fixed) → three
  equal strings.
- `the_page_names_its_revision`: `index.state == "current"`, `revision == head ==
  Repo::head()`.
- `a_settled_read_fails_while_a_rebase_is_stopped`: the fixture of commit 4 →
  `issue_context_current` is `Err(DitError::NotCurrent { .. })`; `issue_context` is `Ok` with
  `index.state == "rebasing"`; text contains `index: rebasing`.
- `a_settled_read_catches_up_first`: commit any file with `Repo::add` and `Repo::commit`,
  outside a transaction → `issue_context` answers with `index.state == "behind"`;
  `issue_context_current` answers with `current` and `revision == head`.
- `a_permalink_survives_a_renumber`: two issues share a number; record
  `issue.permalink.path` of the younger by full id; `renumber_duplicates()`; the same request
  by full id returns the same `issue.id` and `permalink.path`, and a different `number`.
- `an_issue_past_five_hundred_is_reachable`: write 501 issue files and
  commit them once with git, as a pull brings them, then open the workspace (a transaction of
  501 issues runs a few git processes per file and takes ten seconds). The last is `#501`. `dit.query("number = 501", None)` returns it;
  `issue_context(<its full id>)` is `Ok`; an issue blocked by it lists it in `blockers` with
  `number == 501`.

### 6. Comments and open questions on the page

`dit-core`. Tests in `tests/core/page.rs`:

- `a_follow_up_comment_is_navigable`: 7 comments, the last `"Changed requirement: seven
  days."` → `comments.total == 7`, `shown == 5`, `omitted.limit == 2`, `order ==
  "newest_first"`, `items[0].excerpt` starts with `Changed requirement`, `items[0].locator`
  is `{kind: comment, id: <its id>, issue: <issue id>}`, `more[0].argv` ends with
  `["issue", "show", <full id>]`.
- `comments_stay_navigable_without_excerpts`: budget 0 → `shown == 0`, `total == 7`,
  `more` not empty. A budget that fits the items only without excerpts → `excerpt == null` on
  each shown item.
- `an_unanswered_thread_is_an_open_question`: an issue assigned to `farid`; a comment by `pm-1`,
  no answer → `questions.total == 1`; after `farid` replies → 0. The existing inbox test passes
  unchanged.

### 7. Decisions listed once, with supersession and conflicts; related pointers

`dit-core`. Pages are written with `crate::write_doc`. Tests in `tests/core/page.rs`:

- `a_decision_linked_both_ways_is_listed_once`: page `docs/decisions/gate.md` (`kind: adr`)
  links the issue under `## Applies to`; the issue body links `[[docs/decisions/gate]]` →
  `decisions.total == 1`, `linked == ["from_issue", "from_page"]`, `applies_to == true`.
- `a_page_named_without_its_extension_is_found`: only the issue links, as
  `[[docs/decisions/gate]]` → 1 decision.
- `a_superseded_decision_is_marked`: `gate-v2.md` names `[[docs/decisions/gate]]` under
  `## Supersedes` and does not link the issue → 2 items; `gate-v2` first, `active`,
  `linked == ["successor"]`; `gate` `superseded`, `superseded_by == ["docs/decisions/gate-v2.md"]`.
- `two_successors_are_a_conflict_with_no_winner`: `gate-v2.md` and `gate-alt.md` both
  supersede `gate.md` → both `conflict`, `gate` `superseded`,
  `conflicts == [{kind: "competing_successors", paths: [alt, v2], over: gate}]`. Then
  `gate-v3.md` supersedes both → `v3` `active`, the others `superseded`, `conflicts == []`.
- `a_supersession_cycle_is_a_conflict`: A supersedes B, B supersedes A → both `conflict`, one
  `cycle`.
- `a_link_outside_the_supersedes_section_supersedes_nothing`: `gate-v2.md` mentions
  `[[docs/decisions/gate]]` in its Context only → `gate` stays `active`.
- `decisions_are_read_at_the_revision`: after the fixture is committed, overwrite
  `docs/decisions/gate.md` on disk with `kind: note` without committing → the page still
  lists it as a decision.
- `a_dotdir_workspace_finds_its_decisions`: `Dit::init_with_layout(.., DataLayout::DotDir)`,
  the both-ways fixture → `decisions.total == 1`, locator path `docs/decisions/gate.md`.
- `a_missing_page_is_unreachable_not_absent`: the issue links `[[docs/decisions/nope.md]]` and
  `[[nope]]` → `related` has one `doc` item with `reachable == false`,
  `unreachable_reason == "missing"`; `unresolved_links == 1`.
- `related_pointers_are_typed_and_ordered`: an epic, a child, an issue it blocks, a digest page
  it links, a comment elsewhere naming it → relations in the order `epic`, `child`, `blocks`,
  `links_to`, `linked_from`; the digest has `doc_kind == "digest"`; a blocker it links is not
  repeated here.
- `pages_past_the_read_limit_are_counted_not_guessed`: 130 notes link the issue →
  `related.total == 130`, `pages_not_read == 2`, the section is `partial`.
- `competing_successors_are_found_past_the_first_step`: B and C supersede A, D supersedes B →
  C and D are `conflict` over A; E supersedes C and D → E is `active`, no conflict.
- `an_unreadable_successor_leaves_a_decision_unknown`,
  `a_successor_past_the_read_limit_leaves_a_decision_unknown`,
  `successors_are_read_before_ordinary_pages`, `conflicts_past_the_limit_are_counted`,
  `a_page_git_cannot_read_is_an_error_not_a_missing_page`.

Also in this commit: in `crates/dit-core/templates/docs/adr.md`, change the `## Supersedes`
hint to say the records are named as `[[docs/adr/<name>]]` links, because only wiki links are
indexed. `tests/doc_templates.rs` must stay green.

### 8. Code hints with their root's state; the guide

`dit-core`. Tests in `tests/core/page.rs` (fixtures as in
`tests/core/code_map.rs:811-866`):

- `a_linked_root_that_is_not_indexed_is_said`: config registers `code: [{id: other, repo:
  other}]` with `repos:` pointing at a directory that does not exist → `code.availability ==
  "unavailable"`, `reason == "no_indexed_roots"`, `roots == [{id: other, repo: other, state:
  not_indexed}]`, `more` contains `code refresh`.
- `a_confined_workspace_names_the_linked_root_confined`: the linked checkout exists and was
  refreshed; `confine()` → `roots[0].state == "confined"`; no item's locator names root
  `other`.
- `no_code_roots_is_unavailable_not_empty`: default workspace → `reason == "no_code_roots"`,
  `total == null`.
- `pinned_intent_comes_before_title_matches`: a page linked from the issue holds a `dit-map`
  with one entry; the title also matches a file → `items[0].basis == "pinned"`, a later item
  `title_match` with `locators[0].locator.symbol == "run_gate"`.
- `a_pinned_entry_says_what_never_to_touch_and_what_it_left_out`,
  `a_map_that_does_not_parse_is_said`, `code_is_partial_while_a_root_was_not_searched`.
- `equal_matches_in_two_roots_keep_one_order` (in `tests/core/code_map.rs`): two roots with
  the same file path and symbol → `code_where` returns them ordered by root, 20 calls in a row.

Guide, in `crates/dit-core/src/agent.rs` (tests in its `mod tests`):

- Replace the sentence at `agent.rs:371-373` and extend the "Understand an issue" recipe
  (`:468`) with the discovery chain: `dit workspace list` → `dit -W <name> ai brief` →
  `dit -W <name> list '<DQL>'` → `dit -W <name> ai page <ref> [--format json]` →
  `dit -W <name> issue related <ref>` → `dit -W <name> issue show <ref>` for the comments and
  history. Say: quote `'#<n>'` in a shell; the page's own follow-ups use the full id; a
  comment is discussion until a decision page records it; a `conflict` between decisions is a
  question for the decider; `index.state` other than `current` means read again; a
  browser link opens the same issue after sign-in.
- Test `the_spec_teaches_the_context_page`: the spec contains `dit ai page '#<n>'`,
  `--format json`, `issue related '#<n>'`, `index.state`, and that no record settles a
  conflict.
- Add an `unreleased` line to `changelogs/agent-news.md`.

### 9. `dit ai page --format json`, and the docs

`dit-cli`, docs, one web test.

- `cli.rs`: `#[derive(Clone, Copy, ValueEnum)] pub(crate) enum OutputFormat { Text, Json }`;
  on `Page`: `#[arg(long, value_enum, default_value_t = OutputFormat::Text)] format`, and
  `budget: u32` with `default_value_t = 3000` and
  `value_parser = clap::value_parser!(u32).range(0..=20000)`.
- `commands/mod.rs`: `pub(crate) fn workspace_name(dit: &Dit) -> Option<String>`: the
  registry entry whose canonical path equals `dit.root()`; `None` when the registry cannot be
  read or has no such entry.
- `commands/ai.rs`: build the request (`workspace: workspace_name(&dit)`, `base_url: None`),
  call `issue_context_current`, print `to_text()` or the compact JSON plus a newline.
- `main.rs`: `NotCurrent` exits 3.

Tests in `crates/dit-cli/tests/cli.rs`:

- `the_context_page_prints_text_by_default_and_json_on_request`: `ai page '#1'` starts with
  `#1 `; `ai page '#1' --format json` is one line that parses, with `schema ==
  "dit.issue-context"`, `version == 1`, `workspace.name` equal to the name `dit init`
  registered.
- `both_formats_answer_at_the_default_and_the_minimum_budget`: four runs (`text`/`json` ×
  default/`--budget 0`) all exit 0; the two JSON answers have the same `issue.id`; at 0 every
  section with `total > 0` is `omitted`.
- `a_budget_outside_the_range_is_refused`: `--budget 20001` and `--budget -1` exit non-zero
  with clap's message; `--budget 18446744073709551615` too.
- `an_ambiguous_number_is_refused_naming_both`: non-zero exit, stderr names both ids.
- `a_generated_follow_up_runs_in_a_shell` (`#[cfg(unix)]`): take
  `sections.comments.more[0].shell` from the JSON; run `sh -c <it>` with the test binary's
  directory first in `PATH` and the test's `XDG_CONFIG_HOME`; exit 0 and stdout contains the
  comment text. Run it from a different directory than the workspace, so `-W` is what finds
  it.

Web: in `apps/web/src/lib/router.test.ts`, `a full id is a permanent issue link`:
`workspaceHref("acme") + routeToHash({ name: "issue", id })` equals
`/w/acme/#/issue/<id>` for a 26-character id, and `parseHash` returns the same id. Run
`just web-test`.

Docs in the same commit: `changelogs/unreleased/structured-issue-context.md`; a row in
`docs/adr/README.md` for 0039, accepted by the owner; a row in `docs/module-map.md`
("The context page (`dit ai page`)" → `crates/dit-core/src/page/`); `DESIGN.md` §16.2 gains
`issue_context`, and Appendix D gains `locator` and `revision`.

### 10. Judge held issues at the requested gate

`dit-core`, `dit-cli`. Section 9.1. Test in `tests/core/coordination.rs`
(`proof: required` fixture as in `tests/core/morse/run.rs:394`):

- `held_issues_are_judged_at_the_requested_gate`: blocker in `review`; waiter in `todo` with
  `needs_scenarios: [s]`, an `env`, no proof. `ready(None, Some("review"))` does not contain
  the waiter; `unproven(None, Some("review"))` does; `unproven(None, None)` does not.

CLI test `ready_until_names_what_is_held_for_proof`: `dit ready --until review` prints the
waiter under `held until proven`.

### 11. One guard for the claim and for "can I pick this"

`dit-core`. Section 9.2, a refactor: `ClaimRefusal`, `claim_refusal`, `claim` calling it. No
new test; `claim_guards_readiness_exclusivity_and_renewal` and
`a_stale_claim_is_takable_and_renew_on_foreign_stale_is_refused` pass unchanged.

### 12. `dit ready --format json`

`dit-core`, `dit-cli`, guide. Section 9.3. Tests in `tests/core/coordination.rs`, `now` fixed
in the request:

- `the_ready_list_orders_by_priority_then_number`: p2 `#1`, p0 `#2`, no priority `#3` →
  `#2`, `#1`, `#3`.
- `a_live_claim_by_another_actor_is_not_pickable`: `be-1` claims; for actor `fe-1`:
  `claim.state == "live"`, `pickable == false`, `not_pickable_reason == "claimed_by_other"`,
  `claim_command == null`; for `be-1`: `pickable == true`. With `now` 20 minutes later:
  `claim.state == "stale"`, `pickable == true` for `fe-1`. Then `claim(&id, "fe-1", default)`
  with the live claim returns `Err(Refuse)`: the transaction arbitrates.
- `an_issue_ready_only_under_until_is_not_pickable`: the `review` fixture,
  `until: Some("review")` → in `ready`, `gate.effective == "review"`,
  `gate.overridden == true`, `pickable == false`,
  `not_pickable_reason == "blocked_at_configured_gate"`.
- `a_proof_held_issue_is_listed_under_the_override`: the fixture of commit 10 → in `held`,
  `readiness == "unproven"`, `unproven_scenarios == ["s"]`,
  `not_pickable_reason == "unproven"`.
- `an_issue_past_five_hundred_is_in_the_ready_list`: the 501-issue fixture, the last one in
  `todo` → present.

CLI test `ready_prints_json_on_request`: one line, `schema == "dit.ready"`, and the text
output without the flag is byte-equal to before. Guide: the "Do the work" recipe mentions
`dit ready --format json`; one `unreleased` news line; a changelog entry.

### Acceptance, mapped

| Acceptance item | Commit and test |
| --- | --- |
| Long issue, unresolved dependency | 5 `missing_cancelled_and_unnumbered_blockers_are_named` |
| Comment with new context; comment navigation | 6 `a_follow_up_comment_is_navigable`, `comments_stay_navigable_without_excerpts` |
| One ADR linked both ways; no duplicate ADR | 7 `a_decision_linked_both_ways_is_listed_once` |
| Superseded decision; conflict | 7 `a_superseded_decision_is_marked`, `two_successors_are_a_conflict_with_no_winner`, `a_supersession_cycle_is_a_conflict` |
| Inactive linked code root | 8 `a_linked_root_that_is_not_indexed_is_said`, `a_confined_workspace_names_the_linked_root_confined` |
| Unicode body | 5 `a_unicode_body_is_cut_on_a_line` |
| Both formats, default and minimum budget | 9 `both_formats_answer_at_the_default_and_the_minimum_budget` |
| Omission status | 5 `a_zero_budget_returns_identity_and_omission_counts`, `an_empty_section_is_complete_not_omitted` |
| Deterministic ordering for a fixed revision | 5 `the_same_revision_renders_the_same_bytes`; 8 `equal_matches_in_two_roots_keep_one_order` |
| Ambiguous references refused | 5 `an_ambiguous_reference_is_refused`; 9 `an_ambiguous_number_is_refused_naming_both` |
| Permanent locator after a renumber | 5 `a_permalink_survives_a_renumber`; 9 web test |
| Missing, cancelled, unnumbered blockers | 1; 5 `missing_cancelled_and_unnumbered_blockers_are_named` |
| Proof gate override | 10 `held_issues_are_judged_at_the_requested_gate`; 12 `a_proof_held_issue_is_listed_under_the_override` |
| Live claim | 12 `a_live_claim_by_another_actor_is_not_pickable` |
| Follow-up command round-trips in a shell | 3 `a_quoted_word_round_trips_through_sh`; 9 `a_generated_follow_up_runs_in_a_shell` |
| Past issue 500 by DQL and full id | 5 `an_issue_past_five_hundred_is_reachable`; 12 |
| Index rebuild: consistent output or tested retry | 4 (three tests); 5 `a_settled_read_fails_while_a_rebase_is_stopped`, `a_settled_read_catches_up_first` |

## 11. Where the improvement review and the source disagree

The review is `docs/plans/agent-context-and-vps.md`, task A.

| The review says | The source shows |
| --- | --- |
| The blockers loop skips missing targets | It also hides every blocker in an exit status, so a cancelled blocker vanishes while `dit claim` reports it broken (`page.rs:61`; reproduced) |
| Documents use "the indexed document path" | Pages are not indexed. Only their links, flow shapes, scenarios and maps are (`maintenance.rs:718-733`). The page's title and kind come from the working tree (`docs.rs:93-104`). The design reads committed pages at the revision |
| A workspace revision describes the indexed content | There is no single revision: two watermarks (`state`, `events`), a write path that updates rows before its watermark, a code map refreshed on its own, and workflow and config read from disk. Section 3 states what can be claimed |
| Reuse the existing route builders | They are TypeScript (`router.ts`, `workspace.ts`). Rust mirrors the shape and one web test pins it |
| Open questions are a section | No issue type or field marks a question. The nearest derived fact is the inbox's unanswered threads; the design uses that |
| Stalled blockers | No such notion in the code. The design reports `cancelled` (a broken dependency, ADR 0015) and each blocker's claim state |
| `dit ready` should use the same gate for both lists | Confirmed. In addition, `dit claim` always uses the configured gate and never checks proof, so "ready" under `--until` is not claimable without `--force` (`coordination.rs:455`; reproduced) |
| Decision list comes from ADR backlinks and wiki paths | Also: a page linked the documented way, without `.md`, is silently dropped (reproduced), and under the `dotdir` layout a backlink's source path starts with `.dit/`, which `read_doc` rejects (read, not run) |
| `--budget 1` returns the full heading | Confirmed. Also `budget * 2` is unchecked (`page.rs:204`) and short lines cost nothing (`page.rs:15-17`) |
| Full ids should be confirmed end to end | Confirmed (`routes/issues.rs:74`, `router.ts:162-189`) |
| — | ADR 0018 says an ambiguous reference exits 2; `main.rs:34-40` exits 1 for it. Not changed here; the tests assert a non-zero exit only |

## 12. Questions for the owner

Each has a recommendation, and the plan proceeds on it.

1. **A page that cannot be brought to `HEAD`.** After three attempts, fail with exit 3
   (recommended: a text reader cannot be relied on to notice a "stale" label), or print the
   answer labelled `behind`? While a rebase is stopped on a conflict this makes `dit ai page`
   fail until someone resolves it.
2. **Two records superseding the same record.** Flag as `conflict` (recommended), although a
   deliberate split of one decision into two will be flagged too, until one names the other or
   a third replaces both.
3. **`dit claim` and `--until`.** Leave the claim guard on the configured gate and report
   `pickable: false` (recommended), or give `dit claim` an `--until` of its own? The second is
   a behaviour change to a write path and deserves its own decision.
4. **Budget numbers.** Minimum 0, maximum 20000 tokens, 262144-byte cap (recommended). A
   minimum above 0 would make "minimum budget" return some content but adds a number to
   explain.
5. **Ids in generated commands.** Full ids (recommended: permanent, unambiguous, shell-safe)
   instead of `'#12'`, which people read more easily.
6. **Supersession by wiki link only.** A plain Markdown link under `## Supersedes` is not seen
   (recommended for now; indexing Markdown links is a larger change to ADR 0033).

## 13. What is not verified

- The orderings that the freshness claim rests on were read in the source, not exercised under
  concurrent processes. The tests cover the observable states, not an interleaving.
- The `dotdir` backlink defect was found by reading; commit 7's test will confirm it.
- The byte cap's bound is argued in section 7 and tested with one hostile fixture, not proven
  for every input; the renderers' final check is the backstop.
- Nothing here was built or run against the new code; this is a design.
