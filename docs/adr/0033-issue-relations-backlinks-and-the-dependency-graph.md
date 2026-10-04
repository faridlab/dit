---
id: 0033
title: Issue relations — backlinks, a neighbourhood, and the dependency graph agents can walk
status: accepted
date: 2026-10-04
supersedes: null
---

## Context

`dit code` gives an agent the questions it actually asks of source — who uses
this, what does it use, how do these two connect, what is depended on most
(ADR 0025). Issues have no equivalent, although most of the data is already
in the index:

- `blocked_by`, `fed_by` and `epic` are frontmatter fields with index tables
  of their own, but `dit issue show` prints none of them, and nothing answers
  the reverse questions — what does this block, what are this epic's children.
- `[[Q2R7VN8]]` links are rendered and followed in the browser (DESIGN §4.3,
  §13) but are not indexed at all, so nobody can ask "where is this issue
  discussed". DESIGN §6.5 and §16.2 have promised backlinks and a local graph
  since the first draft; `backlinks()` was never built.
- The only graph is the flow diagram, which draws the members of a flow and
  nothing else (ADR 0019).
- The agent guide never mentions `dit list` or DQL's `~` full-text search, so
  an agent looking for an issue by its words does not know it can.

## Options considered

| Option | Cost | Consequence |
|---|---|---|
| Find backlinks at read time with `LIKE '%[[ref]]%'` over bodies | No new table | Matches links inside code examples; cannot see doc pages, which have no index rows (ADR 0010) |
| Write backlinks into the linked issue's frontmatter | None at read time | Derived data in the source of truth — I5. Every link edit would rewrite a second file |
| Compute relations in the browser only | No backend work | Agents, the CLI and scripts get nothing; the question this ADR answers is mostly theirs |
| **A derived `links` table, filled at index time from the parsed Markdown; relation reads in `dit-core`** | One table, one extractor, a few reads | Every surface asks the same question the same way; a rebuild recomputes it |

For the graph walks, which relations count as edges:

| Option | Consequence |
|---|---|
| Every relation (links, epics, dependencies) | Finds more connections, but "hubs" ranks a much-mentioned issue the same as one that blocks work |
| **Dependencies only (`blocked_by`, `fed_by`)** | "Why is X waiting on Y" and "what blocks the most work" have exact answers; links and epics still show in the neighbourhood |

## Decision

**Links are derived and indexed.** `dit_parse::wiki_links` reads the link
targets from parsed Markdown, so a link inside a code block or inline code is
an example, not a reference. The index keeps one row per link in a `links`
table — the source (an issue body, a comment, or a doc page), the issue that
owns it when there is one, and the target as written. It is filled wherever
those texts are already indexed: issues and comments when they are upserted,
doc pages in the same pass that already reads them for flow fences. A target
is resolved to an issue by joining on `short_ref` at read time, never stored
resolved, so a rebuild or a new issue can never leave a stale answer. Nothing
is written to a file (I5), and a link target is a name, never something
opened or fetched (I7).

**Relations are one read.** `Dit::relations(id)` returns, for one issue: its
epic and the epic's children, `blocked_by` and what it blocks, `fed_by` and
what it feeds, its flows, the links it makes and the links made to it —
issues, comments and doc pages alike. `Dit::related(id, depth)` returns the
neighbourhood as nodes and labelled edges, for the graph and for an agent
that wants more than one hop.

**The dependency graph follows `blocked_by` and `fed_by` only.**
`Dit::dependency_path(from, to)` is the shortest chain of dependencies between
two issues, in whichever direction it runs, each hop named by its kind.
`Dit::dependency_hubs(limit)` ranks issues by how many open issues wait on
them through `blocked_by`, directly or transitively — `fed_by` does not gate
(ADR 0020), so it is counted beside the rank, not in it.

**The commands sit under `dit issue`**, parallel to `dit code`:
`dit issue show` prints the relations; `dit issue related <ref> [--depth N]`,
`dit issue path <from> <to>` and `dit issue hubs [--limit N]` answer the rest.
The agent guide's issues topic teaches them, together with `dit list` and DQL.

**The browser gets a neighbourhood, not a hairball.** The issue panel and page
show the relations and a small graph of the issue in focus and its
neighbours one or two hops out, served by `GET /api/issues/{id}/related`.
A graph of every issue at once is not built: past a few dozen issues it is
unreadable, and the flow diagram already draws a chosen set well.

## Consequences

- An agent can ask of an issue what it asks of a file: what it depends on,
  what depends on it, where it is discussed, how two issues connect.
- The index gains a table and its version a bump, so an existing index
  rebuilds from git on open — the index is disposable, nothing migrates.
- A doc page's links become visible from the issues it names; a backlink
  panel for pages, which DESIGN §13 describes, can now be built on the same
  table without another extractor.
- A link to an issue that does not exist is kept as written and simply
  resolves to nothing; it is not an error.

## Verification

The extractor reads the parsed document, so code is not a link. Its tests,
run against an empty implementation first and then the real one:

```
$ cargo test -p dit-parse --lib links::      # wiki_links returning Vec::new()
test links::tests::code_is_an_example_not_a_link ... ok
test links::tests::text_without_links_has_none ... ok
test links::tests::links_are_read_from_prose_lists_and_tables ... FAILED
test links::tests::a_title_after_the_pipe_is_not_part_of_the_target ... FAILED
test links::tests::each_target_is_listed_once_in_first_seen_order ... FAILED

$ cargo test -p dit-parse --lib links::      # the implementation
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 197 filtered out
```

The case that matters: `` `[[Q2R7VN8]]` ``, a fenced `[[MCZTEC0]]` and an
indented `[[TF8QWTJ]]` all yield no link.
