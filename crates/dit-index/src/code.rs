//! The code map (ADR 0025): maps, files, imports, symbols, calls and the
//! parse cache keyed by blob — all derived from source at HEAD.

use rusqlite::{params, TransactionBehavior};

use crate::{Index, IndexError};

/// A `dit-map` fence as read at reindex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCodeMap {
    pub map: String,
    pub path: String,
    pub line: usize,
    pub body: String,
    pub problem: Option<String>,
}

/// One map entry as judged against the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMapEntry {
    pub map: String,
    pub idx: usize,
    pub task: String,
    pub why: Option<String>,
    pub change: Vec<String>,
    pub example: Option<String>,
    pub never: Vec<String>,
    /// `holds`, `unconfirmed`, `stale:<commits>` or `broken`.
    pub health: String,
    /// Newline-separated reasons, for `broken`.
    pub detail: String,
}

/// One stored import, as the resolution pass and the queries read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCodeImport {
    pub id: i64,
    pub root: String,
    pub path: String,
    pub lang: String,
    pub specifier: String,
    pub names: Vec<String>,
    pub reexport: bool,
    pub line: u32,
    /// The file it resolved to; `None` when external or unresolved.
    pub target: Option<String>,
    pub external: bool,
}

/// What one Kotlin file refers to, for the inferred same-package edges.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KotlinReferences {
    pub path: String,
    pub package: Option<String>,
    /// Names it calls (their head) or names as a type, with a line; `0`
    /// when the line is not known (a supertype).
    pub names: Vec<(String, u32)>,
    /// Packages it imports with `*`.
    pub wildcards: Vec<String>,
}

/// A resolved import that takes names from its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedImport {
    pub root: String,
    pub path: String,
    pub names: Vec<String>,
    pub target: String,
}

/// A file that imports another, and what it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeImporter {
    pub root: String,
    pub path: String,
    pub names: Vec<String>,
    pub line: u32,
    pub reexport: bool,
}

/// A defined symbol, with where it lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCodeSymbol {
    pub root: String,
    pub path: String,
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub exported: bool,
}

/// A call made in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCodeCall {
    pub path: String,
    pub callee: String,
    pub line: u32,
}

fn split_names(joined: &str) -> Vec<String> {
    joined
        .split(',')
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

/// One declared route as the index holds it: `(root, path, verb, route,
/// line)`.
pub type StoredRoute = (String, String, String, String, u32);

impl Index {
    /// Forget every map fence and its judged entries.
    pub fn clear_code_maps(&mut self) -> Result<(), IndexError> {
        self.conn.execute("DELETE FROM code_map_entries", [])?;
        self.conn.execute("DELETE FROM code_maps", [])?;
        Ok(())
    }

    /// Forget the maps one document declared, before its fences are re-read.
    pub fn clear_code_maps_at(&mut self, path: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "DELETE FROM code_map_entries WHERE map IN (SELECT map FROM code_maps WHERE path = ?1)",
            params![path],
        )?;
        self.conn
            .execute("DELETE FROM code_maps WHERE path = ?1", params![path])?;
        Ok(())
    }

    /// Record a map fence. The first document to name a map keeps it; a
    /// second is refused (`false`), like a second fence for a flow.
    pub fn upsert_code_map(&mut self, map: &StoredCodeMap) -> Result<bool, IndexError> {
        use rusqlite::OptionalExtension;
        let taken: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM code_maps WHERE map = ?1",
                params![map.map],
                |r| r.get(0),
            )
            .optional()?;
        if taken.is_some_and(|t| t != map.path) {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO code_maps (map, path, line, body, problem) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![map.map, map.path, map.line as i64, map.body, map.problem],
        )?;
        Ok(true)
    }

    /// Every map fence, by name.
    pub fn code_maps(&self) -> Result<Vec<StoredCodeMap>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT map, path, line, body, problem FROM code_maps ORDER BY map")?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredCodeMap {
                map: r.get(0)?,
                path: r.get(1)?,
                line: r.get::<_, i64>(2)? as usize,
                body: r.get(3)?,
                problem: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Replace one map's judged entries.
    pub fn replace_code_map_entries(
        &mut self,
        map: &str,
        entries: &[StoredMapEntry],
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM code_map_entries WHERE map = ?1", params![map])?;
        for e in entries {
            tx.execute(
                "INSERT INTO code_map_entries \
                 (map, idx, task, why, change, example, never, health, detail) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    map,
                    e.idx as i64,
                    e.task,
                    e.why,
                    e.change.join("\n"),
                    e.example,
                    e.never.join("\n"),
                    e.health,
                    e.detail
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every judged entry, by map then position.
    pub fn code_map_entries(&self) -> Result<Vec<StoredMapEntry>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT map, idx, task, why, change, example, never, health, detail \
             FROM code_map_entries ORDER BY map, idx",
        )?;
        let lines = |t: String| -> Vec<String> {
            t.lines()
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let rows = stmt.query_map([], |r| {
            Ok(StoredMapEntry {
                map: r.get(0)?,
                idx: r.get::<_, i64>(1)? as usize,
                task: r.get(2)?,
                why: r.get(3)?,
                change: lines(r.get(4)?),
                example: r.get(5)?,
                never: lines(r.get(6)?),
                health: r.get(7)?,
                detail: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Each indexed file of a code root, with the blob it was read at.
    pub fn code_blobs(
        &self,
        root: &str,
    ) -> Result<std::collections::HashMap<String, String>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, blob_sha FROM code_files WHERE root = ?1")?;
        let rows = stmt.query_map(params![root], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The cached extractor output for these `(blob, lang)` pairs, as stored.
    pub fn cached_facts(
        &self,
        keys: &[(String, String)],
    ) -> Result<std::collections::HashMap<(String, String), String>, IndexError> {
        let mut out = std::collections::HashMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT facts FROM code_blob_cache WHERE blob_sha = ?1 AND lang = ?2")?;
        for (blob, lang) in keys {
            use rusqlite::OptionalExtension;
            let hit: Option<String> = stmt
                .query_row(params![blob, lang], |r| r.get(0))
                .optional()?;
            if let Some(facts) = hit {
                out.insert((blob.clone(), lang.clone()), facts);
            }
        }
        Ok(out)
    }

    /// Remember extractor output by blob, and mark these entries used now.
    pub fn store_facts(
        &mut self,
        rows: &[(String, String, String)],
        touched: &[(String, String)],
        now: i64,
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut put = tx.prepare(
                "INSERT OR REPLACE INTO code_blob_cache (blob_sha, lang, facts, used) \
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (blob, lang, facts) in rows {
                put.execute(params![blob, lang, facts, now])?;
            }
            let mut touch = tx.prepare(
                "UPDATE code_blob_cache SET used = ?3 WHERE blob_sha = ?1 AND lang = ?2",
            )?;
            for (blob, lang) in touched {
                touch.execute(params![blob, lang, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Keep the `keep` most recently used cache entries, plus every blob a
    /// mapped file holds now.
    pub fn prune_blob_cache(&mut self, keep: usize) -> Result<usize, IndexError> {
        // Counting is cheap; the delete is not — run it only once over.
        let size: i64 = self
            .conn
            .query_row("SELECT count(*) FROM code_blob_cache", [], |r| r.get(0))?;
        if size as usize <= keep {
            return Ok(0);
        }
        let n = self.conn.execute(
            "DELETE FROM code_blob_cache WHERE rowid IN ( \
               SELECT c.rowid FROM code_blob_cache c \
               WHERE NOT EXISTS (SELECT 1 FROM code_files f WHERE f.blob_sha = c.blob_sha) \
               ORDER BY c.used DESC LIMIT -1 OFFSET ?1)",
            params![keep as i64],
        )?;
        Ok(n)
    }

    /// Forget every cached extraction — a new extractor reads differently.
    pub fn clear_blob_cache(&mut self) -> Result<(), IndexError> {
        self.conn.execute("DELETE FROM code_blob_cache", [])?;
        Ok(())
    }

    /// Replace one file's facts. Its imports are stored unresolved; the
    /// resolution pass sets their targets.
    pub fn replace_code_file(
        &mut self,
        root: &str,
        path: &str,
        blob: &str,
        lang: &str,
        generated: bool,
        facts: &dit_model::FileFacts,
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for table in [
            "code_symbols",
            "code_imports",
            "code_calls",
            "code_relations",
            "code_strings",
            "code_routes",
            "code_consts",
            "code_type_refs",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE root = ?1 AND path = ?2"),
                params![root, path],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO code_files (root, path, blob_sha, lang, generated, package) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![root, path, blob, lang, generated, facts.package],
        )?;
        for s in &facts.strings {
            tx.execute(
                "INSERT INTO code_strings (root, path, text, line) VALUES (?1, ?2, ?3, ?4)",
                params![root, path, s.text, s.line],
            )?;
        }
        for r in &facts.routes {
            tx.execute(
                "INSERT INTO code_routes (root, path, verb, route, line) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![root, path, r.verb, r.path, r.line],
            )?;
        }
        for t in &facts.type_refs {
            tx.execute(
                "INSERT INTO code_type_refs (root, path, name, line) VALUES (?1, ?2, ?3, ?4)",
                params![root, path, t.callee, t.line],
            )?;
        }
        for c in &facts.consts {
            tx.execute(
                "INSERT INTO code_consts (root, path, name, value) VALUES (?1, ?2, ?3, ?4)",
                params![root, path, c.name, c.value],
            )?;
        }
        for s in &facts.symbols {
            tx.execute(
                "INSERT INTO code_symbols (root, path, name, kind, line, exported) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![root, path, s.name, s.kind.as_str(), s.line, s.exported],
            )?;
        }
        for i in &facts.imports {
            tx.execute(
                "INSERT INTO code_imports (root, path, specifier, names, reexport, line) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    root,
                    path,
                    i.specifier,
                    i.names.join(","),
                    i.reexport,
                    i.line
                ],
            )?;
        }
        for c in &facts.calls {
            tx.execute(
                "INSERT INTO code_calls (root, path, callee, line) VALUES (?1, ?2, ?3, ?4)",
                params![root, path, c.callee, c.line],
            )?;
        }
        for r in &facts.relations {
            let kind = match r.kind {
                dit_model::RelationKind::Inherits => "inherits",
                dit_model::RelationKind::Implements => "implements",
            };
            tx.execute(
                "INSERT INTO code_relations (root, path, from_name, to_name, kind) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![root, path, r.from, r.to, kind],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Forget a file that is gone from HEAD or no longer covered.
    pub fn remove_code_file(&mut self, root: &str, path: &str) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for table in [
            "code_files",
            "code_symbols",
            "code_imports",
            "code_calls",
            "code_relations",
            "code_strings",
            "code_consts",
            "code_type_refs",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE root = ?1 AND path = ?2"),
                params![root, path],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Forget a whole code root — one no longer registered.
    pub fn remove_code_root(&mut self, root: &str) -> Result<(), IndexError> {
        for table in [
            "code_files",
            "code_symbols",
            "code_imports",
            "code_calls",
            "code_relations",
            "code_strings",
            "code_consts",
            "code_type_refs",
        ] {
            self.conn.execute(
                &format!("DELETE FROM {table} WHERE root = ?1"),
                params![root],
            )?;
        }
        Ok(())
    }

    /// The code roots the index holds files for.
    pub fn code_roots(&self) -> Result<Vec<String>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT root FROM code_files ORDER BY root")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every import of a root, with the language of the file it is in.
    pub fn code_imports_of_root(&self, root: &str) -> Result<Vec<StoredCodeImport>, IndexError> {
        self.code_imports_where("i.root = ?1 AND i.implied = 0", &[&root])
    }

    /// Replace a root's inferred edges: `(path, specifier, names, line,
    /// target)`, each pointing at a file of the same root.
    pub fn replace_implied_imports(
        &mut self,
        root: &str,
        rows: &[(String, String, Vec<String>, u32, String)],
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM code_imports WHERE root = ?1 AND implied = 1",
            params![root],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO code_imports (root, path, specifier, names, reexport, line, target, \
                 external, implied) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, 0, 1)",
            )?;
            for (path, specifier, names, line, target) in rows {
                stmt.execute(params![
                    root,
                    path,
                    specifier,
                    names.join(","),
                    line,
                    target
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every exported top-level Kotlin declaration of a root, with its file
    /// and package: `(path, package, name)`.
    pub fn kotlin_decls(&self, root: &str) -> Result<Vec<(String, String, String)>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path, f.package, s.name FROM code_symbols s JOIN code_files f \
             ON f.root = s.root AND f.path = s.path \
             WHERE s.root = ?1 AND f.lang = 'kotlin' AND f.package IS NOT NULL \
             AND s.exported = 1 AND instr(s.name, '::') = 0",
        )?;
        let rows = stmt.query_map(params![root], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The names each Kotlin file of a root refers to — the heads of what it
    /// calls, the types it names and extends — with its package and the
    /// wildcard packages it imports.
    pub fn kotlin_references(&self, root: &str) -> Result<Vec<KotlinReferences>, IndexError> {
        let mut files: std::collections::BTreeMap<String, KotlinReferences> =
            std::collections::BTreeMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT path, package FROM code_files WHERE root = ?1 AND lang = 'kotlin'",
            )?;
            let rows = stmt.query_map(params![root], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            for row in rows {
                let (path, package) = row?;
                files.insert(
                    path.clone(),
                    KotlinReferences {
                        path,
                        package,
                        ..KotlinReferences::default()
                    },
                );
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT c.path, c.callee, c.line FROM code_calls c JOIN code_files f \
             ON f.root = c.root AND f.path = c.path WHERE c.root = ?1 AND f.lang = 'kotlin'",
        )?;
        let rows = stmt.query_map(params![root], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? as u32,
            ))
        })?;
        for row in rows {
            let (path, callee, line) = row?;
            let head = callee.split('.').next().unwrap_or(&callee).to_owned();
            if let Some(entry) = files.get_mut(&path) {
                entry.names.push((head, line));
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT t.path, t.name, t.line FROM code_type_refs t JOIN code_files f \
             ON f.root = t.root AND f.path = t.path WHERE t.root = ?1 AND f.lang = 'kotlin'",
        )?;
        let rows = stmt.query_map(params![root], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? as u32,
            ))
        })?;
        for row in rows {
            let (path, name, line) = row?;
            if let Some(entry) = files.get_mut(&path) {
                entry.names.push((name, line));
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT r.path, r.to_name FROM code_relations r JOIN code_files f \
             ON f.root = r.root AND f.path = r.path WHERE r.root = ?1 AND f.lang = 'kotlin'",
        )?;
        let rows = stmt.query_map(params![root], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, to) = row?;
            if let Some(entry) = files.get_mut(&path) {
                entry.names.push((to, 0));
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT i.path, i.specifier FROM code_imports i JOIN code_files f \
             ON f.root = i.root AND f.path = i.path \
             WHERE i.root = ?1 AND f.lang = 'kotlin' AND i.implied = 0 AND i.specifier LIKE '%.*'",
        )?;
        let rows = stmt.query_map(params![root], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, spec) = row?;
            if let Some(entry) = files.get_mut(&path) {
                entry.wildcards.push(spec.trim_end_matches(".*").to_owned());
            }
        }
        Ok(files.into_values().collect())
    }

    /// Every path-shaped literal: `(root, path, text, line)`.
    /// Every route a decorator declares: `(root, path, verb, route, line)`.
    pub fn code_routes(&self) -> Result<Vec<StoredRoute>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT root, path, verb, route, line FROM code_routes ORDER BY root, path, line",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, i64>(4)? as u32,
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn code_strings(&self) -> Result<Vec<(String, String, String, u32)>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT root, path, text, line FROM code_strings ORDER BY root, path, line")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? as u32))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every string constant: `(root, path, name, value)`.
    pub fn code_consts(&self) -> Result<Vec<(String, String, String, String)>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT root, path, name, value FROM code_consts")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every resolved, non-implied import that takes names — how a literal
    /// finds a constant another file defines.
    pub fn code_named_imports(&self) -> Result<Vec<NamedImport>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT root, path, names, target FROM code_imports \
             WHERE target IS NOT NULL AND implied = 0 AND names != ''",
        )?;
        let rows = stmt.query_map([], |r| {
            let names: String = r.get(2)?;
            Ok(NamedImport {
                root: r.get(0)?,
                path: r.get(1)?,
                names: split_names(&names),
                target: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One file's imports.
    pub fn code_imports_of(
        &self,
        root: &str,
        path: &str,
    ) -> Result<Vec<StoredCodeImport>, IndexError> {
        self.code_imports_where("i.root = ?1 AND i.path = ?2", &[&root, &path])
    }

    fn code_imports_where(
        &self,
        clause: &str,
        binds: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<StoredCodeImport>, IndexError> {
        let sql = format!(
            "SELECT i.id, i.root, i.path, f.lang, i.specifier, i.names, i.reexport, i.line, \
             i.target, i.external FROM code_imports i JOIN code_files f \
             ON f.root = i.root AND f.path = i.path WHERE {clause} ORDER BY i.path, i.line"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(binds, |r| {
            let names: String = r.get(5)?;
            Ok(StoredCodeImport {
                id: r.get(0)?,
                root: r.get(1)?,
                path: r.get(2)?,
                lang: r.get(3)?,
                specifier: r.get(4)?,
                names: split_names(&names),
                reexport: r.get(6)?,
                line: r.get::<_, i64>(7)? as u32,
                target: r.get(8)?,
                external: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Record where one import resolved.
    pub fn set_code_import_target(
        &mut self,
        id: i64,
        target: Option<&str>,
        external: bool,
    ) -> Result<(), IndexError> {
        self.conn.execute(
            "UPDATE code_imports SET target = ?2, external = ?3 WHERE id = ?1",
            params![id, target, external],
        )?;
        Ok(())
    }

    /// Record many resolutions in one transaction.
    pub fn set_code_import_targets(
        &mut self,
        targets: &[(i64, Option<String>, bool)],
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt =
                tx.prepare("UPDATE code_imports SET target = ?2, external = ?3 WHERE id = ?1")?;
            for (id, target, external) in targets {
                stmt.execute(params![id, target, external])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The files importing `target` in a root — one row per file, the names
    /// of every import that reaches it merged, so a from-import split per
    /// name does not count a file twice. A re-export stays its own row:
    /// `users` treats it as a hop, not a user.
    pub fn code_importers(
        &self,
        root: &str,
        target: &str,
    ) -> Result<Vec<CodeImporter>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT root, path, names, line, reexport FROM code_imports \
             WHERE root = ?1 AND target = ?2 ORDER BY path, line",
        )?;
        let rows = stmt.query_map(params![root, target], |r| {
            let names: String = r.get(2)?;
            Ok(CodeImporter {
                root: r.get(0)?,
                path: r.get(1)?,
                names: split_names(&names),
                line: r.get::<_, i64>(3)? as u32,
                reexport: r.get(4)?,
            })
        })?;
        let mut out: Vec<CodeImporter> = Vec::new();
        for row in rows.collect::<Result<Vec<_>, _>>()? {
            match out
                .iter_mut()
                .find(|g| g.path == row.path && g.reexport == row.reexport)
            {
                Some(g) => {
                    g.line = g.line.min(row.line);
                    for n in row.names {
                        if !g.names.contains(&n) {
                            g.names.push(n);
                        }
                    }
                }
                None => out.push(row),
            }
        }
        Ok(out)
    }

    /// Symbols with exactly this name, anywhere.
    pub fn code_symbols_named(&self, name: &str) -> Result<Vec<StoredCodeSymbol>, IndexError> {
        self.code_symbols_where("name = ?1", &[&name])
    }

    /// Symbols a file defines.
    pub fn code_symbols_of(
        &self,
        root: &str,
        path: &str,
    ) -> Result<Vec<StoredCodeSymbol>, IndexError> {
        self.code_symbols_where("root = ?1 AND path = ?2", &[&root, &path])
    }

    /// Symbols and files whose name contains `text`, bounded.
    pub fn code_symbols_like(
        &self,
        text: &str,
        limit: usize,
    ) -> Result<Vec<StoredCodeSymbol>, IndexError> {
        let pattern = format!("%{text}%");
        let sql_limit = limit as i64;
        self.code_symbols_where("name LIKE ?1 LIMIT ?2", &[&pattern, &sql_limit])
    }

    fn code_symbols_where(
        &self,
        clause: &str,
        binds: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<StoredCodeSymbol>, IndexError> {
        let sql = format!(
            "SELECT root, path, name, kind, line, exported FROM code_symbols WHERE {clause}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(binds, |r| {
            Ok(StoredCodeSymbol {
                root: r.get(0)?,
                path: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                line: r.get::<_, i64>(4)? as u32,
                exported: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The calls a file makes.
    pub fn code_calls_of(&self, root: &str, path: &str) -> Result<Vec<StoredCodeCall>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT path, callee, line FROM code_calls WHERE root = ?1 AND path = ?2 ORDER BY line",
        )?;
        let rows = stmt.query_map(params![root, path], |r| {
            Ok(StoredCodeCall {
                path: r.get(0)?,
                callee: r.get(1)?,
                line: r.get::<_, i64>(2)? as u32,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Files whose path contains `text`, bounded.
    pub fn code_files_like(
        &self,
        text: &str,
        limit: usize,
    ) -> Result<Vec<(String, String)>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT root, path FROM code_files WHERE path LIKE ?1 ORDER BY length(path), path LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![format!("%{text}%"), limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether a file is marked generated.
    pub fn code_file_generated(&self, root: &str, path: &str) -> Result<Option<bool>, IndexError> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row(
                "SELECT generated FROM code_files WHERE root = ?1 AND path = ?2",
                params![root, path],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The most-imported files of a root (or every root): fan-in, descending.
    /// Generated targets are left out unless `generated` asks for them: the
    /// most-imported file of a schema-driven app is always its generated base
    /// client, which says nothing about the code people write.
    pub fn code_hubs(
        &self,
        root: Option<&str>,
        limit: usize,
        generated: bool,
    ) -> Result<Vec<(String, String, usize)>, IndexError> {
        let sql = "SELECT i.root, i.target, COUNT(DISTINCT i.path) AS n FROM code_imports i \
                   LEFT JOIN code_files f ON f.root = i.root AND f.path = i.target \
                   WHERE i.target IS NOT NULL AND (?1 IS NULL OR i.root = ?1) \
                   AND (?3 OR COALESCE(f.generated, 0) = 0) \
                   GROUP BY i.root, i.target ORDER BY n DESC, i.target LIMIT ?2";
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![root, limit as i64, generated], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as usize))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every resolved import edge of a root: `(from, to)`.
    /// Every mapped file of a root, with whether it is generated.
    pub fn code_files_of(&self, root: &str) -> Result<Vec<(String, bool)>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, generated FROM code_files WHERE root = ?1 ORDER BY path")?;
        let rows = stmt.query_map(params![root], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn code_edges(&self, root: &str) -> Result<Vec<(String, String)>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT path, target FROM code_imports WHERE root = ?1 AND target IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![root], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
