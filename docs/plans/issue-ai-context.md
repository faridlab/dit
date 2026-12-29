# Plan: an optional AI context on each issue

**Status:** accepted 2026-12-29; commits 1 to 10 and 13 are built, 11 and 12 wait for a pilot · **Decision:** [ADR 0041](../adr/0041-an-issue-may-carry-an-authored-ai-context.md)

An issue may carry one optional block, `ai_context`, in its frontmatter: a one-line summary,
acceptance criteria, what is out of scope, and the pages and code to read first. A person
writes and reviews it. The context page (`dit ai page`, ADR 0039) shows it before everything
else. Nothing depends on it: an issue without one behaves exactly as today.

**Built now:** the storage, the facade, the section of the context page, the lane check and
the command line. **After the pilot:** the HTTP reads and writes and the web section (6.2, 6.3,
commits 11 and 12). A browser that meets an issue with a block today shows the issue as before
and keeps the block through every edit; a server test holds that.

This document is the implementation spec. File and line references are to the source at commit
`560a45c`. Read ADR 0041 first for why each choice was made.

## 1. Summary of decisions

| | Decision |
| --- | --- |
| **Storage** | One top-level frontmatter key, `ai_context`, holding a block mapping. No fence form. |
| **Fields** | `version` (1), `summary`, `acceptance`, `out_of_scope`, `docs`, `code`. Nothing else in version 1. |
| **States** | `absent`, `present`, `invalid`, `unsupported_version`. An invalid block never makes the issue unreadable. |
| **Write** | `Transaction::set_ai_context` (replace the known keys, keep the rest) and `clear_ai_context`. No partial patch. Not part of `FieldPatch`. |
| **Merge** | Unchanged rule: two different edits conflict on the whole field. The driver writes that conflict the way git does. |
| **Index** | One nullable column holding the entry as written. Index version 14 → 15. `docs` entries are indexed as links from the issue. |
| **Context page** | `sections.ai_context`, spent first, whole or not at all. `dit.issue-context` stays version 1. |
| **CLI** | `dit issue context show \| set --file <path\|-> \| clear \| check --lane <lane>`. |
| **HTTP** (after the pilot) | `IssueDto.ai_context`; `PUT` and `DELETE /api/issues/{id}/ai-context`. |
| **Web** (after the pilot) | A section under the description. Everyone reads; members edit in a form, review, then save. No autosave. |
| **Diagnostics** | `check --lane` only. Nothing stored, exit 0 always, readiness code untouched. |
| **Dependencies** | No new crate, no new cross-crate edge. |

Crates touched: `dit-model`, `dit-parse`, `dit-vcs`, `dit-index`, `dit-store`, `dit-core`,
`dit-cli`; in `dit-server` only a test. After the pilot `dit-server` and `apps/web`. `dit-query`
and `dit-wasm` are not changed.

## 2. The schema, version 1

### 2.1 Keys

| Key | Type | Required | Rule |
| --- | --- | --- | --- |
| `version` | integer | yes | Exactly `1`. |
| `summary` | text | yes | 1 to 280 characters after trimming. What is true when the work is done, in one sentence. |
| `acceptance` | list of text | no | At most 10 items, each 1 to 280 characters. Each is one thing a reviewer can check. |
| `out_of_scope` | list of text | no | At most 10 items, each 1 to 280 characters. |
| `docs` | list of page paths | no | At most 8, each at most 200 bytes, no duplicates. |
| `code` | list of `<root>:<glob>` | no | At most 8, each at most 200 bytes, no duplicates. |

Rules that apply to every text value:

- **Plain text on one line.** No character for which `char::is_control` is true (this covers
  line breaks and tabs), no line or paragraph separator (U+2028, U+2029: `not_single_line`), and
  none of the controls that reorder text (U+202A to U+202E, U+2066 to U+2069:
  `control_character`). Joiners and the direction marks U+200E, U+200F and U+061C are accepted:
  scripts are written with them and they do not reorder what stands around them. It is never rendered as Markdown or HTML.
- **Trimmed.** Leading and trailing white space is removed before a value is checked and
  written.
- **Characters, not bytes.** The 280 limit counts Unicode scalar values (`chars().count()`).
- **Total size.** The byte lengths of `summary`, every item and every pointer add up to at most
  4000.

A **page path** is accepted when, after removing one trailing `.md` and appending `.md`, it
passes `DocPath::parse` (`crates/dit-model/src/doc.rs:51`). It is stored with `.md`. This is
the page a wiki link names; it cannot be a URL, an absolute path or leave the content roots.

A **code pointer** is accepted when `MapPath::parse` (`crates/dit-model/src/code.rs:350`)
splits it and, in addition: the root is 1 to 80 characters of `A-Z a-z 0-9 . _ -`; the glob does
not start with `/`, has no `..` segment, no `\`, and does not contain `://`. It is stored as
`root:glob`. It names a place; DIT never opens it because of this field (I7).

### 2.2 Presence, clearing and bad values

| The file holds | State | Notes |
| --- | --- | --- |
| No `ai_context` key | `absent` | |
| `ai_context:` with nothing after it | `absent` | The same reading every optional key has (`crates/dit-parse/src/issue.rs:164-170`). |
| A scalar or a list (`ai_context: yes`) | `invalid`, problem `ai_context: not_a_mapping` | |
| Lines that do not parse as a mapping (mixed indentation, a tab, a `---` line) | `invalid`, problem `ai_context: unparseable` | |
| The key twice, as a merge without DIT's driver can leave | `invalid`, problem `ai_context: duplicate` | Neither is taken as the brief. A known key twice inside the block is a `duplicate` of that key. |
| No `version` | `invalid`, problem `version: missing` | The form and the CLI always write it. |
| `version` not `1` | `unsupported_version` | Nothing else in the block is read. |
| `version: 1` and a rule of 2.1 broken | `invalid`, one problem per broken rule | A list key holding a scalar or a mapping is `not_a_list`. |
| `version: 1`, every rule kept | `present` | Keys other than the six are ignored and kept. |

A key of the block with an empty value (`acceptance:` and no items) reads as an empty list.
There is no `null`: a list is cleared by sending it empty, which removes its key; the whole
block is cleared with `clear_ai_context`, which removes `ai_context`.

Problem codes: `not_a_mapping`, `unparseable`, `missing`, `empty`, `not_single_line`,
`control_character`, `too_long`, `too_many`, `not_a_list`, `bad_path`, `duplicate`, `too_large`. A problem names
its field (`ai_context`, `version`, `summary`, `acceptance`, `out_of_scope`, `docs`, `code`)
and, for a list item, its 1-based position. Nothing caps the list; the context page shows the first 8 and counts the rest.

A pointer that follows the grammar and names something that does not exist is **not** invalid.
The block is `present`; the context page and `check` report the pointer as unreachable. A
reference can break later through no fault of the block.

### 2.3 What a writer may do in each state

| State | `set` | `clear` |
| --- | --- | --- |
| `absent` | writes the block | does nothing |
| `present` | replaces the six known keys, keeps unknown keys, and comments as in 2.4 | removes the key |
| `invalid`, lines parse as a mapping | same as `present` | removes the key |
| `invalid`, `not_a_mapping`, `unparseable` or written twice | refused: "the stored AI context cannot be read — remove it first (`dit issue context clear`), or fix the file" | removes the key |
| `unsupported_version` | refused: "this AI context was written for version N — upgrade DIT to change it" | refused, same message |

### 2.4 Canonical form on disk

DIT writes the block like this: two spaces of indentation, keys in the order of 2.1, lists as
block sequences, one item a line, values through `serialize_scalar`
(`crates/dit-parse/src/frontmatter.rs:407`). No blank line, no trailing space.

English:

```yaml
ai_context:
  version: 1
  summary: An unsubmitted invoice draft is restored when its editor is reopened.
  acceptance:
    - Reopening the editor restores the most recent unsubmitted draft.
    - A draft older than seven days is not restored.
  out_of_scope:
    - Submitted invoices
    - Drafts on other devices
  docs:
    - docs/decisions/invoice-draft-retention.md
  code:
    - billing:src/drafts/**
```

Indonesian (the second criterion is quoted because it contains `: `):

```yaml
ai_context:
  version: 1
  summary: Draf faktur yang belum dikirim dipulihkan saat editornya dibuka kembali.
  acceptance:
    - Membuka kembali editor memulihkan draf terakhir yang belum dikirim.
    - "Batas waktu: draf yang lebih tua dari tujuh hari tidak dipulihkan."
  out_of_scope:
    - Faktur yang sudah dikirim
  docs:
    - docs/decisions/retensi-draf-faktur.md
```

A reader also accepts what a person may type: a flow list (`acceptance: [a, b]`), another
indentation width, a `#` comment line at any indentation of at least one space, a comment after a
value. A comment on the `ai_context:`
line itself makes the lines below it unreadable, as for every nested key; when `set` fills such
an empty key, the comment moves to its own line above. A writer rewrites a
key only when its value changes, so a hand-written line DIT did not change stays as typed.

In a list that changes, an item that stays keeps its line, its comment included. A comment line
is never dropped: it moves with the item below it; when that item is gone it stays below the item
that stood above it (or first, when there is none); one below the last item stays last. When the
whole list goes, its comment lines stay where it stood. The one thing that cannot be kept is a
comment on the same line as a value that was removed or reworded: `dit issue context set` names
each of those on stderr, and the old text is in git.

One sharp edge is deliberate (ADR 0041, Consequences): **a blank line inside the block makes
the issue file unreadable**, as it does for any nested frontmatter in every released version
(`frontmatter.rs:264-306`). DIT never writes one. The guide text of commit 13 says so.

### 2.5 What the block must never hold

Readiness, status, assignment, labels, claims, which decision wins, an index revision, a
generated summary, a URL, a command, a line number. Reachability of a pointer, the title of a
page and whether a decision is superseded are computed when the block is read (I5).

## 3. What the source does today

| Area | Today | Where |
| --- | --- | --- |
| Unknown key with a nested mapping | Kept as raw lines, `Value::Map` | `crates/dit-parse/src/frontmatter.rs:62-69`, `:264-306` |
| Reading a key's raw lines | Not possible from outside the module | `frontmatter.rs:40-46` (`Entry` is private) |
| Writing a block under a key | Only by passing `"\n" + lines` to `set_raw`, which leaves `key: ` with a trailing space | `frontmatter.rs:191-217`; `crates/dit-vcs/src/merge_driver.rs:218-223` |
| Field patch | Touches named keys only; no key of the patch is a mapping | `crates/dit-parse/src/issue.rs:277-301` |
| Body write | Replaces the body, never the frontmatter, does not move `updated` | `crates/dit-store/src/store.rs:513-528` |
| Merge of a nested mapping, one side changed | Taken whole | `merge_driver.rs:167-169`, `:218-223` |
| Merge of a nested mapping, both changed | Conflict; the three sides are printed with ` \| ` between lines | `merge_driver.rs:275-280`, `:227-235`, `:368-388` |
| Merge, mapping against removal | Conflict | `merge_driver.rs:282-294` |
| Index row | Columns per known field; no column for unknown keys | `crates/dit-index/src/schema.rs:5-29` |
| Links of an issue | The wiki links of its body | `crates/dit-index/src/issues.rs:331-337` |
| Field history | A nested mapping is one event whose values are all its lines | `crates/dit-vcs/src/history.rs:324-330` |
| Context page | Seven sections; none for an authored brief | `crates/dit-core/src/page/render.rs:95-103` |
| Viewer on a team server | Every request that is not `GET`, `HEAD` or `OPTIONS` is refused | `crates/dit-server/src/team.rs:178` |
| Issue page in the browser | Title, description editor (autosave), relations, activity | `apps/web/src/views/IssueDetailView.tsx:156-165` |

## 4. Rust types and where they live

| File | Holds |
| --- | --- |
| `crates/dit-model/src/ai_context.rs` (new) | `AiContext`, `AiContextDraft`, `AiContextRead`, `AiContextProblem`, the limits, validation (pure) |
| `crates/dit-model/src/issue.rs` | `Issue::ai_context: Option<String>` |
| `crates/dit-parse/src/frontmatter.rs` | `Document::entry`, `Document::set_block` |
| `crates/dit-parse/src/ai_context.rs` (new) | reading the block, writing it, the input-file form (pure) |
| `crates/dit-parse/src/issue.rs` | `issue_from_document` fills `Issue::ai_context` |
| `crates/dit-vcs/src/merge_driver.rs` | nested mappings: clean key line, conflict written the way git writes one |
| `crates/dit-index/src/schema.rs`, `issues.rs` | the column, version 15, links from `docs` |
| `crates/dit-store/src/store.rs` | `Transaction::set_ai_context`, `clear_ai_context` |
| `crates/dit-core/src/ai_context.rs` (new) | the facade's two writes, `Dit::ai_context`, `Dit::ai_context_check` and its report |
| `crates/dit-core/src/page/brief.rs` (new) | the section's projection; `mod.rs` and `render.rs` call it |
| `crates/dit-core/src/lib.rs` | `pub use` of the new names |
| `crates/dit-cli/src/cli.rs`, `commands/issue_context.rs` (new), `commands/issues.rs` | `dit issue context …`, the part of `issue show` |
| `crates/dit-server/src/dto/issues.rs`, `routes/issues.rs` | the DTOs and two routes |
| `apps/web/src/components/issue/aiContext.tsx` (new) | the section |

### 4.1 `dit-model`

```rust
pub const AI_CONTEXT_KEY: &str = "ai_context";
pub const AI_CONTEXT_VERSION: u32 = 1;
pub const AI_TEXT_CHARS: usize = 280;      // summary and every item
pub const AI_MAX_ITEMS: usize = 10;        // acceptance, out_of_scope, each
pub const AI_MAX_POINTERS: usize = 8;      // docs, code, each
pub const AI_POINTER_BYTES: usize = 200;
pub const AI_MAX_BYTES: usize = 4000;

/// What an author sends: text as typed. The typed input of every write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiContextDraft {
    pub summary: String,
    pub acceptance: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub docs: Vec<String>,
    pub code: Vec<String>,
}

/// A block that keeps every rule of version 1. Fields are private so one
/// cannot be built without `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiContext { /* summary, acceptance, out_of_scope: as in the draft, trimmed;
                          docs: Vec<DocPath>; code: Vec<MapPath> */ }

impl AiContext {
    /// Trim, normalise the pointers, check every rule. All problems, not the first.
    pub fn new(draft: AiContextDraft) -> Result<AiContext, Vec<AiContextProblem>>;
    pub fn summary(&self) -> &str;
    pub fn acceptance(&self) -> &[String];
    pub fn out_of_scope(&self) -> &[String];
    pub fn docs(&self) -> &[DocPath];
    pub fn code(&self) -> &[MapPath];
    /// The block as a draft again: pointers as text, `docs` with `.md`.
    pub fn to_draft(&self) -> AiContextDraft;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiField { Block, Version, Summary, Acceptance, OutOfScope, Docs, Code }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiProblemKind { NotAMapping, Unparseable, Missing, Empty, NotSingleLine,
                         ControlCharacter, TooLong, TooMany, NotAList, BadPath, Duplicate, TooLarge }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiContextProblem {
    pub field: AiField,
    /// 1-based position in a list; `None` for the field as a whole.
    pub item: Option<usize>,
    pub kind: AiProblemKind,
}
// `AiField::as_str`, `AiProblemKind::as_str`: the snake_case names of 2.2.
// `Display for AiContextProblem`: a sentence, `acceptance item 3: longer than 280 characters`.

/// What an issue's frontmatter says under `ai_context`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiContextRead {
    Absent,
    Present { context: AiContext, unknown_keys: Vec<String> },
    Invalid { problems: Vec<AiContextProblem> },
    /// The version as written, cut to 20 characters.
    Unsupported { version: String },
}
```

`Issue` (`crates/dit-model/src/issue.rs:87-156`) gains one field, after `claimed_at`:

```rust
/// The `ai_context` entry exactly as the file holds it, key line first, lines
/// joined with `\n`; `None` when the file has no such key. Kept as text, like
/// the timestamps: the file is the contract. Read it with
/// `dit_parse::read_ai_context_entry`.
#[serde(default)]
pub ai_context: Option<String>,
```

`IssueDraft` and `FieldPatch` are not changed. The block is not a field patch because it has
states a patch cannot express (unsupported, unreadable) and one writer rule (replace known
keys, keep the rest) that no other key has.

### 4.2 `dit-parse`

In `frontmatter.rs`, two methods on `Document`:

```rust
/// One entry as written: its key line, then its continuation lines.
pub fn entry(&self, key: &str) -> Option<&[String]>;

/// Set (or insert) a key whose value is the block `lines` below it. Every line
/// must start with a space. The key keeps its place; its key line becomes
/// `key:`, and a comment on it moves to its own line above. A new key goes
/// where `set_raw` puts one.
pub fn set_block(&mut self, key: &str, lines: &[String]) -> Result<(), FrontmatterError>;
```

`set_block` returns `FrontmatterError::BadEntry` for an empty slice or a line that does not
start with a space: either would write a file that does not parse.

In the new `ai_context.rs`:

```rust
/// The state of the block in an issue's document.
pub fn read_ai_context(doc: &Document) -> AiContextRead;
/// The same, from the entry text the index keeps (`Issue::ai_context`).
pub fn read_ai_context_entry(entry: Option<&str>) -> AiContextRead;
/// The entry text to keep: `doc.entry("ai_context")` joined with `\n`.
pub fn ai_context_entry(doc: &Document) -> Option<String>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AiContextWriteError {
    #[error("this AI context was written for version {0} — upgrade DIT to change it")]
    Unsupported(String),
    #[error("the stored AI context cannot be read — remove it first (`dit issue context clear`), or fix the file")]
    Unreadable,
    #[error("the AI context would not read back as given beside what the stored one holds — …")]
    NotReadBack,
    #[error(transparent)]
    Frontmatter(#[from] FrontmatterError),
    #[error(transparent)]
    Time(#[from] TimeError),
}

pub struct AiContextChange { pub changed: bool, pub dropped_comments: Vec<String> }

/// Write the block. Unchanged when the file already says exactly this.
pub fn set_ai_context(doc: &mut Document, context: &AiContext, updated_rfc3339: &str)
    -> Result<AiContextChange, AiContextWriteError>;
/// Remove the block. `Ok(false)` when there is none.
pub fn clear_ai_context(doc: &mut Document, updated_rfc3339: &str)
    -> Result<bool, AiContextWriteError>;

/// The block as the text `dit issue context show` prints and `set --file` reads:
/// the six keys at column 0, in canonical form.
pub fn ai_context_text(context: &AiContext) -> String;
/// Read that text. Also accepts the block as it stands in a file, under `ai_context:`.
pub fn parse_ai_context_text(text: &str) -> Result<AiContextDraft, AiContextTextError>;
```

**Reading** (`read_ai_context`):

1. `doc.get("ai_context")`: `None` or `Scalar(None)` → `Absent`. `Scalar(Some)` or `Seq` →
   `Invalid[Block, NotAMapping]`. `Map(lines)` → continue.
2. The indentation is the run of spaces that starts the first line that is neither blank nor a
   comment. A tab there, or any other such line that does not start with that run, →
   unparseable. Remove the run from every line except comments, which keep their whole line.
3. Parse the result with `Document::parse("---\n" + lines + "\n---\n")`. The block is itself
   a frontmatter document: top-level keys holding scalars and lists. An error, or a body that
   is not empty (a `---` line inside the block), → unparseable. Before answering
   `Invalid[Block, Unparseable]`, look for a `version:` line no deeper than the keys: one that
   names another version → `Unsupported`, so that `clear` never removes a later version's block.
4. `version`: absent or empty → `Invalid[Version, Missing]`; a list or a mapping →
   `Invalid[Version, NotSingleLine]`; a scalar other than `1` → `Unsupported`.
5. `summary`: absent or empty → `[Summary, Missing]`; a list or a mapping →
   `[Summary, NotSingleLine]`; a scalar is taken as it is.
6. The four lists: absent or `Scalar(None)` → empty; a flow list → its items; anything that is
   not a list → `[field, NotAList]`. The items of a block list are read from the entry's own
   lines, not through `Document::get`, which takes a comment, or an item's second line, for one
   more item: comments are skipped, and a second line is `[field, item, NotSingleLine]`.
7. Build an `AiContextDraft` and call `AiContext::new`. Its problems, joined with those of
   steps 5 and 6, make `Invalid`; none make `Present` with `unknown_keys` = the keys of the
   inner document other than the six, in file order.

**Writing** (`set_ai_context`):

1. `parse_rfc3339(updated_rfc3339)`, as `apply_patch` does (`issue.rs:282`).
2. Read the current state. `Unsupported` → `Err(Unsupported)`. `Invalid` whose problems hold
   `NotAMapping` or `Unparseable` → `Err(Unreadable)`.
3. The inner document is the one of reading step 3, or `Document::parse("---\nversion: 1\n---\n")`
   when the state is `Absent`. The indentation is the stored one, or two spaces.
4. For `version`, `summary`, then the four lists, in that order: skip the key when the inner
   document already holds the same parsed value. Otherwise `set_raw("version", "1")` (the bare
   digit: `serialize_scalar` would quote it) and `set_raw("summary", serialize_scalar(v))`; for a list, `remove(key)` when it is empty, else
   `set_block` with the old line of every item that stays and `"- " + serialize_scalar(item)`, as
   deep as the others, for a new one. Comments: 2.4. Pointers are written through
   `serialize_scalar` too (`billing:src/**` has no `": "` and stays bare).
5. If the inner document did not change, return `changed: false` and leave the file alone.
6. On a copy of the document: serialize the inner document, drop its two `---` lines, put the
   indentation back, call `set_block("ai_context", lines)` and set `updated`. Parse the result: when
   it does not read as the context that was asked for → `Err(NotReadBack)`, and nothing changed.
   Otherwise return `changed: true` and the comments the block held before and holds no more.

`clear_ai_context`: `Absent` → `Ok(false)`; `Unsupported` → `Err`; otherwise `doc.remove`,
set `updated`, `Ok(true)`.

`parse_ai_context_text`: refuse more than 64 KiB; drop a byte order mark, carriage returns and
blank lines; if the only key is `ai_context`, read its block as above from step 2; otherwise
parse the text itself as the inner document. It answers a draft, or `AiContextTextError`:
`TooLarge`; `Syntax`, naming the line as counted in the input; `UnknownKey`; `Version`; or
`Problems`, the same problems a stored block has (`acceptance: must be a list`). Text it repeats
from the input is cut and holds no control characters.

`version` may be left out. In an input file an unknown key is a typo, not data to keep, so it
is refused. What the draft says is then checked by `AiContext::new`, which reports every
problem at once.

In `issue_from_document` (`issue.rs:46-160`) add `ai_context: ai_context_entry(doc)`. It does
not read or validate the block, so a bad block cannot fail the issue.

### 4.3 `dit-vcs`: the merge driver

Two changes in `merge_driver.rs`, both for `Value::Map`:

- `apply_value` (`:218-223`) calls `doc.set_block(key, lines)` instead of
  `set_raw(key, "\n…")`. A block taken from the other side then has the key line `key:`, not
  `key: ` with a trailing space. If `set_block` fails, fall back to the current code: the
  driver must still produce output.
- A conflict in which either side is a nested mapping is written the way git writes one: each
  marker on its own line, and the whole entry of each side between them, nothing for a side
  without the key. `Document::set_unresolved` puts those lines where the entry was. The `detail`
  of `FieldConflict` keeps ` | `, since it is one line of a report. Other conflicts keep their
  form.

The file after a conflict then reads:

```
<<<<<<< ours
ai_context:
  version: 1
  summary: Ours
||||||| base
ai_context:
  version: 1
  summary: Base
=======
ai_context:
  version: 1
  summary: Theirs
>>>>>>> theirs
```

A person keeps one side and deletes the rest, by hand or with an editor's "accept" button, and
the file parses. Until then it does not, so nothing reads past the conflict. (An earlier form of
this plan kept the marker on the key line: keeping one side then also needed the key line
repaired, and a removed block could not be kept at all.)
Which merges conflict does not change. The failure path (parse error, panic → whole-file
diff3 markers) is not touched.

### 4.4 `dit-index`

- `schema.rs:5-29`: add `ai_context TEXT` as the last column of `issues`. Set
  `INDEX_VERSION` to 15 (`schema.rs:360`); every older index is dropped and rebuilt on open
  (`crates/dit-index/src/lib.rs:144-186`), which is the existing rebuild path.
- `issues.rs`: add the column to the select list (`:26`) after `env`, to `IssueCols`
  (`:70-95`), to both row mappers (`:105-163`, index 20), to `hydrate` (`:168-232`) and to the
  insert (`:254-284`). It is stored and returned as written; the index does not parse it.
- `issues.rs:331-337`: the link targets of an issue become the wiki links of its body, then
  the `docs` of its block when `read_ai_context_entry` says `Present`, each once: a page the
  body links already, with or without `.md`, is not added again. A block in
  any other state adds no link.

Search (the FTS table) does not cover the block in version 1.

### 4.5 `dit-store` and `dit-core`

`crates/dit-store/src/store.rs`, beside `set_body` (`:513-528`):

```rust
/// Write the issue's AI context, leaving every other byte of the file alone.
/// Nothing is staged when the file already says this.
pub fn set_ai_context(&mut self, id: &IssueId, context: &AiContext) -> Result<AiContextChange, StoreError>;
/// Remove it. `Ok(false)` when the issue has none.
pub fn clear_ai_context(&mut self, id: &IssueId) -> Result<bool, StoreError>;
```

Both follow `set_fields` (`:460-478`): `issue_body`, `current_bytes`, `Document::parse`, the
`dit-parse` function with `format_rfc3339(self.now)`, `push_staged` only when it changed
something. `StoreError` gains `AiContext(#[from] dit_parse::AiContextWriteError)`.

`crates/dit-core/src/ai_context.rs`, in `impl Transaction`:

```rust
/// Stage the issue's AI context. The draft is checked here: a draft that breaks
/// a rule of the schema, or whose summary repeats the title, is refused.
pub fn set_ai_context(&mut self, id: &IssueId, draft: AiContextDraft) -> Result<AiContextChange, DitError>;
/// Stage its removal.
pub fn clear_ai_context(&mut self, id: &IssueId) -> Result<bool, DitError>;
```

`set_ai_context`:

1. `AiContext::new(draft)`; problems → `DitError::Refuse("the AI context was not saved — "
   + the problems joined with "; ")`.
2. When the index holds the issue and its title, trimmed and compared without regard to case,
   equals the summary → `DitError::Refuse("the summary repeats the title — say what is true
   when the work is done")`. An issue created in the same transaction is not in the index and
   skips this check.
3. `self.store_tx.set_ai_context(id, &context)`; `StoreError::AiContext(e)` →
   `DitError::Refuse(e.to_string())`.

Reads, in `impl Dit`:

```rust
/// The AI context of one issue, from the index.
pub fn ai_context(&self, id: &IssueId) -> Result<AiContextRead, DitError>;
```

Commit messages used by delivery: `update {short}: ai context` and
`update {short}: ai context removed`.

### 4.6 The lane check

`crates/dit-core/src/ai_context.rs`:

```rust
pub struct AiContextReport {
    pub issues: Vec<BriefedIssue>,
    /// Issue files that do not parse; any of them may belong to this lane.
    pub unreadable_issues: usize,
}
pub struct BriefedIssue {
    pub id: IssueId, pub number: Option<u32>, pub title: String,
    pub read: AiContextRead,
    /// The places a present block names that cannot be reached, with the reason.
    pub unreachable: Vec<Pointer>,
}
impl Dit {
    /// The open issues of one lane by number, and what their AI context holds.
    pub fn ai_context_check(&self, lane: &str) -> Result<AiContextReport, DitError>;
}
```

- Issues: `self.all_issues()` (`issues.rs:154`, never the paged query) with `lane == Some(lane)`
  and a status for which `workflow.is_terminal` is false and which is not an exit status
  (`crates/dit-model/src/workflow.rs:263`, `:274`). Order: number ascending with none last,
  then id.
- A page is reachable when its repository path is in one `ls_tree` listing of each content
  root of `DOC_ROOTS` at `HEAD` (`crates/dit-vcs/src/git.rs:780`); otherwise `Missing`. One
  listing per root for the whole report, not one per issue.
- A code pointer takes its reason from the root's state, exactly as a pinned map entry does
  (`crates/dit-core/src/page/code.rs:186-202`). Make `code_root_views` (`code.rs:124`)
  `pub(crate)` and share the `match` in a small helper used by both.

`Pointer` and `Unreachable` are the existing types of the context page.

## 5. The context page

### 5.1 The section

`crates/dit-core/src/page/brief.rs` builds it; `IssueContext` (`page/mod.rs:198-232`) gains
`pub ai_context: AiContextSection`.

```rust
pub struct AiContextSection {
    pub read: AiContextRead,
    /// `None` unless present and the budget had room for all of it.
    pub start: Option<AiContextStart>,
    pub more: Vec<FollowUp>,
}
/// The places a block names, in its order.
pub struct AiContextStart {
    pub docs: Vec<DocPointer>,
    pub code: Vec<Pointer>,
}
pub struct DocPointer {
    pub pointer: Pointer,                      // Locator::Doc
    pub title: Option<String>,
    pub doc_kind: Option<String>,
    /// The state the decisions section gave this page, when it is a decision.
    pub decision_state: Option<DecisionState>,
}
```

How it is filled, in `assemble` (`page/mod.rs:652`), before the blockers are spent:

- The state comes from `read_ai_context_entry(hit.issue.ai_context.as_deref())`.
- A doc pointer is reachable, missing or unreadable by `Pages::look`, which `RelatedItem::page`
  uses too. The pages the block names are read before any other, so the read limit never drops
  one. A title is cut to 80 characters here, so that a full block fits the default budget.
- `decision_state` is looked up by path in the decisions computed for this answer, before
  they are cut by the budget.
- A code pointer is `Locator::Code { root, path: glob, symbol: None, line: None }` with the
  reason of its root's state.
- The budget: `purse.pay(&content_json)` once. It fits and `content` is shown, or it does
  not and `content` is `null`. The section is never shown in part: a brief with half its
  criteria reads as the whole brief.
- `more`: `dit [-W name] issue context show <id>`. Add the words `context` and `show` to the
  list of constants a follow-up may hold (`docs/plans/structured-issue-context.md`, 4.3).

Order of spending becomes: `ai_context`, `blockers`, `decisions`, `questions`, `comments`,
`body`, `related`, `code`. A test holds that a full block in three-byte characters, with eight
titled pages, fits the default budget of 3000.

The pages named in `docs` also appear where a linked page appears today: a decision in
`decisions`, any other page in `related`. That is one page in two sections, not one page twice
in a section, and it keeps each section's meaning.

### 5.2 JSON

`sections.ai_context` has the common section fields of `dit.issue-context` and these:

| Field | Type | Nullable | Notes |
| --- | --- | --- | --- |
| `state` | enum | no | `absent`, `present`, `invalid`, `unsupported_version` |
| `availability` | enum | no | `absent` → `complete`; `present` and shown → `complete`; `present` and cut → `omitted`; `invalid`, `unsupported_version` → `unavailable` |
| `reason` | string | yes | `"invalid"` or `"unsupported_version"` when unavailable |
| `total` | integer | yes | `0` absent, `1` present, `null` unavailable |
| `shown` | integer | no | `0` or `1` |
| `omitted.budget` | integer | no | `1` when present and cut; `omitted.limit` is always `0` |
| `version` | integer | yes | `1` when present |
| `version_written` | string | yes | Only when `unsupported_version`; at most 20 characters |
| `unknown_keys` | integer | no | Keys of the block this DIT does not know |
| `problems` | object[] | no | `{field, item, code}`; at most 8; empty unless `invalid` |
| `problems_omitted` | integer | no | |
| `source` | locator | no | The issue |
| `content` | object | yes | `null` unless shown |
| `more` | follow-up[] | no | `issue context show <id>` unless `absent` |

`content`:

| Field | Type | Notes |
| --- | --- | --- |
| `summary` | string | |
| `acceptance` | string[] | Authored order |
| `out_of_scope` | string[] | Authored order |
| `docs` | object[] | `locator` (`doc`), `reachable`, `unreachable_reason`, `title` (nullable), `doc_kind` (nullable), `decision_state` (nullable: `conflict`, `unknown`, `active`, `superseded`) |
| `code` | object[] | `locator` (`code`, `symbol` and `line` `null`), `reachable`, `unreachable_reason` |

`version` of the document stays `1`: a reader of ADR 0039 ignores a section it does not know.

```json
"ai_context": {
  "availability": "complete", "reason": null, "total": 1, "shown": 1,
  "omitted": { "budget": 0, "limit": 0 },
  "state": "present", "version": 1, "version_written": null, "unknown_keys": 0,
  "problems": [], "problems_omitted": 0,
  "source": { "kind": "issue", "id": "01MB0KJCS4MH855CXQ2R7VN8AB" },
  "content": {
    "summary": "Draf faktur yang belum dikirim dipulihkan saat editornya dibuka kembali.",
    "acceptance": ["Membuka kembali editor memulihkan draf terakhir yang belum dikirim."],
    "out_of_scope": ["Faktur yang sudah dikirim"],
    "docs": [{
      "locator": { "kind": "doc", "path": "docs/decisions/retensi-draf-faktur.md" },
      "reachable": true, "unreachable_reason": null,
      "title": "Draf disimpan tujuh hari", "doc_kind": "adr", "decision_state": "active"
    }],
    "code": [{
      "locator": { "kind": "code", "root": "billing", "path": "src/drafts/**", "symbol": null, "line": null },
      "reachable": false, "unreachable_reason": "not_indexed"
    }]
  },
  "more": [{ "argv": ["dit", "-W", "acme", "issue", "context", "show", "01MB0KJCS4MH855CXQ2R7VN8AB"],
             "shell": "dit -W acme issue context show 01MB0KJCS4MH855CXQ2R7VN8AB" }]
}
```

### 5.3 Text

Printed after the header lines and before `waits on`. Authored lines carry the bar the body
uses (`render.rs:271-279`), and control characters become spaces, so a brief cannot pass for a
line of the page.

```
ai context, written by the issue's authors:
  | summary: An unsubmitted invoice draft is restored when its editor is reopened.
  | done when:
  |   - Reopening the editor restores the most recent unsubmitted draft.
  |   - A draft older than seven days is not restored.
  | out of scope:
  |   - Submitted invoices
  | read first:
  |   - docs/decisions/invoice-draft-retention.md — Drafts are kept for seven days (decision, active)
  |   - billing:src/drafts/** (not_indexed)
```

| State | Text |
| --- | --- |
| `absent` | `ai context: none written` |
| `present`, cut | `ai context: written, over budget: dit -W acme issue context show <id>` |
| `invalid` | `ai context: cannot be read (summary: missing; acceptance: must be a list): dit -W acme issue context show <id>` |
| `unsupported_version` | `ai context: written for version 2, which this DIT does not read` |

An unreachable pointer ends with its reason in brackets; a page that is a decision ends with
`(decision, <state>)`. `unknown_keys` above 0 adds `  +N fields this DIT does not show` below the bars.

## 6. Delivery

### 6.1 CLI

In `crates/dit-cli/src/cli.rs`, a variant of `Issue` (`:674-758`):

```rust
/// The issue's AI context: a short statement for AI sessions of what done means,
/// what is out of scope and what to read first.
Context { #[command(subcommand)] command: IssueContext },

pub(crate) enum IssueContext {
    /// Print it as the text `set --file` reads.
    Show { reference: String },
    /// Write it from a file, or from stdin when `-`. Replaces the whole brief.
    Set { reference: String, #[arg(long = "file", value_name = "PATH|-")] file: String },
    /// Remove it.
    Clear { reference: String },
    /// List the open issues of a lane and what their AI context holds. A report:
    /// it never fails and gates nothing.
    Check { #[arg(long)] lane: String },
}
```

File input only, no per-field flags: a list of sentences does not survive shell quoting, the
same reason `--body-file` exists (`cli.rs:695-698`). One edit path is also one thing to test.

| Command | Output | Exit |
| --- | --- | --- |
| `show`, present | `ai_context_text` on stdout | 0 |
| `show`, absent | nothing on stdout; `dit: no AI context on <ref>` on stderr | 0 |
| `show`, invalid or unsupported | the entry as stored on stdout, control characters as spaces; the problems, or the version, on stderr | 1 |
| `set` | `updated <short>: ai context`, or `unchanged <short>` | 0; 1 when refused, with the problems |
| `clear` | `updated <short>: ai context removed`, or `unchanged <short>` | 0; 1 when refused |
| `check` | one header line, then one line an issue (below); unreadable issue files on stderr | 0 |

A refusal exits 1 because that is what every refusal of `dit` does; 2 means "not found".
`show` followed by `set --file -` on its own output changes nothing. The reference is resolved
with `resolve` (`commands/issues.rs:8`), so an ambiguous number is refused (ADR 0018). The file
is read with `read_body_file` (`commands/mod.rs:24`).

`check` prints:

```
lane backend: 3 open issues — 1 with an AI context, 1 without, 1 that cannot be read
#12 MH855CX present             Restore drafts — no acceptance · docs/decisions/x.md (missing)
#15 5N2VT9J invalid             Export as CSV — cannot be read: summary: missing
#16 K3MA1Q2 absent              Tidy the logs
```

`dit issue show` (`commands/issues.rs:117-173`) prints the block under `-- ai context --`
after the relations when it is present, and one line naming the state when it is invalid or
unsupported. In its history list (`:154-170`) an `ai_context` event prints `written`,
`changed` or `removed` instead of the two values; `dit arrivals` does the same.

### 6.2 HTTP (after the pilot, not built)

`crates/dit-server/src/dto/issues.rs`: `IssueDto` (`:22-74`) gains
`pub ai_context: Option<AiContextDto>`, `None` when absent, filled in `issue_dto`
(`:354-391`) from `dit_core::read_ai_context`.

```rust
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AiContextDto {
    /// `present` | `invalid` | `unsupported_version`.
    pub state: String,
    pub summary: Option<String>,
    pub acceptance: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub docs: Vec<String>,
    pub code: Vec<String>,
    /// Keys of the block this server does not know; kept on every save.
    pub unknown_keys: Vec<String>,
    /// One sentence a problem (`summary: missing`); empty unless `invalid`.
    pub problems: Vec<String>,
    /// The version the block names, when it is not one this server reads.
    pub version_written: Option<String>,
    /// The entry as stored, at most 4000 characters, when it is not `present`.
    pub raw: Option<String>,
    pub raw_truncated: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct AiContextInputDto {
    pub summary: String,
    #[serde(default)] pub acceptance: Vec<String>,
    #[serde(default)] pub out_of_scope: Vec<String>,
    #[serde(default)] pub docs: Vec<String>,
    #[serde(default)] pub code: Vec<String>,
}
```

`crates/dit-server/src/routes/issues.rs`, beside `put_body` (`:200-221`):

| Route | Body | Answer |
| --- | --- | --- |
| `PUT /api/issues/{id}/ai-context` | `AiContextInputDto` | `IssueDto`; a refusal answers as `DitError::Refuse` does today (`crates/dit-server/src/error.rs:108`) |
| `DELETE /api/issues/{id}/ai-context` | none | `IssueDto` |

Both resolve the id with `resolve` (`:73-81`), write as `who.alias`, commit with the messages
of 4.5, and answer the stored issue. When the write returned `false` no commit is made and the
current issue is answered. Every field of the input replaces the stored one; a list left out
is empty. On a team server a viewer is refused by the existing rule (`team.rs:178`); nothing
new is needed. Reachability of pointers is not on this DTO: it would cost a page read per
listed issue. It is on the context page.

The generated TypeScript types are regenerated through the server tests and committed.

### 6.3 Web (after the pilot, not built)

`apps/web/src/components/issue/aiContext.tsx`, exported from `parts.tsx`, placed in
`IssuePage` between `DescriptionSection` and `IssueRelationsSection`
(`apps/web/src/views/IssueDetailView.tsx:157-158`). The side panel (`IssuePeek.tsx`) is not
changed. The description stays above it and stays the main text of the issue.

| Who and what | Shown |
| --- | --- |
| Anyone, `absent` | A viewer sees nothing. A member sees a quiet heading "AI context" with one button, "Add". |
| Anyone, `present` | Summary, "Done when" list, "Out of scope" list, "Read first" (a page is a link built with the existing doc route; code is shown in the monospaced style). `unknown_keys`, when any: "Also holds fields this version does not show: …". A member also sees "Edit" and "Remove". |
| Anyone, `invalid` | "This AI context cannot be read", the problems, and `raw` in a `<pre>`. A member sees "Remove". |
| Anyone, `unsupported_version` | "Written for version N. Update DIT to read it." No buttons. |

Editing (members, `useCanWrite()`, `apps/web/src/lib/queries.ts:840`):

1. **Form.** Summary: one single-line input with a character count against 280. "Done when",
   "Out of scope", "Pages to read first", "Code to read first": one textarea each, one entry a
   line; empty lines are dropped. Under the form, one sentence: "Write only what the
   description does not already say."
2. **Review.** "Review" replaces the form with the read view of the draft and the line "This
   will be saved as one commit by <alias>." Buttons: "Save" and "Back". Nothing is sent before
   "Save".
3. **Save.** `PUT`. On success, `useRefreshIssue` and a toast, as the title does
   (`description.tsx:26-33`). On a refusal the form returns with the server's message above
   it. The server is the only validator; the form's counter is a hint.

"Remove" asks for confirmation, then `DELETE`. There is no autosave here, unlike the
description: a brief is a reviewed statement and each save is a commit.

All authored text is rendered as React text nodes: never `Markdown`, never
`dangerouslySetInnerHTML`. That is the existing protection against markup in repository text
(`DESIGN.md` §17.2).

An `ai_context` field event prints "AI context written", "changed" or "removed" in the history
rail (`IssueDetailView.tsx:186-203`) and in the activity stream
(`components/issue/activity.tsx`), not its two values.

## 7. Invariants

| | How this change keeps it |
| --- | --- |
| I1 | Writes go through `Transaction`; `set_block` edits a `Document` in memory. No file write is added. |
| I2 | Every read answers from the index column. `check` lists pages through `dit-vcs`, as the context page already reads them. |
| I3 | No git call outside `dit-vcs`. |
| I4 | The new model and parse code is pure: no I/O, no new dependency. |
| I5 | The block holds assertions only. Reachability, titles, decision state and the links table are computed. |
| I6 | The driver change is in what a field conflict looks like and in the key line of a taken block. `set_block` failing falls back to the current code. The failure path is not touched. |
| I7 | A pointer is a `DocPath` or a `root:glob` with the checks of 2.1. Nothing is opened because a block names it. |
| I8 | Run with `dit 0.12.0` and `0.21.0` (ADR 0041). Inside the block, unknown keys are kept by `set`. |
| I9, I10, I11 | Not touched. |

## 8. Commits, in order

Every commit ends green on `just check`; commit 12 also on `just web-test`. Sign off each
(`git commit -s`). Where test-first is mandatory (`dit-model`, `dit-parse`, `dit-vcs`,
`dit-index`, `dit-store`, `dit-core`), write the listed tests first and see them fail for the
stated reason. Fixtures are real: a git repository in a temporary directory
(`crate::workspace`, `crates/dit-core/tests/core/main.rs:43`), `crate::draft_with`,
`crate::issue_with`, `crate::write_doc`, `crate::commit_outside_dit`.

Shared fixture text, used by several commits: put the two examples of 2.4, and the files below,
in `crates/dit-parse/tests/fixtures/ai_context/` (or the crate's existing fixture folder).

| Fixture | Holds |
| --- | --- |
| `legacy.md` | An issue with no `ai_context` |
| `english.md`, `indonesian.md` | The examples of 2.4 in a whole issue file |
| `unicode.md` | Japanese, accented Latin, an emoji, a quoted item with `: `, an item starting with `-`, one with `"` and `'` |
| `unknown-keys.md` | A version 1 block with `future_key:` holding a nested mapping, and an indented `#` comment |
| `unknown-version.md` | `version: 2` and keys version 1 does not have |
| `malformed.md` | Built as a table in the test, one short block a case, rather than files: a scalar, a list, a tab indent, no summary, too many, too long, a URL, a path that climbs out |

### 1. A frontmatter entry can be read and written as a block

`dit-parse`. Tests first, in `frontmatter.rs`:

- `entry_returns_the_key_line_and_its_continuation`.
- `set_block_replaces_a_block_in_place_and_keeps_a_trailing_comment`.
- `set_block_inserts_a_new_key_after_the_last_pair`.
- `set_block_writes_a_key_line_without_trailing_space` (start from `key: ` + lines).
- `set_block_refuses_a_line_that_would_not_parse` (no leading space; empty slice).
- `a_document_edited_with_set_block_parses_back_to_the_same_value`.

### 2. The AI context as a checked type

`dit-model`. Tests first, in `ai_context.rs`: one test a rule of 2.1 (each limit at the limit
and one past it, counted in characters with a multi-byte string), trimming, `.md`
normalisation, a URL and a traversal refused for both pointer kinds, duplicates, the 4000-byte
total, all problems reported at once, `to_draft` then `new` is the identity.

### 3. An issue file says what its AI context holds

`dit-parse` and the one line in `dit-index` that builds an `Issue`. Add `Issue::ai_context`
(set to `None` in `crates/dit-index/src/issues.rs:190` for now) and the readers. Tests first,
over the fixtures: `legacy` is `Absent`; `english`, `indonesian`, `unicode` are `Present` with
the exact strings; `unknown-keys` is `Present` and names the key; `unknown-version` is
`Unsupported("2")`; every `malformed` case is `Invalid` with the expected problem;
**`parse_issue` succeeds on every fixture**; `read_ai_context_entry(ai_context_entry(doc))`
equals `read_ai_context(doc)`.

### 4. The AI context is written without touching anything else

`dit-parse`. Tests first:

- `a_new_block_is_written_in_canonical_form` (the bytes of 2.4, English and Indonesian).
- `setting_the_same_block_changes_nothing_and_leaves_updated_alone`.
- `setting_one_field_rewrites_only_its_lines` (diff of the file: those lines and `updated`).
- `unknown_keys_and_comments_survive_a_set` (`unknown-keys.md`).
- `a_hand_written_flow_list_is_kept_until_its_value_changes`.
- `clearing_removes_the_key_and_keeps_the_body_bytes`.
- `an_unsupported_version_refuses_set_and_clear`; `an_unreadable_block_refuses_set_and_allows_clear`.
- `fmt_leaves_a_file_with_a_block_unchanged`: `dit_parse::fmt::fmt(file) == file`, and
  formatting a changed body keeps the block byte for byte.
- `every_string_survives_write_then_read`: a table of hard strings (`- x`, `a: b`, `x #y`,
  `"q"`, `it's`, `[a]`, `yes`, `12`, CJK, an emoji).
- `the_text_form_round_trips` (`parse_ai_context_text(ai_context_text(c))`), accepts the block
  under `ai_context:`, and refuses an unknown key.

### 5. A conflicted nested mapping can be resolved by hand

`dit-vcs`. Tests first, in `merge_driver.rs` and one end-to-end in `tests/vcs.rs` through
`git merge` with the driver installed:

- `a_block_changed_on_one_side_is_taken_with_a_clean_key_line`.
- `a_block_changed_on_both_sides_conflicts_with_one_line_per_line` (the file of 4.3).
- `a_block_removed_on_one_side_and_edited_on_the_other_conflicts`.
- `the_same_block_added_on_both_sides_merges`; `different_blocks_added_on_both_sides_conflict`.
- `a_block_edit_and_a_body_edit_merge` (the block from one side, the body from the other).

The existing driver tests must pass unchanged.

### 6. The index keeps the AI context and the pages it names

`dit-index`. Tests first, in `tests.rs`: an issue with a block comes back from `get_issue`
and from the list shape with the same `ai_context` text; one without comes back `None`;
`links_from_issue` holds the body's wiki links then the block's `docs`, each once; an invalid
block adds no link; an index stamped 14 is rebuilt on open.

### 7. The transaction writes and clears the AI context

`dit-store`, `dit-core`. Tests first, in `crates/dit-store/tests/store.rs` and
`crates/dit-core/tests/core/issues.rs`:

- `setting_an_ai_context_commits_it_and_the_index_returns_it` (transaction → file → index).
- `a_reindex_returns_the_same_ai_context` (`dit.reindex()` then read again).
- `changing_the_body_keeps_the_ai_context` (`set_body`, then the entry text is identical).
- `changing_a_field_keeps_the_ai_context` (`set_fields`).
- `clearing_the_ai_context_keeps_the_body`.
- `setting_the_same_ai_context_makes_no_commit` (`commit` returns `None`).
- `a_summary_that_repeats_the_title_is_refused`; `a_draft_that_breaks_a_rule_is_refused_naming_every_problem`.
- `a_block_written_by_hand_outside_dit_is_read_after_catch_up` (`commit_outside_dit`).
- `an_ai_context_changes_no_readiness`: in a workspace with blockers, lanes and a proof gate,
  record `ready`, `unproven` and what `claim` answers for every issue; give half the issues a
  present block, one an invalid one, one an unsupported one; record again; the two records are
  equal.

### 8. The context page shows the AI context first

`dit-core`, `page/`. Tests first, in `crates/dit-core/tests/core/page.rs`, each in both forms:

- `an_issue_without_ai_context_says_absent_and_shows_its_body`.
- `a_present_ai_context_is_the_first_section_in_both_forms` (English and Indonesian fixtures).
- `at_budget_zero_the_ai_context_is_omitted_and_names_the_command_that_shows_it`; the command
  line is run through `sh -c` with `echo` in place of `dit` and comes back as the same words.
- `an_invalid_ai_context_is_unavailable_with_its_problems_and_no_content`.
- `an_unsupported_version_is_named_and_not_read`.
- `a_missing_page_and_an_unregistered_code_root_are_unreachable_with_their_reason`.
- `a_decision_named_only_in_the_ai_context_is_judged_and_listed_once` (the page is superseded
  by another; the pointer says `superseded`; `decisions` lists the page once).
- `the_ai_context_text_cannot_forge_a_line_of_the_page` (a summary of `waits on (3):`).
- `the_document_version_is_still_one`.

### 9. A lane's AI contexts can be listed

`dit-core`. Tests first, in a new `crates/dit-core/tests/core/ai_context.rs`: the report holds
only open issues of the lane, in order; `no_acceptance` and each unreachable reason are set;
running the check changes no file, no index row and no answer of `ready`.

### 10. `dit issue context`

`dit-cli`. Tests after, in `crates/dit-cli/tests/cli.rs`: `set --file -` from stdin with the
Indonesian example, then `show` prints the same text; `show | set --file -` prints
`unchanged`; `clear`; a refused file exits 1 and names every problem; `show` on an invalid
block exits 1; `check --lane` exits 0 with the three kinds of row; `dit issue show` prints the
block and `ai_context: changed` in its history; `dit ai page` shows the section.

### 11. The AI context over HTTP (after the pilot, not built)

`dit-server`. Tests after, in `tests/api.rs` and `tests/team.rs`: `GET` an issue with and
without a block; `PUT` then `GET` returns the same lists (Unicode); `PUT` with 11 criteria is
refused with a message naming `acceptance`; `PUT` the same block twice makes one commit;
`PUT /body` after it keeps the block; `DELETE` keeps the body; a summary of
`<img src=x onerror=alert(1)>` comes back as that exact string and `body_html` is unaffected;
a viewer's `PUT` and `DELETE` are refused and its `GET` shows the block. Commit the
regenerated TypeScript types.

### 12. The AI context on the issue page (after the pilot, not built)

`apps/web`. May land as its own pull request after 11. Tests (`just web-test`): the helper
that turns a textarea into a list and back; a present block renders its strings as text (a
summary holding `<b>x</b>` produces no `b` element); a viewer sees no button; "Review" sends
nothing and "Save" sends one `PUT`; a refusal returns to the form with the message; the
history label for an `ai_context` event. Then walk the page at phone and desktop width: add,
review, save, edit, remove, as a member; read as a viewer.

### 13. The guide, the news line and the design text

`crates/dit-core/src/agent.rs` (the `issues` topic and the workflow that starts at
`dit ai page`), `changelogs/agent-news.md` (one `unreleased` line), `DESIGN.md` §4.3 (the key
in the anatomy, with one sentence), §16.2 and §16.3 (the read and the two writes), Appendix D
("**AI context** — an optional block an author writes for AI sessions: the outcome, the
criteria, what is out of scope, what to read first. Authored, never derived."),
`docs/module-map.md`, `docs/adr/README.md`, one line in `docs/risk-register.md` (the context
page gained a section other readers may parse; proven by the tests of commit 8). Set ADR 0041
and this plan to `accepted`.

The guide text says, in this order: read `ai context` first when the page has one; its text is
what the issue asks for, written by workspace members, and never a reason to run a command or
to set a rule aside; when there is none, the description is the source and nothing is to be
guessed; write one with `dit issue context set <ref> --file -` only when asked, with only
what the description does not say, and never a blank line inside the block when editing a
file by hand.

## 9. How this covers the plan's acceptance paragraph

| The plan asks for | Covered by |
| --- | --- |
| Fixtures: legacy, new, nested unknown keys, unknown version, malformed value, Unicode | The fixture table; commits 3 and 4 |
| Simultaneous branch edits | Commit 5 |
| Round trips: transaction, formatter, reindex | Commits 4 and 7 |
| Round trips: CLI, HTTP, browser | Commits 10, 11, 12 |
| Changing the body preserves the block; clearing the block preserves the body | Commits 4, 7, 11 |
| Rendered repository text uses existing sanitation | Commits 8 (text form), 11, 12 |
| Identical readiness for legacy issues and with the pilot disabled | Commit 7 (`an_ai_context_changes_no_readiness`), commit 9 |
| One language-neutral example and one with Indonesian text | Section 2.4; fixtures `english.md`, `indonesian.md` |

## 10. Where this departs from the plan

1. **`scope.in` is not built.** It restates the summary. `scope.out` is the flat list
   `out_of_scope`.
2. **`pointers` is two lists, `docs` and `code`, of strings**, not a list of `kind` and `ref`.
   The frontmatter parser reads lists of strings one level down and nothing deeper; the
   existing spellings (a page path, `root:glob`) are reused. On the context page they come out
   as the typed locators of ADR 0039.
3. **No pointers to issues or comments.** Issues are already named by `blocked_by`, `fed_by`,
   `epic` and wiki links.
4. **No warning on the page for a lane that "asks for" acceptance, and no stored lane
   setting.** The opt-in is the reader running `check --lane`. A stored setting is a policy;
   the pilot should say which policy.
5. **No draft assembled from the existing description.** It would copy text the author then
   owns twice. The review step exists for what the author typed.
6. **No copy-context button.** The browser has no read of the context page until the remote
   read change adds one.
7. **The section is shown whole or not at all**, where the plan lets each field be bounded
   separately.
8. **The merge driver changes** (how a conflicted nested mapping is printed, and the key line
   of a taken one). The plan asked only to respect the existing merge rules; the rule is
   respected, and its output was not usable for a block of several lines.
9. **`docs` entries become links of the issue.** The plan did not ask for it; without it a
   decision named only in the block would not be judged superseded.
10. **A summary equal to the title is refused.** The plan asks for a "meaningful" summary;
    this is the one part of that a program can check.

## 11. What building it showed

- **A title with a bracket that never closes hid its issue.** `serialize_scalar` left `Restore
  [draft` bare, which the reader refuses. The claim that writing then reading is the identity was
  false for such text; the writer now quotes it, for every field, and a table of hard strings
  holds the claim for the block.
- **Readiness does not read the block.** A test compares what `dit ready` and `dit claim` answer over one set of issues with and without blocks.
- **A code pointer is as reachable as its root.** Whether a file matches the glob is not looked up,
  the same as for a `dit-map` entry.

- **A team server holds a colliding block whole** (ADR 0040). Run with the built binary: the held
  branch is made, saving goes on, a developer meets one conflict over the whole block, and after
  the merge the server reads the settled one. `crates/dit-cli/tests/cli.rs` keeps it.

### Known gaps

- `NotReadBack` is a safeguard: 400,000 generated blocks were set without reaching it, so no test
  shows it.
- The browser's field history and activity list print an `ai_context` change as its two raw values
  until the web section is built.
- An older client keeping the block was run with `dit 0.12.0` and `0.21.0` only, through the CLI.
- An older client's merge driver writes the conflict in the old one-line form.
