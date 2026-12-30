# Flows: people and AI agents on one plan

![The flow of a checkout project: four lanes, four phases, and the critical path in green](../images/flow.png)

One plan that every session, human or agent, reads before it starts and
writes to as it works.

- **Lanes and claims.** Each work stream is a lane. `dit claim` marks a task
  as yours, and a claim expires when a session goes quiet, so nothing stays
  locked by an agent that stopped.
- **Readiness is computed, never typed.** `dit ready --lane frontend` lists
  what can start right now. `blocked_by` gates work; `fed_by` draws a handoff
  and blocks nothing.
- **The whole picture in one command.** `dit flow show` prints every issue by
  stage and lane, who holds what, and the critical path. The browser draws it
  as a diagram.
- **Nobody has to be asked.** A question on an issue lands in that lane's
  `dit inbox`.
- **Every agent reads the same rules.** `dit ai init` writes the agent guide,
  and `dit ai spec` prints it from the binary you run, so the guide never
  drifts from the tool.

```console
$ dit ready --lane frontend
#6   frontend  Place order button and confirmation screen

held until proven (blockers are through; the seam is not):
#7   frontend  Pay by card step
     needs pay-intent: not proven on local
```

The agent guide has the details: `dit ai spec flow`.
