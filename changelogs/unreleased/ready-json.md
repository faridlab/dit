# What an agent can pick up, for programs: `dit ready --format json`

- `dit ready --until <status>` names the issues held for proof at the gate you asked for. They were
  judged at the configured gate, so an issue behind a blocker in review was in neither list.
- The list `dit ready` prints cannot be changed by what someone wrote in a title, lane, scenario or
  environment: control characters print as spaces, and an environment name is quoted in the command
  that proves it.
