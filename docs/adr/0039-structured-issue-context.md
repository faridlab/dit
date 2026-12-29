---
id: 0039
title: "The context page is one projection with a versioned JSON form, typed locators and a stated revision"
status: accepted
date: 2026-12-29
supersedes: null
---

## Context

`dit ai page <ref>` is the read an AI session starts a task with. `Dit::ai_page` builds it as
one string (`crates/dit-core/src/page.rs`). Reading the code and running it in a throwaway
workspace (see Verification) shows what a reader cannot tell from that string:

- **Dependencies.** A blocker missing from the index is skipped (`page.rs:58-60`). A cancelled
  blocker is skipped too (`page.rs:61` hides every exit status), although `dit claim` calls it
  a broken dependency and refuses. A blocker without a number prints a bare `#` (`page.rs:65-69`).
- **Decisions.** An ADR page linked from the issue and linking back is listed twice
  (`page.rs:85-108`). A page named the documented way, `[[docs/decisions/gate]]` without `.md`
  (`crates/dit-parse/src/links.rs:1-2`), is dropped, because `read_doc` needs the `.md`
  (`page.rs:210-221`). A decision another ADR supersedes looks the same as the one that
  replaced it.
- **Comments.** None are shown or counted, so a requirement changed in a comment is invisible.
- **Budget.** The header is always written, so `--budget 1` returns more than one token. The
  closing line suggests `dit ai page #3 --budget 2`: unquoted, a POSIX shell reads `#3 …` as a
  comment. `budget * 2` is unchecked (`page.rs:204`), and `tokens()` rounds down, so a line
  under four bytes is free (`page.rs:15-17`).
- **References.** The issue is found with `Dit::get` (`page.rs:26`), which takes the first of
  several issues sharing a number. ADR 0018 requires `Dit::resolve` for this.
- **Freshness.** Nothing says which commit the answer describes. The page titles come from
  the working tree (`crates/dit-core/src/docs.rs:93-104`), so an uncommitted edit shows.
- **Format.** There is no machine-readable form: `--format json` is refused.

A team server will later serve the same read to remote clients, and an authored per-issue
brief will be added to it. Both need one stable contract instead of a second assembler.

Invariants in play: I2 (reads answer from the index), I5 (nothing derived is stored), I7 (no
field names something to run). None is changed by this decision.

## Options considered

How the output is produced:

| Option | Cost | Consequence |
|---|---|---|
| Keep the string, add a second function that builds JSON | Two assemblers | The two drift; every fix above is made twice |
| **One projection type, a text renderer and a JSON renderer** | One refactor of `page.rs` | Both forms show the same selection; the HTTP read can reuse it unchanged |

What the budget covers:

| Option | Consequence |
|---|---|
| The whole serialized payload | Identity and omission counts compete with content; a small budget returns an answer that cannot say what it left out |
| **Optional content only, inside a bounded fixed envelope and a hard byte cap** | Any budget, including 0, returns who the issue is and what was omitted; the size is still bounded |

How the answer states its freshness:

| Option | Cost | Consequence |
|---|---|---|
| A new revision counter in the index | Schema bump, every writer updated | Not needed: the state watermark is already the commit the state tier matches |
| A SQLite read transaction around the reads | A new index method | Sound, but the ordering below proves the same thing without it |
| **Read the state watermark first and last, `HEAD` last, compare** | Three cheap reads | A result is `current` only when all three agree and no rebase is in progress |

Where a page's kind, title and `## Supersedes` come from:

| Option | Consequence |
|---|---|
| The working tree (today) | Uncommitted edits leak into the answer; the stated revision would be false |
| A document table in the index | An index version bump for three values per page |
| **The committed page at the stated revision, read through `dit-vcs`** | Matches the revision exactly; bounded number of reads; no schema change. `arrivals` already reads pages this way |

Which decision governs when records disagree:

| Option | Consequence |
|---|---|
| Newest file or newest comment wins | A guess from clocks; ADR 0036 already shows clocks disagree across machines |
| **Report only what the records state: explicit supersession, and structural conflicts with no winner** | The reader sees `superseded`, or `conflict` with the records involved, and asks the decider (agent guide rule 6) |

## Decision

**One projection.** `Dit::issue_context(&ContextRequest) -> IssueContext` assembles the read
once. `IssueContext::to_text()` and `IssueContext::to_json()` render it. `Dit::ai_page(reference,
budget)` keeps its signature and returns the text form. `dit ai page` gains `--format text|json`;
text stays the default. The text form is for people and may change between releases. The JSON
form is the contract.

**A versioned envelope.** The JSON carries `schema: "dit.issue-context"` and `version: 1`.
Sections live in one `sections` object. A reader ignores keys and sections it does not know;
adding one does not change the version. Removing or changing the meaning of a field does.

**Identity is permanent.** The issue is named by its full id, with `short_ref`, a nullable
number, and the workspace name the caller serves it under. Every generated follow-up command
names the issue by full id, never `#N`: a number can be shared (ADR 0018) and can move
(ADR 0038). The reference given by the caller is resolved with `Dit::resolve`, so an ambiguous
one is refused.

**Typed locators.** Every pointer is one of four shapes: an issue (full id), a document
(path), a comment (its id and its issue's id), or code (root, path, optional symbol and line).
Each pointer says whether its target can be reached and, if not, why: `missing`, `unreadable`,
`not_indexed`, `confined`, `not_registered`.

**A stated revision.** The envelope's `index` block holds the commit the state tier of the
index matches, the repository's `HEAD`, and a state: `current`, `behind`, `rebasing` or
`unindexed`. `current` is claimed only when the state watermark read before the content equals
the watermark read after it and equals `HEAD`, and no rebase is in progress. This is sound
because a state rebuild is one index transaction that sets the watermark (ADR 0038), and a
write commits to git before it touches index rows and moves the watermark last. Callers that
need a settled answer use `Dit::issue_context_current`, which catches the index up and retries
at most three times, then fails with a retryable error (`DitError::NotCurrent`, CLI exit 3).
The revision covers issues, comments, links and the pages read for decisions. It does not
cover the code map, which follows other repositories, or `workflow.yaml` and `config.yaml`,
which are loaded from the working tree when the workspace opens.

**Sections say what they left out.** Each section reports `availability` (`complete`,
`partial`, `omitted`, `unavailable`), a total, how many are shown, how many were dropped by
the budget and how many by a fixed limit, and the commands that read the rest. An empty
section is `complete` with a total of 0. A section made from something that could not be read or
searched in full (a comment file that does not parse, a page past the read limit, a code root
that is not indexed) is `partial` and says how much. One that could not be computed is
`unavailable` with a reason. No two of these are the same output.

**Blockers are judged, not filtered.** Every `blocked_by` entry appears with a state:
`missing` (not in the index), `unreadable` (its file does not parse), `cancelled` (in an exit status: a broken dependency), `waiting`
(not through the configured gate) or `satisfied`. One function in `dit-model` makes this
judgment and `readiness` uses it, so the page and `dit claim` cannot disagree.

**Comments are navigable, not inlined.** The section gives the count, the five most recent
comments newest first (locator, author, time, and a short excerpt when the budget allows), and
the command that prints the whole discussion. Open questions are the issue's unanswered
threads, by the inbox rule of ADR 0015.

**Decisions follow the written record only.** A page of `kind: adr` linked from the issue, or
linking to it, is listed once, with how it is linked and whether its `## Applies to` names
the issue. A page is `superseded` when another ADR page names it under `## Supersedes`. Two
structures are reported as `conflict`, with no winner chosen: a supersession cycle, and two
records that both supersede the same record, directly or through others, with no later record
superseding both. A decision that a page linking to it may have replaced is `unknown`, never
`active`, when that page could not be read. Nothing is
inferred from dates, file order or comments. A page name is accepted with or without `.md`.

**Code hints rank authored evidence first.** Entries of a `dit-map` held by a page linked with
the issue come first (`pinned`), with the paths they say never to touch and why; title-word matches come second and are labelled
`title_match`. Every configured code root is listed with its state, so a linked root that is
not indexed, or one a team server will not read (ADR 0037), is said instead of silently
contributing nothing.

**The budget is a contract.** Unit: tokens, one per four bytes of an item's compact JSON,
rounded up. It covers section content only. Minimum 0, default 3000, maximum 20000; a value
outside the range is refused. No rendered answer exceeds 262144 bytes. Sums saturate. No
allocation is sized by the requested number.

**Follow-up commands are built, never copied.** A command is an argument list made from
constants, the workspace name, full ids, validated document paths and filtered search words.
Its shell form quotes every argument that needs it with POSIX single quotes.

**`dit ready --format json` follows as its own change.** It fixes `dit ready --until`, which
lists ready issues under the requested gate and proof-held issues under the configured one,
and adds priority, claim state and whether a plain `dit claim` by the caller would succeed.
The claim transaction stays the only arbiter of who holds an issue.

The implementation spec is `docs/plans/structured-issue-context.md`.

## Consequences

- An integration can parse one document and follow typed locators instead of scraping text.
- A reader can tell an empty section from one that was cut or could not be computed.
- The page no longer shows uncommitted page edits. A decision page appears after it is
  committed.
- Reading decisions costs two git processes per batch of pages, at most 128 pages per call. A
  git failure fails the read; it is not reported as a missing page.
- `dit ai page` now fails with exit 3 when the index cannot be brought to `HEAD` within three
  attempts, for example while a rebase is stopped on a conflict. Before, it answered from
  whatever the index held.
- The text of the page changes: the header names the short ref of an unnumbered issue, the
  closing line is shell-safe, cancelled and missing blockers appear, comments are counted.
  Scripts that parsed the old text should move to `--format json`.
- Only wiki links under `## Supersedes` count as supersession. A plain Markdown link there is
  not indexed (ADR 0033) and is not seen. The ADR template says so from this change on.
- A bare page name such as `[[gate]]`, which the browser resolves by unique suffix, is listed
  as an unresolved link, not followed.
- Two records that replace the same record are flagged as a conflict even when they are a
  deliberate split. The flag asks for a human answer; it never blocks work.
- No index schema change, no new dependency, no new cross-crate edge.

## Verification

Run with the installed `dit 0.21.0` in a throwaway workspace on 2026-12-29.

A cancelled blocker is hidden by the page and refused by the claim. `#3` is blocked by `#1`
(cancelled) and `#2` (in review):

```
$ dit ai page '#3' | head -4
#3 Ship the gate — todo

waits on:
  #2 Review me first — review
$ dit claim '#3'
dit: blocked — blockers not through the gate: 5N2VT9J; broken dependencies (cancelled or gone): WB38NSZ. Clear the blockers, or pass --force to claim anyway
```

One ADR linked both ways is listed twice, the superseded record is not marked, and the link
written without `.md` is dropped. `gate.md` and `gate2.md` both link the issue, `gate2.md`
names `gate.md` under `## Supersedes`, and a comment on the issue links
`[[docs/decisions/gate]]`, `[[docs/decisions/gate.md]]` and a page that does not exist:

```
$ dit ai page '#3' | sed -n 6,9p
decisions that apply:
  docs/decisions/gate.md — One gate
  docs/decisions/gate2.md — Two gates
  docs/decisions/gate.md — One gate
```

The comment itself is not shown or counted anywhere on the page.

The minimum budget and the suggested command:

```
$ dit ai page '#3' --budget 1
#3 Ship the gate — todo
+1 waits on, 3 decisions that apply, 49 body lines cut: run `dit ai page #3 --budget 2`
$ dit ai page '#3' --format json
error: unexpected argument '--format' found
```

`dit ready --until` and `dit claim` use different gates. `#3` is blocked by `#2`, in review:

```
$ dit ready --until review
#3         (unlaned) Ship the gate
$ dit claim '#3'
dit: blocked — blockers not through the gate: 5N2VT9J. Clear the blockers, or pass --force to claim anyway
```

The freshness argument rests on two orderings in the source, both read, not run: a state
rebuild wraps the wipe, the refill and the watermark in one index transaction
(`crates/dit-core/src/maintenance.rs:611-616`, `:759`), and a write commits to git before it
changes index rows and moves the watermark last (`crates/dit-core/src/lib.rs:503-505`,
`:621-625`). The tests in the plan pin the observable result: an outside commit is reported
`behind`, a stopped rebase is reported `rebasing` and never settles.
