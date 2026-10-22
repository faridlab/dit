# tsconfig references and extends, and a warning when aliases are missed

- The code map reads `compilerOptions.paths` from the files a root `tsconfig.json`
  points at, not only the root file: the projects under `references` (Vite's default
  solution-style layout) and the files it `extends` (relative paths only — a package
  name such as `@tsconfig/…` names nothing to read). On a standard Vite webapp, where
  the root file holds only `references` and the `@/*` alias lives in
  `tsconfig.app.json`, every `@/…` import resolved as an external package before, and
  `users`, `path` and `hubs` came back mostly empty while looking complete.
- Block comments are now stripped as well as line comments, outside strings: a
  config carrying `/* Bundler mode */` parsed to no aliases before, and an alias
  pattern such as `"@/*"` carries a comment opener inside its quotes.
- Each file's `paths` resolve against its own `baseUrl` and directory, so a base
  config's `baseUrl` carries to the files that extend it.
- A refresh now warns when more than a fifth of a root's imports look like path
  aliases (`@/`, `~/`, `#`) yet resolved as external packages — the sign of an alias
  the map did not read, whatever the cause. The warning prints after the refresh
  line and shows in the map screen's banner.
