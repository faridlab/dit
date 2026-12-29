# What an agent can pick up, for programs: `dit ready --format json`

- `dit ready --format json` prints one line of JSON in a versioned shape (`dit.ready`, version 1):
  the issues that are ready, and those held for proof, by priority and then number. Text stays the
  default. Each list holds 50 issues, or as many as `--limit` says, up to 500; the rest is counted,
  with the command that reads it. Text is never cut.
- Each issue says whether `dit claim` by you would go through (`pickable`), why not, who holds it
  and until when, and the command that claims it. An issue that is ready only because of `--until`
  is `pickable: false`, because a claim uses the configured gate. The rules of `dit claim` did not
  change, and it still decides.
- The answer names the commit it describes, or fails with exit code 3. Issue files that cannot be
  read are counted apart from what the limit left out, and both lists are then `partial`.
- `dit ready --until <status>` names the issues held for proof at the gate you asked for. They were
  judged at the configured gate, so an issue behind a blocker in review was in neither list.
- The list `dit ready` prints cannot be changed by what someone wrote in a title, lane, scenario or
  environment: control characters print as spaces, and an environment name is quoted in the command
  that proves it.
- `dit ready` says on standard error how many issue files it could not read, so "nothing ready" is
  not taken for the whole truth. Standard output is unchanged.
