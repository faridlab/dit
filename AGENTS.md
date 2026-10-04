# Agents working on DIT's source

This repository is DIT's own code. The rules for changing it — the eleven invariants, the crate
layering, test-first, and what not to do — are in [`CLAUDE.md`](CLAUDE.md); read it in full before
changing code, whatever tool you are. [`CONTRIBUTING.md`](CONTRIBUTING.md) covers setup, the checks
and how commits and pull requests are written, and [`docs/module-map.md`](docs/module-map.md) says
where a change belongs.

Never report work as done without a green `just check` (and `just web-test` for web changes).

Working *with* DIT in some other repository is a different job: there, run `dit ai spec` for the
guide this binary generates, and `dit workspace current` to see which workspace your commands act on.
