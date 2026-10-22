# A question is an issue in the answerer's lane

- `dit init` seeds a `question` issue template: `## Ask` (one question a yes or a name
  settles), `## Recommendation` (what we would do if nobody answers, written before
  sending), `## Answer` (filled in by the person the lane belongs to).
- A question asked of a person is created in their lane —
  `dit issue new "<question>" --template question --lane <decider>` — so `dit ready` never
  offers it to an agent as work; the issues it gates name it in `blocked_by` and become
  ready the moment it closes. The agent guide's precedence rule now names the command.
