unreleased dit code maps Python — ask `dit code users | uses | path | hubs` before grepping a Python repository; every refresh prints the source roots it used
unreleased tsconfig aliases are read from every file the root tsconfig references — a Vite webapp's `@/` imports resolve, and a refresh warns when alias-shaped imports look external
unreleased bodies come from files — `dit issue comment --template <name> --body-file -` posts a filled template with no editor, and `dit templates show` prints the skeleton
unreleased digest pages — `dit docs digest <file> --as <name>` records the source's content hash, and `dit doctor` names a digest whose source moved
unreleased notes carry pins — `dit docs note "<title>" --pin "symbol <root>:<path> <name>"` (or lines, or a branch) stays fresh while its pin holds; `dit doctor` says when it moved
unreleased decisions are written down — an ADR records Decided by, Supersedes and Applies to; the newest decision wins, and a conflict becomes a question in the decider's lane
unreleased `dit arrivals --since <commit>` — one stateless read of what other sessions decided and moved, ending with the commit to pass back
unreleased `dit ai brief` — the session-start line: arrivals, decisions, and whether this binary moved past your guide
unreleased `dit ai page <ref> --budget N` — the task's one budgeted read: the issue, what waits on it, the decisions that apply, the code to read; every cut named
