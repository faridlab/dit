---
id: 0041
title: "An issue may carry an authored AI context: one optional, versioned `ai_context` block in its frontmatter, five fields, whole-block conflicts"
status: accepted
date: 2026-12-29
supersedes: null
---

**Scope, 2026-12-29.** Accepted with the five fields below. The storage, the facade, the
section of the context page, the lane check and the command line are built first. The HTTP
writes, the `ai_context` field on the issue read and the web section wait for a pilot to show
that people write these blocks and that they help.

## Context

The context page (`dit ai page`, ADR 0039) shows an AI session what surrounds an issue. What
the issue itself asks for still comes from its body, which was written for people. A scan of
four workspaces (3,465 issues) found a body on every issue, 794 bodies of 20 lines or more, and
a heading naming acceptance in 680. No issue states what is out of scope in a place a program
can find, and none names the code to start from except in prose.

The request is an optional short statement per issue, written and reviewed by a person, that
the context page shows first. A later pilot measures whether it helps. Until then nothing may
depend on it: 3,465 issues without one must read, merge and become ready exactly as today.

Invariants in play:

- **I5** (nothing derived is stored). The block holds only what an author asserts.
- **I7** (no field names something to run or fetch). The block holds paths.
- **I8** (unknown frontmatter survives). A client released before this change must keep the
  block byte for byte.
- **I6** (the merge driver never leaves `%A` as it was on failure). The change to the driver
  below touches what a conflict looks like, not when one is raised or the failure path.

None is changed by this decision.

## Options considered

### Where the block is stored

Each row was checked in the source; rows marked *run* were reproduced with released binaries
(Verification).

| Behaviour | `ai_context` in the frontmatter | A `dit-ai` fence in the body |
|---|---|---|
| A client that does not know it edits a field, comments, claims | Kept byte for byte (*run*, `dit 0.12.0` and `0.21.0`) | Kept: it is body text |
| Someone replaces the body (`PUT /api/issues/{id}/body`, the rich editor) | Untouched: `set_body` never writes frontmatter (`crates/dit-store/src/store.rs:513-528`) | **Deleted**, unless the new body repeats it. Every body write would need special handling |
| `dit fmt` | Never formats frontmatter (`crates/dit-parse/src/fmt.rs:1-6`) | Formats around it; the fence is kept |
| Two branches edit different lines of it | **A conflict on the whole field** (*run*) | **Merged line by line without a conflict** (*run*): one side wrote "expires after seven days", the other "never expires", and the result held both |
| One branch removes it, the other edits it | A conflict (*run*) | Depends on which lines moved |
| Rich editor | Never sees it | Shows a code block a keystroke can break or delete |
| The description people read | Unchanged | A block of YAML in the middle of it |
| Two blocks in one issue | Cannot happen: one key | Has to be defined and tested |
| Index | One new column, rebuilt by the existing version bump | No change; the fence is parsed out of the body on every read |
| Body on the context page | Unchanged | The fence would be shown twice, or cut out of the body by another rule |

The fence loses on the two rows that matter most: a body replacement deletes it silently, and a
concurrent edit merges two versions of a requirement silently. **Frontmatter is chosen.**

### Flat keys or one block

| Option | Consequence |
|---|---|
| Flat keys (`ai_summary`, `ai_acceptance: […]`) | The merge driver merges lists as sets and scalars by commit order (`crates/dit-vcs/src/merge_driver.rs:261-273`, `:295-313`). Two rewrites of the criteria become a union of both, with no conflict. Presence, clearing and the version need five keys to agree |
| **One nested block** | Present, absent and cleared are one key. Two different edits are a conflict a person settles (`merge_driver.rs:275-280`). The version sits inside the thing it versions |

### Which fields

The plan proposed `summary`, `scope.in`, `scope.out`, `acceptance` and `pointers` (a list of
`kind` and `ref`). Each field was asked: does the issue already say this somewhere DIT reads?

| Proposed | Verdict | Why |
|---|---|---|
| `version` | Keep | Lets this block change shape without a workspace migration (`DESIGN.md` §18) |
| `summary` | Keep, required | The one sentence that fits any budget. Refused when it repeats the title |
| `scope.in` | **Drop** | It restates the summary and the title |
| `scope.out` | Keep as `out_of_scope` | Almost never written in a body; it stops work nobody asked for |
| `acceptance` | Keep, optional | Left empty when the body already lists the criteria |
| `pointers`, kind `doc` | Keep as `docs`, a list of page paths | Says "read this first". Indexed as a link from the issue, so a page is named in the body or here, never both |
| `pointers`, kind `code` | Keep as `code`, a list of `<root>:<glob>` (ADR 0025) | No other per-issue place names code |
| `pointers`, kind `issue` | **Drop** | `blocked_by`, `fed_by`, `epic` and wiki links already say it, and the page already shows them |
| `pointers`, kind `comment` | **Drop** | An author who knows a comment changed the requirement should rewrite the criteria |
| Readiness, status, labels, assignment, claims, decision precedence, revisions, generated summaries | Never | Stored elsewhere or derived (I5) |

`docs` and `code` are two typed lists rather than one list of `kind`/`ref` objects because the
frontmatter parser holds scalars and lists of strings one level down and nothing deeper
(`crates/dit-parse/src/frontmatter.rs:9-14`). Two lists stay inside what that audited parser
already reads and writes; a list of objects would need a second parser on the write path.

### Who asks for diagnostics

| Option | Consequence |
|---|---|
| A per-lane setting in `workflow.yaml` that turns warnings on | A stored policy before the pilot has shown what to ask for; every clone then shows warnings on old issues of that lane |
| **A command the reader runs for one lane** | Nothing stored, nothing shown unasked, readiness code untouched. A stored setting can follow the pilot |

## Decision

**Storage.** One optional top-level frontmatter key, `ai_context`, holding a block mapping. It
is the only form; there is no fence.

**Schema, version 1.**

| Key | Type | Required | Limit |
|---|---|---|---|
| `version` | integer | yes | must be `1` |
| `summary` | text, one line | yes | 1 to 280 characters |
| `acceptance` | list of text | no | at most 10 items, each 1 to 280 characters |
| `out_of_scope` | list of text | no | at most 10 items, each 1 to 280 characters |
| `docs` | list of page paths | no | at most 8, each at most 200 bytes |
| `code` | list of `<root>:<glob>` | no | at most 8, each at most 200 bytes |

All text together is at most 4000 bytes, so a block fits the default budget of the context
page (held by a test with a full block in three-byte characters and eight titled pages; only a
text made mostly of quotes and backslashes, which JSON doubles, could pass it). Text is plain: no Markdown, no line breaks, no
control characters, none of the controls that reorder text. A page path
is what a wiki link names (`docs/decisions/draft-retention.md`). A code pointer is a
code root's name and a glob inside it. Neither can be a URL, a command or a path outside the
workspace (I7).

**What a reader finds.**

| In the file | State | Shown | Editable through DIT |
|---|---|---|---|
| No key, or an empty key | `absent` | Nothing; the body is the description | Yes |
| A block that follows the schema | `present` | The block | Yes |
| A block that breaks a rule, or a value that is not a mapping | `invalid` | The problems, never the content as a brief | Yes when its lines are `key: value` entries. Otherwise remove it first, or fix the file |
| `version` other than `1`, also when the other lines cannot be read | `unsupported_version` | The version it names | No. Upgrade DIT, or edit the file |

An invalid block never makes the issue unreadable: the issue parses and its other fields work.
Unknown keys inside a version 1 block are ignored by readers and kept byte for byte by
writers, like unknown frontmatter keys one level up.

**Writing.** Through the transaction only: `set_ai_context` replaces the known keys and keeps
everything else in the block, `clear_ai_context` removes the key. Setting a block equal to the
stored one writes nothing. In a list that changes, the items that stay keep their lines and
every comment line stays; a comment on the line of a value that was removed or reworded goes with
it, and the command names it. The result is read back before it is saved, and refused when it
does not say what was asked. A summary equal to the title is refused. There is no partial patch:
the author sends the whole brief, which is at most 37 short strings.

**Merging.** The existing rule stands: two different edits of the block are a conflict on the
whole field. The merge driver changes in one respect: a conflict over a nested mapping is
written the way git writes one, with each marker on a line of its own and the whole entry, key
line included, between them. A person (or an editor's "accept" button) keeps one copy, or none
to remove the block, and the file parses. Today the three sides are written after the key with
` | ` between the lines (Verification).

**Links.** The pages in `docs` are indexed as links the issue makes. The decisions section,
the relations and the backlinks then treat them like a wiki link in the body, and a decision
named only here is still judged superseded or active.

**The context page.** A new section, `sections.ai_context`, spent first and whole or not at
all. It says `absent`, `present`, `invalid` or `unsupported_version`; each pointer carries the
locator and reachability of ADR 0039. The JSON stays version 1: the section is an added key.

**Surfaces.** Built now: `dit issue context show | set --file <path or -> | clear | check --lane <lane>`.
After the pilot: `PUT` and `DELETE /api/issues/{id}/ai-context`, and an `ai_context` field on
the issue read; in the browser, a section under the description: everyone reads it, members edit it in a form
with a review step and an explicit save.

**Diagnostics.** `dit issue context check --lane <lane>` lists the open issues of one lane
with the state of their block, whether it lists acceptance, and pointers that cannot be
reached. It always exits 0 and nothing else reads its result. Readiness, `dit ready` and
`dit claim` do not read `ai_context` at all.

**Not built until the pilot reports:** a stored per-lane setting and warnings on the page; any
effect on readiness; a draft assembled from the body; migration of existing issues; pointers to
issues and comments; search over the block; a copy-context button (it needs the HTTP read of
the context page, which is a separate change); a flag on `dit issue new`.

The implementation spec is `docs/plans/issue-ai-context.md`.

## Consequences

- An author can state the outcome, the criteria, what is out of scope and where to start, once,
  in a place every reader and every budget shows first.
- Existing issues are unchanged. An index built by an older binary is rebuilt once on open.
- Two people who edit the same brief on two branches always get a conflict, also when their
  edits would have combined. That is deliberate for a statement of requirements.
- A client older than this change keeps the block and cannot show or edit it. Its merge driver
  still writes a conflict in the old one-line form; both forms mean the same.
- Field history records the whole block as old and new value. Displays shorten it to
  "written", "changed" or "removed".
- A page named in `docs` shows the issue among its backlinks.
- A blank line typed by hand inside the block makes the whole issue file unreadable, in every
  released version (Verification). DIT never writes one. The parser is left as it is, so old
  and new clients keep agreeing on which files parse; the agent guide says so.
- Writing criteria here when the body already lists them is duplication the tool cannot
  prevent. The guide says to leave `acceptance` empty in that case, and the pilot checks it.
- No new dependency, no new cross-crate edge. Index version 14 becomes 15.

## Verification

Run on 2026-12-29 in a throwaway workspace with its own `HOME`, with the released binaries
`dit 0.21.0` and `dit 0.12.0`. The block was written by hand, since neither binary knows it.

**An older client keeps the block.** After `dit issue set` (0.21.0), `dit issue set` and
`dit issue comment` (0.12.0), `dit claim` and `dit claim --release` (0.21.0), the only lines
that differ from the hand-written file are the fields those commands set:

```
$ diff before.md README.md
6c6
< status: todo
---
> status: in_progress
9c9
< updated: 2026-12-29T11:44:13Z
---
> updated: 2026-12-29T11:44:24Z
24a25,26
> priority: p1
> labels: [a, b]
$ dit reindex        # both versions
indexed 2 issues, 1 comments, 24 events at 85b17fc (0 files skipped)
```

The block held Indonesian, Japanese, accented Latin, a quoted item containing `: `, an indented
`#` comment and an unknown nested mapping.

**Only one side edits the block: taken, with a changed key line.**

```
-ai_context:$
+ai_context: $
   out_of_scope:$
     - Faktur yang sudah dikirim$
+    - Draf di perangkat lain$
```

**Both sides edit different lines of the block: a conflict, written on one line a side.**

```
CONFLICT (content): Merge conflict in issues/2026/12/01MB0STYYY-QQ1M-restore-invoice-draft/README.md
ai_context: <<<<<<< ours
  version: 1 |   summary: Pulihkan draf faktur … |   acceptance: |     - OURS acceptance one |   …
||||||| base
  version: 1 |   summary: Pulihkan draf faktur … |   acceptance: |     - Membuka kembali editor … |   …
=======
  version: 1 |   summary: THEIRS summary |   acceptance: |     - Membuka kembali editor … |   …
>>>>>>> theirs
```

One side removes the block and the other edits it: a conflict. Both sides add different blocks
to an issue that had none: a conflict. Both add the same block: merged.

**The fence alternative merges contradictory edits.** A `dit-ai` fence in the body; one branch
changed the summary line, the other a criterion:

```
$ git merge t4
 1 file changed, 1 insertion(+), 1 deletion(-)
summary: The draft expires after seven days
acceptance:
  - Base criterion one
  - The draft never expires
```

**A blank line inside the block hides the issue, in both versions.**

```
$ dit reindex
indexed 1 issues, 0 comments, 37 events at d058dae (2 files skipped)
  skipped issues/…/README.md: line 13: `  acceptance:` is not a `key: value` entry, comment or blank — fix the indentation
```

**History is noisy today.** `dit issue show` prints the whole block as old and new value of an
`ai_context` event:

```
  2026-12-29 ai_context: {  version: 1
```

Not run: versions other than those two (the code that keeps a nested mapping dates from the
first commit of `dit-parse`, before v0.1.0); a body replacement over HTTP against an old
server (read in `store.rs:513-528`); anything in the plan, which is a design, not code.
