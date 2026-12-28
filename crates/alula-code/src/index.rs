//! Per-project SQLite index. Only refresh() writes symbols. Editor navigation
//! opens an independent read-only connection to the last committed generation.
use crate::syntax::{MAX_SOURCE_BYTES, Symbol, SymbolKind, grammar, index_symbols};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

const INDEX_VERSION: i64 = 11;

pub struct SymbolIndex {
    db: Connection,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IndexUpdate {
    pub indexed: usize,
    pub removed: usize,
}

impl SymbolIndex {
    /// Readers must never acquire the writer lock to migrate or refresh an index.
    pub fn open_snapshot(path: &Path, root: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_millis(200))?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version == INDEX_VERSION, "index needs refresh");
        let bytes: Vec<u8> = db.query_row("SELECT root FROM project", [], |r| r.get(0))?;
        ensure!(
            bytes == root.canonicalize()?.as_os_str().as_encoded_bytes(),
            "symbol index belongs to another project"
        );
        Ok(Self { db })
    }

    pub(crate) fn check_root(&self, root: &Path) -> Result<()> {
        let bytes: Vec<u8> = self
            .db
            .query_row("SELECT root FROM project", [], |r| r.get(0))?;
        ensure!(
            bytes == root.as_os_str().as_encoded_bytes(),
            "symbol index belongs to another project"
        );
        Ok(())
    }

    pub(crate) fn matches_digest(&self, path: &Path, expected: &[u8]) -> Result<bool> {
        let digest: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT digest FROM file WHERE path=?")?
            .query_row([path.as_os_str().as_encoded_bytes()], |r| r.get(0))
            .optional()?;
        Ok(digest.as_deref() == Some(expected))
    }

    pub fn open(db_path: &Path) -> Result<Self> {
        let mut db = Connection::open(db_path)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "cache_size", -2048)?;
        db.pragma_update(None, "temp_store", "FILE")?;
        let migration = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = migration.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => migration.execute_batch("
                CREATE TABLE project (root BLOB NOT NULL);
                CREATE TABLE file (path BLOB PRIMARY KEY, digest BLOB NOT NULL);
                CREATE TABLE symbol (
                    path BLOB NOT NULL REFERENCES file(path) ON DELETE CASCADE,
                    name TEXT NOT NULL, kind INTEGER NOT NULL, line INTEGER NOT NULL, column INTEGER NOT NULL
                );
                CREATE INDEX symbol_path ON symbol(path);
                CREATE INDEX symbol_name ON symbol(name, kind);
            ")?,
            1..=4 => migration.execute_batch("DELETE FROM file;")?,
            5..=INDEX_VERSION => {}
            _ => anyhow::bail!("unsupported symbol index version {version}"),
        }
        if version < 6 {
            // PHP type keys are derived from the same syntax tree as symbols.
            migration.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS php_lookup (
                    path BLOB NOT NULL REFERENCES file(path) ON DELETE CASCADE,
                    key TEXT NOT NULL, PRIMARY KEY(path,key)
                ) WITHOUT ROWID;
                CREATE INDEX IF NOT EXISTS php_key ON php_lookup(key);
            ",
            )?;
        }
        if version < 10 {
            migration.execute_batch(
                "CREATE TABLE IF NOT EXISTS vue_import (
                    path BLOB NOT NULL REFERENCES file(path) ON DELETE CASCADE,
                    target BLOB NOT NULL, PRIMARY KEY(path,target)
                ) WITHOUT ROWID;
                CREATE INDEX IF NOT EXISTS vue_target ON vue_import(target);",
            )?;
        }
        if (5..INDEX_VERSION).contains(&version) {
            // v6 added PHP type keys, v7 Go variables, v8 Python module bindings
            // v9 JS/TS constants, v10 Vue component imports, v11 mixin consumers.
            let mut files = migration.prepare("SELECT path FROM file")?;
            let paths = files
                .query_map([], |row| Ok(path_from_bytes(row.get(0)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut invalidate = migration.prepare("UPDATE file SET digest=x'' WHERE path=?")?;
            for path in paths {
                let lang = crate::LanguageId::detect(&path);
                if (version < 7 && lang == crate::LanguageId::Go)
                    || (version < 6 && lang == crate::LanguageId::Php)
                    || (version < 8 && lang == crate::LanguageId::Python)
                    || (version < 10 && lang.compatible(crate::LanguageId::JavaScript))
                    || (version < 11 && lang == crate::LanguageId::Vue)
                {
                    invalidate.execute([path.as_os_str().as_encoded_bytes()])?;
                }
            }
        }
        if version < INDEX_VERSION {
            migration.pragma_update(None, "user_version", INDEX_VERSION)?;
        }
        migration.commit()?;
        Ok(Self { db })
    }

    pub fn refresh(
        &mut self,
        root: &Path,
        options: &crate::SearchOptions,
        cancel: &AtomicBool,
    ) -> Result<IndexUpdate> {
        crate::files::check_cancel(cancel)?;
        let canonical_root = root.canonicalize()?;
        let scan = crate::files::FileScan::new(root, options, cancel)?;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let root_bytes = canonical_root.as_os_str().as_encoded_bytes();
        let project: Option<Vec<u8>> = tx
            .query_row("SELECT root FROM project", [], |row| row.get(0))
            .optional()?;
        match project {
            Some(project) => ensure!(
                project == root_bytes,
                "symbol index belongs to another project"
            ),
            None => {
                tx.execute("INSERT INTO project(root) VALUES(?)", [root_bytes])?;
            }
        }
        tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS refreshed_paths(path BLOB PRIMARY KEY); DELETE FROM refreshed_paths;")?;
        let mut update = IndexUpdate::default();
        let limit = options.max_file_bytes.min(MAX_SOURCE_BYTES);
        let complete = scan.visit(|path, file| {
            let Some(grammar) = grammar(&path) else {
                return Ok(());
            };
            let path_bytes = path.as_os_str().as_encoded_bytes();
            let Ok(text) = crate::files::read_open_text(file, limit) else {
                update.removed += tx
                    .prepare_cached("DELETE FROM file WHERE path = ?")?
                    .execute([path_bytes])?;
                return Ok(());
            };
            tx.prepare_cached("INSERT INTO refreshed_paths(path) VALUES(?)")?
                .execute([path_bytes])?;
            // A matching digest leaves the row untouched. All per-file
            // changes, including related lookups, share this transaction.
            let digest = Sha256::digest(text.as_bytes());
            let changed = tx
                .prepare_cached(
                    "INSERT INTO file(path,digest) VALUES(?,?)
                 ON CONFLICT(path) DO UPDATE SET digest=excluded.digest
                 WHERE file.digest <> excluded.digest",
                )?
                .execute(params![path_bytes, digest.as_slice()])?;
            if changed != 0 {
                replace_symbols(&tx, grammar, &path, &text, cancel)?;
                update.indexed += 1;
            }
            Ok(())
        })?;
        if complete {
            update.removed += tx.execute(
                "DELETE FROM file WHERE path NOT IN (SELECT path FROM refreshed_paths)",
                [],
            )?;
        }
        crate::files::check_cancel(cancel)?;
        tx.commit()?;
        Ok(update)
    }

    pub(crate) fn php_paths(&self, key: &str, limit: usize) -> Result<Vec<PathBuf>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT path FROM php_lookup WHERE key=? ORDER BY path LIMIT ?")?;
        let rows = stmt.query_map(params![key, sql_limit(limit)], |row| {
            Ok(path_from_bytes(row.get(0)?))
        })?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    pub(crate) fn vue_importers(&self, target: &Path, limit: usize) -> Result<Vec<PathBuf>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT path FROM vue_import WHERE target=? ORDER BY path LIMIT ?")?;
        let rows = stmt.query_map(
            params![target.as_os_str().as_encoded_bytes(), sql_limit(limit)],
            |row| Ok(path_from_bytes(row.get(0)?)),
        )?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    // A vendor file can reference "prototype" thousands of times. Apply the
    // budget to distinct files, preferring ones that mention the receiver.
    // Quoted keys and imported mixins need not contain an indexed receiver.
    pub(crate) fn vue_paths(&self, name: &str, limit: usize) -> Result<Vec<PathBuf>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT DISTINCT path FROM symbol
             WHERE name IN ('prototype','mixin','globalProperties')
             ORDER BY path IN (SELECT path FROM symbol WHERE name = ?1) DESC, path LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![name, sql_limit(limit)], |row| {
            Ok(path_from_bytes(row.get(0)?))
        })?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    // Thrift references outside the declaring file have a module qualifier.
    // Deduplicate before applying the file budget, then verify the actual
    // include path in the caller's syntax tree.
    pub(crate) fn thrift_paths(
        &self,
        name: &str,
        owner: &Path,
        limit: usize,
    ) -> Result<Vec<PathBuf>> {
        let qualifier = owner
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.split('.').next());
        let mut stmt = self.db.prepare_cached(
            "SELECT DISTINCT path FROM symbol WHERE name=?1 AND kind=?2 AND
               (path=?3 OR path IN (SELECT path FROM symbol WHERE name=?4 AND kind=?2))
             ORDER BY path LIMIT ?5",
        )?;
        let rows = stmt.query_map(
            params![
                name,
                kind_value(SymbolKind::Reference),
                owner.as_os_str().as_encoded_bytes(),
                qualifier,
                sql_limit(limit)
            ],
            |row| Ok(path_from_bytes(row.get(0)?)),
        )?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    /// Searches the indexed symbol spelling exactly.
    pub fn find(&self, query: &str, kind: Option<SymbolKind>, limit: usize) -> Result<Vec<Symbol>> {
        self.query_symbols(
            "SELECT path,name,kind,line,column FROM symbol
             WHERE name = ?1 AND (?2 IS NULL OR kind = ?2)
             ORDER BY kind,path,line,column LIMIT ?3",
            params![query, kind.map(kind_value), sql_limit(limit)],
        )
    }

    /// Matches literal substrings, ranking prefixes first. ASCII matching is case-insensitive.
    pub fn search(
        &self,
        query: &str,
        kind: Option<SymbolKind>,
        limit: usize,
    ) -> Result<Vec<Symbol>> {
        let mut literal = String::with_capacity(query.len());
        for ch in query.chars() {
            if matches!(ch, '!' | '%' | '_') {
                literal.push('!');
            }
            literal.push(ch);
        }
        self.query_symbols(
            "SELECT path,name,kind,line,column FROM symbol
             WHERE name LIKE ?1 ESCAPE '!' AND (?2 IS NULL OR kind = ?2)
             ORDER BY name LIKE ?4 ESCAPE '!' DESC, kind, name, path, line, column LIMIT ?3",
            params![
                format!("%{literal}%"),
                kind.map(kind_value),
                sql_limit(limit),
                format!("{literal}%")
            ],
        )
    }

    fn query_symbols(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Symbol>> {
        let mut stmt = self.db.prepare_cached(sql)?;
        let rows = stmt.query_map(args, |row| {
            let path: Vec<u8> = row.get(0)?;
            let kind: i64 = row.get(2)?;
            Ok(Symbol {
                path: path_from_bytes(path),
                name: row.get(1)?,
                kind: if kind == 0 {
                    SymbolKind::Definition
                } else {
                    SymbolKind::Reference
                },
                line: row.get(3)?,
                column: row.get(4)?,
            })
        })?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }
}

fn replace_symbols(
    db: &Connection,
    grammar: &crate::grammars::Grammar,
    path: &Path,
    text: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    let bytes = path.as_os_str().as_encoded_bytes();
    db.prepare_cached("DELETE FROM symbol WHERE path=?")?
        .execute([bytes])?;
    let mut insert =
        db.prepare_cached("INSERT INTO symbol(path,name,kind,line,column) VALUES(?,?,?,?,?)")?;
    index_symbols(
        grammar,
        text,
        cancel,
        |root| {
            use crate::LanguageId;
            if grammar.id == LanguageId::Php {
                db.prepare_cached("DELETE FROM php_lookup WHERE path=?")?
                    .execute([bytes])?;
                let mut link = db.prepare_cached("INSERT INTO php_lookup(path,key) VALUES(?,?)")?;
                for key in crate::navigation::php::keys(root, text, cancel)? {
                    link.execute(params![bytes, key])?;
                }
            } else if grammar.id == LanguageId::Vue || grammar.id.compatible(LanguageId::JavaScript)
            {
                db.prepare_cached("DELETE FROM vue_import WHERE path=?")?
                    .execute([bytes])?;
                let mut link =
                    db.prepare_cached("INSERT OR IGNORE INTO vue_import(path,target) VALUES(?,?)")?;
                crate::vue::visit_imports(grammar.id, path, root, text, |target| {
                    link.execute(params![bytes, target.as_os_str().as_encoded_bytes()])?;
                    Ok(())
                })?;
            }
            Ok(())
        },
        |name, kind, point| {
            insert.execute(params![
                bytes,
                name,
                kind_value(kind),
                point.row + 1,
                point.column + 1
            ])?;
            Ok(())
        },
    )
}

fn sql_limit(limit: usize) -> i64 {
    limit.min(i64::MAX as usize) as i64
}

fn kind_value(kind: SymbolKind) -> i64 {
    match kind {
        SymbolKind::Definition => 0,
        SymbolKind::Reference => 1,
    }
}

fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        // Path bytes came from OsStr::as_encoded_bytes on this same platform.
        PathBuf::from(unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(bytes) })
    }
}
