# Code map benchmark

Repository: `acme-backend` (preset `acme`, 1842 tracked files). Tokens are bytes / 4. A row's winner is the cheapest answer that is correct and complete; the others are shown with what they missed.

## Who imports `OrderService` (blast radius before a change)

| Tool | Tokens | Calls | Correct | Notes |
|---|---:|---:|:---:|---|
| git grep -n (full text) | 4703 | 2 | yes | 65/65 importers, 8 files that only mention it |
| git grep -lw (mentions) | 1086 | 1 | yes | 65/65 importers |
| dit **(winner)** | 1041 | 1 | yes | 65/65 importers, 1 files that only mention it |

## What does `list_orders.py` import

| Tool | Tokens | Calls | Correct | Notes |
|---|---:|---:|:---:|---|
| grep (import block) **(winner)** | 178 | 1 | yes | 11/11 imports, specifiers unresolved |
| dit | 242 | 1 | yes | 11/11 imports, resolved to files |

## How the orders router reaches the order repository

| Tool | Tokens | Calls | Correct | Notes |
|---|---:|---:|:---:|---|
| dit **(winner)** | 84 | 1 | yes | a chain of 3 hops |

## Where is the export gate

| Tool | Tokens | Calls | Correct | Notes |
|---|---:|---:|:---:|---|
| git grep -i (full text) | 27290 | 1 | yes | 1/1 of the files to read |
| git ls-files | grep (paths) **(winner)** | 312 | 1 | yes | 1/1 of the files to read, unranked |
| dit | 442 | 1 | yes | 1/1 of the files to read (1 in the top 5) |

## Keeping the map current

Seconds, each tool in a fresh clone of its own: build from nothing, refresh with nothing changed, check out 40 commits back, and return.

| Tool | Cold | Warm | Branch away | Branch back |
|---|---:|---:|---:|---:|
| dit (this build) | 2.60 | 0.31 | 1.09 | 0.71 |

## Tally

- dit: 2 of 4 questions
- grep (import block): 1 of 4 questions
- git ls-files | grep (paths): 1 of 4 questions
