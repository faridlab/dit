//! The index's DDL and its version. A version bump makes every existing
//! index rebuild from git on open — the index is disposable, so changing a
//! table never needs a migration.

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS issues (
  id          TEXT PRIMARY KEY,
  number      INTEGER,
  path        TEXT NOT NULL,
  blob_sha    TEXT NOT NULL,
  short_ref   TEXT NOT NULL,
  title       TEXT NOT NULL,
  type        TEXT NOT NULL,
  status      TEXT NOT NULL,
  priority    TEXT,
  reporter    TEXT,
  epic        TEXT,
  estimate    INTEGER,
  sprint      TEXT,
  due         TEXT,
  start       TEXT,
  lane        TEXT,
  claimed_by  TEXT,
  claimed_at  TEXT,
  created     TEXT NOT NULL,
  updated     TEXT NOT NULL,
  body        TEXT NOT NULL,
  env         TEXT,
  ai_context  TEXT
);

CREATE TABLE IF NOT EXISTS issue_assignees (
  issue_id TEXT NOT NULL,
  pos      INTEGER NOT NULL,
  alias    TEXT NOT NULL,
  PRIMARY KEY (issue_id, alias)
);
CREATE TABLE IF NOT EXISTS issue_labels (
  issue_id TEXT NOT NULL,
  pos      INTEGER NOT NULL,
  label    TEXT NOT NULL,
  PRIMARY KEY (issue_id, label)
);
CREATE TABLE IF NOT EXISTS issue_blocked_by (
  issue_id      TEXT NOT NULL,
  pos           INTEGER NOT NULL,
  blocked_by_id TEXT NOT NULL,
  PRIMARY KEY (issue_id, blocked_by_id)
);
CREATE TABLE IF NOT EXISTS issue_fed_by (
  issue_id  TEXT NOT NULL,
  pos       INTEGER NOT NULL,
  fed_by_id TEXT NOT NULL,
  PRIMARY KEY (issue_id, fed_by_id)
);
CREATE TABLE IF NOT EXISTS issue_flows (
  issue_id TEXT NOT NULL,
  pos      INTEGER NOT NULL,
  flow     TEXT NOT NULL,
  PRIMARY KEY (issue_id, flow)
);
-- ADR 0024: the scenarios an issue needs proven, and the ones it proves.
CREATE TABLE IF NOT EXISTS issue_needs_scenarios (
  issue_id TEXT NOT NULL,
  pos      INTEGER NOT NULL,
  scenario TEXT NOT NULL,
  PRIMARY KEY (issue_id, scenario)
);
CREATE TABLE IF NOT EXISTS issue_proves (
  issue_id TEXT NOT NULL,
  pos      INTEGER NOT NULL,
  scenario TEXT NOT NULL,
  PRIMARY KEY (issue_id, scenario)
);

CREATE TABLE IF NOT EXISTS releases (
  version    TEXT PRIMARY KEY,
  path       TEXT NOT NULL,
  status     TEXT NOT NULL,
  target_ref TEXT,
  repo       TEXT,
  target     TEXT
);
CREATE TABLE IF NOT EXISTS release_includes (
  version  TEXT NOT NULL,
  pos      INTEGER NOT NULL,
  issue_id TEXT NOT NULL,
  PRIMARY KEY (version, issue_id)
);

CREATE TABLE IF NOT EXISTS comments (
  id       TEXT PRIMARY KEY,
  issue_id TEXT NOT NULL,
  author   TEXT NOT NULL,
  at       TEXT NOT NULL,
  reply_to TEXT,
  body     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_comments_issue ON comments(issue_id, at);

CREATE TABLE IF NOT EXISTS field_events (
  seq        INTEGER PRIMARY KEY,
  issue_id   TEXT NOT NULL,
  field      TEXT NOT NULL,
  old_value  TEXT,
  new_value  TEXT,
  author     TEXT NOT NULL,
  commit_sha TEXT NOT NULL,
  parent_sha TEXT NOT NULL DEFAULT '',
  ts         TEXT NOT NULL,
  source     TEXT NOT NULL,
  UNIQUE (commit_sha, parent_sha, issue_id, field, source)
);
CREATE INDEX IF NOT EXISTS idx_events_issue_field ON field_events(issue_id, field, seq);

-- The authored half of a flow diagram (ADR 0020), parsed from a `dit-flow`
-- fence at reindex. Stored so the read path still answers from the index
-- (I2) instead of walking the document tree every time a diagram is drawn.
-- `problem` is set when the fence did not parse: the flow still draws, under
-- a banner naming the document and line.
CREATE TABLE IF NOT EXISTS flow_shapes (
  flow     TEXT PRIMARY KEY,
  path     TEXT NOT NULL,
  line     INTEGER NOT NULL,
  shape    TEXT NOT NULL,
  problem  TEXT
);

-- Morse (§20, ADR 0022). Both tables are a catalogue, not a copy: the
-- operations are rebuilt from the OpenAPI document at every reindex and the
-- document stays the only source of truth for them (I5). Nothing here is
-- ever written back to a file, and reading either table never fetches
-- anything (I11).
CREATE TABLE IF NOT EXISTS morse_specs (
  spec_id  TEXT PRIMARY KEY,
  repo     TEXT,
  path     TEXT NOT NULL,
  head     TEXT,
  title    TEXT,
  version  TEXT,
  problem  TEXT,
  servers  TEXT NOT NULL DEFAULT ''   -- one `url<TAB>description` per line
);

-- `params`, `body` and `responses` hold one entry per line, tab-separated:
-- `name<TAB>in<TAB>required`, `name<TAB>type<TAB>required`, `code`.
CREATE TABLE IF NOT EXISTS morse_operations (
  spec_id      TEXT NOT NULL,
  operation_id TEXT NOT NULL,
  method       TEXT NOT NULL,
  path         TEXT NOT NULL,
  summary      TEXT,
  tag          TEXT,
  params       TEXT NOT NULL DEFAULT '',
  body         TEXT NOT NULL DEFAULT '',
  responses    TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (spec_id, operation_id)
);

-- One scenario per name, like flow shapes: a second fence for the same
-- scenario is a warning rather than a merge, because two chains under one
-- name have no defined resolution.
CREATE TABLE IF NOT EXISTS morse_scenarios (
  scenario TEXT PRIMARY KEY,
  path     TEXT NOT NULL,
  line     INTEGER NOT NULL,
  spec_id  TEXT NOT NULL,
  pin      TEXT NOT NULL,
  env      TEXT,
  body     TEXT NOT NULL,
  problem  TEXT,
  stale_by INTEGER,
  broken   TEXT
);

-- Where each scenario was proven green, one row per environment (ADR 0024).
-- The claim is authored in the fence by `dit morse sync`; how far the spec has
-- moved since (`stale_by`) is judged at reindex, like the scenario's own pin.
CREATE TABLE IF NOT EXISTS morse_proofs (
  scenario  TEXT NOT NULL,
  env       TEXT NOT NULL,
  pin       TEXT NOT NULL,
  proven_on TEXT NOT NULL,
  stale_by  INTEGER,
  broken    TEXT,
  PRIMARY KEY (scenario, env)
);

-- The code map (ADR 0025): per code root, the files read and what each one
-- defines, imports, calls and extends. Derived from source at reindex, keyed
-- by blob so an unchanged file is never re-parsed; never written to a file.
CREATE TABLE IF NOT EXISTS code_files (
  root      TEXT NOT NULL,
  path      TEXT NOT NULL,
  blob_sha  TEXT NOT NULL,
  lang      TEXT NOT NULL,
  generated INTEGER NOT NULL,
  package   TEXT,
  PRIMARY KEY (root, path)
);
CREATE INDEX IF NOT EXISTS code_files_blob ON code_files (blob_sha);
CREATE TABLE IF NOT EXISTS code_symbols (
  root     TEXT NOT NULL,
  path     TEXT NOT NULL,
  name     TEXT NOT NULL,
  kind     TEXT NOT NULL,
  line     INTEGER NOT NULL,
  exported INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS code_symbols_name ON code_symbols (name);
-- Every per-file table is replaced by (root, path) whenever a file changes;
-- without these each replacement scans the whole table.
CREATE INDEX IF NOT EXISTS code_symbols_path ON code_symbols (root, path);
CREATE TABLE IF NOT EXISTS code_imports (
  id        INTEGER PRIMARY KEY,
  root      TEXT NOT NULL,
  path      TEXT NOT NULL,
  specifier TEXT NOT NULL,
  names     TEXT NOT NULL,
  reexport  INTEGER NOT NULL,
  line      INTEGER NOT NULL,
  target    TEXT,
  external  INTEGER NOT NULL DEFAULT 0,
  -- 1 for an edge the resolver inferred rather than one written: a Kotlin
  -- file using a declaration of its own package, or of a wildcard import.
  -- Rebuilt on every refresh, because it depends on other files.
  implied   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS code_imports_target ON code_imports (root, target);
CREATE INDEX IF NOT EXISTS code_imports_path ON code_imports (root, path);
CREATE TABLE IF NOT EXISTS code_calls (
  root   TEXT NOT NULL,
  path   TEXT NOT NULL,
  callee TEXT NOT NULL,
  line   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS code_calls_path ON code_calls (root, path);
CREATE TABLE IF NOT EXISTS code_relations (
  root      TEXT NOT NULL,
  path      TEXT NOT NULL,
  from_name TEXT NOT NULL,
  to_name   TEXT NOT NULL,
  kind      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS code_relations_path ON code_relations (root, path);
-- Path-shaped string literals and string constants: the seam link (ADR 0025
-- milestone 3) matches them against the registered specs at query time.
CREATE TABLE IF NOT EXISTS code_strings (
  root TEXT NOT NULL,
  path TEXT NOT NULL,
  text TEXT NOT NULL,
  line INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS code_routes (
  root TEXT NOT NULL,
  path TEXT NOT NULL,
  verb TEXT NOT NULL,
  route TEXT NOT NULL,
  line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS code_strings_path ON code_strings (root, path);
CREATE INDEX IF NOT EXISTS code_routes_path ON code_routes (root, path);
CREATE TABLE IF NOT EXISTS code_consts (
  root  TEXT NOT NULL,
  path  TEXT NOT NULL,
  name  TEXT NOT NULL,
  value TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS code_consts_path ON code_consts (root, path);
-- What the extractor read out of one blob, whatever path or branch it came
-- from: switching back to a branch never parses a file seen before. `facts`
-- is the extractor's output as JSON; `used` orders what to evict first.
CREATE TABLE IF NOT EXISTS code_blob_cache (
  blob_sha TEXT NOT NULL,
  lang     TEXT NOT NULL,
  facts    TEXT NOT NULL,
  used     INTEGER NOT NULL,
  PRIMARY KEY (blob_sha, lang)
);
CREATE TABLE IF NOT EXISTS code_type_refs (
  root TEXT NOT NULL,
  path TEXT NOT NULL,
  name TEXT NOT NULL,
  line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS code_type_refs_path ON code_type_refs (root, path);

-- The authored half of the code map (ADR 0025): each `dit-map` fence as read
-- at reindex, and each entry as judged against the code at refresh.
CREATE TABLE IF NOT EXISTS code_maps (
  map     TEXT PRIMARY KEY,
  path    TEXT NOT NULL,
  line    INTEGER NOT NULL,
  body    TEXT NOT NULL,
  problem TEXT
);
CREATE TABLE IF NOT EXISTS code_map_entries (
  map     TEXT NOT NULL,
  idx     INTEGER NOT NULL,
  task    TEXT NOT NULL,
  why     TEXT,
  change  TEXT NOT NULL,
  example TEXT,
  never   TEXT NOT NULL,
  health  TEXT NOT NULL,
  detail  TEXT NOT NULL,
  PRIMARY KEY (map, idx)
);

-- One row per scenario: its most recent run. Cleared at reindex like the
-- rest of the derived tier, and never written back to a file.
CREATE TABLE IF NOT EXISTS morse_runs (
  scenario TEXT PRIMARY KEY,
  ran_at   INTEGER NOT NULL,
  passed   INTEGER NOT NULL,
  refused  TEXT,
  steps    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS state (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS issues_fts USING fts5(
  title, body, content='issues', content_rowid='rowid', tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS issues_fts_ai AFTER INSERT ON issues BEGIN
  INSERT INTO issues_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;
CREATE TRIGGER IF NOT EXISTS issues_fts_ad AFTER DELETE ON issues BEGIN
  INSERT INTO issues_fts(issues_fts, rowid, title, body)
    VALUES ('delete', old.rowid, old.title, old.body);
END;
CREATE TRIGGER IF NOT EXISTS issues_fts_au AFTER UPDATE OF title, body ON issues BEGIN
  INSERT INTO issues_fts(issues_fts, rowid, title, body)
    VALUES ('delete', old.rowid, old.title, old.body);
  INSERT INTO issues_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;

-- Wiki links (ADR 0033), derived from issue bodies, comments and doc pages.
-- `source` is the issue id, comment id or page path; `issue_id` the issue a
-- body or comment belongs to (NULL for a page). The target is kept as
-- written and resolved by joining on `issues.short_ref` when read.
CREATE TABLE IF NOT EXISTS links (
  source_kind TEXT NOT NULL,
  source      TEXT NOT NULL,
  issue_id    TEXT,
  target      TEXT NOT NULL,
  seq         INTEGER NOT NULL,
  PRIMARY KEY (source_kind, source, target)
);
CREATE INDEX IF NOT EXISTS idx_links_target ON links(target);
CREATE INDEX IF NOT EXISTS idx_links_issue ON links(issue_id);
"#;

/// Bumped whenever the schema below changes shape. The index is disposable —
/// an on-disk file stamped with an older version is dropped and rebuilt from
/// git rather than migrated in place (§6: SQLite is only an index).
pub(crate) const INDEX_VERSION: i64 = 15;
