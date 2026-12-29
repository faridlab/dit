---
id: 0043
title: "The context page shows whole comments when the budget has room"
status: accepted
date: 2026-12-30
supersedes: null
---

## Context

ADR 0039 made comments navigable, not inlined: the context page gives an excerpt of at most 160
characters of each of the five newest comments, and `dit issue show` prints them. What an issue
asks for often changes in a comment, and rarely in its first 160 characters.

In a trial, AI sessions answered questions about 12 real issues, 24 sessions with the page of
0.21.0 and 24 with the page of ADR 0039. Eight of the issues had comments. The page cut
comments of all eight, also when most of its budget was unspent. Every session therefore ran `dit issue show`
as well. The page was an extra read: sessions understood the issue equally well with both pages,
and read about 10% more with the new one.

## Options

| Option | Why not, or why |
| --- | --- |
| Teach agents to skip `dit issue show` | The page does not hold what they need, so the advice would be wrong |
| Teach `dit issue show` as the first read | It has no budget. One of the 12 issues prints 27 KB, much of it field history |
| A longer excerpt | Any length cuts some decision, and nothing says which |
| Whole comments before the other sections | One long comment could push out the description or the code to read |
| **Whole comments from the budget that is left** | One read holds most issues, no section loses room, and the page says what it still cuts |

## Decision

This replaces the paragraph "Comments are navigable, not inlined" of ADR 0039. The rest of that
record stands.

- The five newest comments keep their locator, author, time and excerpt.
- After every other section is filled, the budget that is left goes to whole comments, newest
  first, for those whose excerpt is cut. A comment that does not fit is skipped and the next one
  is tried. A comment is shown whole or as its excerpt, never partly.
- The JSON form gains one key per comment, `text`: the comment as written, or `null`. The version
  stays 1, because a key is added and none changes meaning.
- A comment that stays cut sets `budget.next`, unless the largest budget could not hold it either.
  The text page counts the cut comments beside the command that prints them.
- The text page names the comment a reply answers, as the JSON form does.
- In the text page each line of a whole comment starts with `|`, as the description does, so a
  comment cannot imitate a section or a command.
- The agent guide says to run `dit issue show` after the page only when something was cut, or for
  what the page does not carry: labels, priority and the field history.

A comment is still discussion. Showing all of it does not make it a decision.

## Consequences

- A page with long comments is longer, up to the budget the reader asked for.
- Issues with more than five comments, or very long ones, still need a second read, and the page
  says so.
- Pages that were complete before may now suggest a larger budget.

## Verification

The trial was repeated with whole comments and the new guide text, 24 sessions on the same 12
issues, against the page of ADR 0039:

- The page left nothing out for 9 of the 12 issues, before for 4.
- Understanding did not change: 137 of 140 statements judged right, before 138.
- Sessions read about 9% less (median over the issues), less on 8 of 12. That is about as much as with the page of
  0.21.0. With 12 issues this is an indication, not a proof.
- They read the issues around theirs as a page more often (29 times, before 2) and in full less
  often (44 times, before 77).
- They still opened their own issue in full in 23 of 24 sessions, before 24. The advice in the
  guide did not change that. The task asked for a thorough check, which may be why; the sessions
  do not say.
