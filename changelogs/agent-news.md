0.22.0 `dit ai page <ref> --format json` — the context page as one JSON line: blockers, decisions and whether they stand, newest comments, and what was left out; exit 3 instead of an answer from an older state
0.22.0 `dit ready --format json` — what is ready, and per issue whether `dit claim` by you would go through (`pickable`), why not, and the command
0.22.0 an issue may hold an `ai_context` — `dit issue context show <ref>` prints it and `dit ai page` shows it first; write one only when asked to
0.22.0 a save commits only its own files — what you staged stays staged; when DIT says a file is older here than the last commit, do what the message says instead of forcing it
0.21.0 dit code maps Python — ask `dit code users | uses | path | hubs` before grepping a Python repository; every refresh prints the source roots it used
0.21.0 tsconfig aliases are read from every file the root tsconfig references — a Vite webapp's `@/` imports resolve, and a refresh warns when alias-shaped imports look external
0.21.0 bodies come from files — `dit issue comment --template <name> --body-file -` posts a filled template with no editor, and `dit templates show` prints the skeleton
0.21.0 digest pages — `dit docs digest <file> --as <name>` records the source's content hash, and `dit doctor` names a digest whose source moved
0.21.0 notes carry pins — `dit docs note "<title>" --pin "symbol <root>:<path> <name>"` (or lines, or a branch) stays fresh while its pin holds; `dit doctor` says when it moved
0.21.0 decisions are written down — an ADR records Decided by, Supersedes and Applies to; the newest decision wins, and a conflict becomes a question in the decider's lane
0.21.0 `dit arrivals --since <commit>` — one stateless read of what other sessions decided and moved, ending with the commit to pass back
0.21.0 `dit ai brief` — the session-start line: arrivals, decisions, and whether this binary moved past your guide
0.21.0 `dit ai page <ref> --budget N` — the task's one budgeted read: the issue, what waits on it, the decisions that apply, the code to read; every cut named
0.21.0 `dit renumber --duplicates --dry-run` — repairs `#numbers` held by several issues; run it, check the text it lists, then run it without `--dry-run`
unreleased `dit ai page <ref> --format json` — the same budgeted read for a program: blockers with their state, decisions with what superseded them, open questions, comments and code, each with what was left out and the command that reads it
unreleased `dit ready --format json` — what you can start, for a program: each issue with whether a claim by you goes through (`pickable`), why not, who holds it, and the command that claims it; 50 per list, `--limit` up to 500, the rest counted
unreleased `dit issue context show | set --file - | clear '#<n>'` — an issue may carry an AI context: what done means, what is out of scope, what to read first; `dit ai page` shows it before everything else, `check --lane <lane>` lists who has one, and readiness ignores it
