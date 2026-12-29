---
id: 01MB0KJCS4MH855CXQ2R7VN8AB
number: 12
title: Restore invoice drafts
type: story
status: todo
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
created: 2026-12-01T09:00:00Z
updated: 2026-12-01T09:00:00Z
future_field: keep me
---

Isi asli: the text people wrote.
