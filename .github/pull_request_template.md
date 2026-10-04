## What changed and why

<!-- One or two sentences: the change, and the reason for it. Link the issue it closes. -->

## Invariants touched

<!-- Which of the eleven invariants in ARCHITECTURE.md §1 this change comes near, and how it keeps
them. "None" is a fine answer when it is true. Breaking one needs an ADR first. -->

## How it was tested

<!-- The test that failed before and passes now (required for a bug fix), and anything checked by hand. -->

## Checklist

- [ ] `just check` passes (and `just web-test` for web changes)
- [ ] New behaviour has a test; a bug fix has a test that reproduces the bug
- [ ] Generated TypeScript types in `apps/web/src/lib/schema/` are committed if the wire changed
- [ ] Every commit is signed off (`git commit -s`)
- [ ] A refactor that only moves code is not mixed with a behaviour change
