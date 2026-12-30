# Morse: prove your API before you build on it

![A scenario of four steps, each with its answer and the values it passes on](../images/morse.png)

"Done on the board, 404 on staging" stops here. Morse keeps API scenarios in
your docs, pinned to the OpenAPI spec they were written against.

- **Declarative chains, no scripts.** Steps call operations from the spec,
  check `expect`, and `capture` values for the next step. A scenario is a
  fence in any Markdown document, reviewed in pull requests like code.
- **Proof is recorded, and only on green.** `dit morse sync <scenario> --env
  <name>` fires the chain and, only when every step passes, records where and
  when it was proven. When the spec moves, the proof goes stale and says so.
- **Seams gate work.** Mark an issue `needs_scenarios=place-order`, and with
  `proof: required` it stays out of `dit ready` until that scenario holds on
  the environment that lane uses.
- **Run it in the browser.** Pick an environment, press Run, and see every
  step checked.
- **Safe in a shared repo.** Nothing fires on its own; requests go only to
  hosts your machine allowed; environments and secrets stay in a gitignored
  file. Bring existing work in with `dit morse import curl` or
  `dit morse import postman`.
- **Catch the 404 before it ships.** `dit code api` reads every path your
  frontend calls against the specs and lists the calls no spec describes.

How to write a scenario: `dit ai spec morse`.
