# Python in the code map

- `dit code` maps Python alongside TypeScript, Rust and Kotlin. Imports are read wherever
  they sit — function-local imports that break cycles, `TYPE_CHECKING` imports that are
  real dependencies for blast radius — and each name of a `from` import is its own edge,
  because each name can resolve to a different file.
- Resolution follows the interpreter strictly: namespace packages (PEP 420, no
  `__init__.py`) resolve as packages, a stale import stays unresolved instead of guessing a
  shorter path, and a package's `__init__.py` re-exports (plus `from x import Y as Y` and
  anything listed in `__all__`) are followed like a barrel — `users` finds the files behind
  a package's front door.
- Source roots are explicit: the repository itself, a `src/` layout and a tests tree are
  detected; anything else goes in `python_paths:` under a code root. Every refresh prints
  the roots it used and counts package imports next to unresolved ones, so a missing root
  is visible rather than a silent wrong answer.
- Dependencies read from every `requirements*.txt` and `pyproject.toml` at any depth never
  resolve locally, so a local folder named like an installed package no longer swallows
  its imports.
- Index format change: existing indexes rebuild on first refresh after the upgrade.
