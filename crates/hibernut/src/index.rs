//! Local index (SQLite): what sessions exist, which snapshots hold them,
//! where each chunk lives, and a full-text index for search. Everything in
//! here can be rebuilt from the encrypted store (`hibernut reindex`), except
//! token counts of sessions whose files are gone (`usage_events`). A damaged or
//! missing one is made again when it's opened, see `Engine::fill_new_index`.

use crate::agents::{AgentKind, Meta};
use crate::usage::{Event, RequestFilter, Scope, Sort};
use anyhow::Result;
use crate::han::{fold, fold_lower};
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The condition (on `usage_events u`) for requests in `span` (ms, end excluded)
/// that `scope` lets through, and its arguments.
fn usage_where((from, to): (i64, i64), scope: Scope) -> (String, Vec<rusqlite::types::Value>) {
    let mut cond = String::from("1");
    let mut args: Vec<rusqlite::types::Value> = vec![];
    let mut add = |sql: &str, arg: rusqlite::types::Value| {
        cond.push_str(sql);
        args.push(arg);
    };
    // Without a start, reading the table in its own order is many times
    // faster than going through the index on `ts`.
    if from > i64::MIN {
        add(" AND u.ts>=?", from.into());
    }
    if to < i64::MAX {
        add(" AND u.ts<?", to.into());
    }
    if let Some(a) = scope.agent {
        add(" AND u.agent=?", a.slug().to_string().into());
    }
    if let Some(s) = scope.session {
        add(" AND u.session=?", s.to_string().into());
    }
    if let Some(p) = scope.project {
        add(" AND u.session IN (SELECT key FROM sessions WHERE project=?)", p.to_string().into());
    }
    (cond, args)
}

pub struct Index {
    pub conn: Connection,
    /// The file it was opened from. None in memory.
    file: Option<FileId>,
    path: PathBuf,
    /// Something was deleted for good since the log was last cut.
    deleted: Cell<bool>,
    /// Only while it's being closed, so after `conn`.
    closing: Option<std::fs::File>,
}

/// The last one to close a database deletes the log, also by its name.
impl Drop for Index {
    fn drop(&mut self) {
        if self.file.is_some() {
            if self.deleted.get() {
                self.cut_log();
            }
            self.closing = gate(&self.path, false);
        }
    }
}

/// Which file is at a path, to tell when another one took its place. On Unix
/// without opening it: closing it again would drop the locks of `conn`.
#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(unix)]
fn file_id(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}
#[cfg(not(unix))]
type FileId = same_file::Handle;
#[cfg(not(unix))]
fn file_id(path: &Path) -> Option<FileId> {
    same_file::Handle::from_path(path).ok()
}

const BUSY: std::time::Duration = std::time::Duration::from_secs(30);

/// How large the log may get (bytes). SQLite starts it over by itself only when
/// nobody else happens to write: two that index at the same time never let it.
const LOG_LIMIT: u64 = 32 << 20;

/// In `kv` of an index that was just made: it doesn't know yet what is in the
/// local store.
const NEW: &str = "new";

/// In `kv`: sessions were removed, and `purge` is still to come.
const PURGE: &str = "purge";

/// Whether SQLite says that the file itself is broken. One that is locked,
/// can't be read or has no room to grow isn't.
pub fn is_damaged(e: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    e.chain().any(|c| matches!(c.downcast_ref(), Some(rusqlite::Error::SqliteFailure(f, _)) if matches!(f.code, DatabaseCorrupt | NotADatabase)))
}

/// Read all of an index to see whether it's whole. Takes a while with a large
/// one, so this is only for when SQLite has complained.
pub fn check(path: &Path) -> Result<bool> {
    let read = || -> Result<bool> { Ok(Index::open(path)?.conn.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0))? == "ok") };
    match read() {
        Err(e) if is_damaged(&e) => Ok(false),
        r => r,
    }
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut p = path.as_os_str().to_os_string();
    p.push(end);
    p.into()
}

/// Held while an index is opened or closed (shared) or moved (alone). SQLite finds the
/// log by its name: one that was moved between opening the database and its log
/// would write into the log of the next index. Where the disk can't lock files,
/// there's nothing to hold.
fn gate(path: &Path, alone: bool) -> Option<std::fs::File> {
    let f = crate::util::private_file().write(true).create(true).truncate(false).open(beside(path, "-open")).ok()?;
    if alone { f.lock() } else { f.lock_shared() }.ok()?;
    Some(f)
}

/// Where a damaged index is kept.
pub fn aside(path: &Path) -> PathBuf {
    beside(path, ".damaged")
}

/// Drop the copy of a damaged index.
pub fn drop_aside(path: &Path) -> std::io::Result<()> {
    for end in ["", "-wal", "-shm"] {
        match std::fs::remove_file(beside(&aside(path), end)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Move a damaged index out of the way, in the place of an earlier one.
/// Windows can't while another program has it open. Mostly that one has just
/// found the damage as well and is about to close it.
pub fn put_aside(path: &Path) -> std::io::Result<()> {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    let start = std::time::Instant::now();
    loop {
        match try_put_aside(path) {
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION)) && start.elapsed().as_secs() < 10 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            r => return r,
        }
    }
}

/// The log goes first: left behind, it would be taken for that of the next
/// index. All of it or nothing, as the others go on once the gate is open.
fn try_put_aside(path: &Path) -> std::io::Result<()> {
    let _gate = gate(path, true);
    drop_aside(path)?;
    let mut moved = vec![];
    for end in ["-shm", "-wal", ""] {
        let (from, to) = (beside(path, end), beside(&aside(path), end));
        match std::fs::rename(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(e) if end.is_empty() || e.kind() != std::io::ErrorKind::NotFound => {
                for (from, to) in moved {
                    let _ = std::fs::rename(to, from);
                }
                return Err(e);
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Original files are on this computer.
    Local,
    /// 收起: originals removed; a compressed copy is kept on this computer.
    Archived,
    /// 移走: originals removed; only the backup destinations have it.
    Moved,
    /// The tool deleted it, but our backup still has it.
    Gone,
    /// Lives on another computer; we have its backup.
    Remote,
}

impl State {
    pub fn as_str(&self) -> &'static str {
        match self {
            State::Local => "local",
            State::Archived => "archived",
            State::Moved => "moved",
            State::Gone => "gone",
            State::Remote => "remote",
        }
    }
    pub fn parse(s: &str) -> State {
        match s {
            "archived" => State::Archived,
            "moved" => State::Moved,
            "gone" => State::Gone,
            "remote" => State::Remote,
            _ => State::Local,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            State::Local => crate::i18n::s("在本机", "Here"),
            State::Archived => crate::i18n::s("已归档", "Archived"),
            State::Moved => crate::i18n::s("已移走", "Moved out"),
            State::Gone => crate::i18n::s("只在备份里", "In backup"),
            State::Remote => crate::i18n::s("在另一台", "Elsewhere"),
        }
    }
    pub fn is_put_away(&self) -> bool {
        !matches!(self, State::Local)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionRow {
    pub key: String,
    pub root: String,
    pub agent: AgentKind,
    pub session_id: String,
    pub device: String,
    pub state: State,
    pub meta: Meta,
    pub size: u64,
    pub mtime: i64,
    pub files: u32,
    pub fingerprint: String,
    pub snapshot: String,
    pub backed_up: i64,
    pub archived_at: i64,
    /// Just restored: automatic and batch archiving leave it alone until then
    /// (ms). The engine fills it in, see `Engine::mark_protected`.
    pub protected_until: Option<i64>,
}

impl SessionRow {
    /// For showing: masked once more, whatever got into the index.
    pub fn masked(mut self) -> SessionRow {
        let m = &mut self.meta;
        for t in [&mut m.title, &mut m.project, &mut m.first_user, &mut m.last_reply] {
            *t = crate::redact::for_output(t, true);
        }
        self
    }
}

/// The few columns of a session the overview needs.
pub struct SessionStat {
    pub key: String,
    pub agent: AgentKind,
    pub state: State,
    pub device: String,
    pub size: u64,
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotRow {
    pub id: String,
    pub device: String,
    pub root: String,
    pub agent: String,
    pub session_id: String,
    pub created: i64,
    pub size: u64,
    pub fingerprint: String,
    pub reason: String,
    pub pinned: bool,
    pub turns: u32,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Filter {
    pub agent: Option<AgentKind>,
    pub states: Vec<State>,
    pub device: Option<String>,
    pub account: Option<String>,
    pub query: Option<String>,
    /// Exactly this folder (`ProjectRow::project`).
    pub project: Option<String>,
    /// Only sessions not modified for at least this long (ms).
    pub idle_ms: Option<i64>,
    /// Only sessions modified at this time (ms) or later.
    pub since_ms: Option<i64>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub sort_size: bool,
}

/// A project sessions ran in.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectRow {
    /// Its folder, as sessions have it: what `Filter::project` takes.
    pub project: String,
    /// The folder's own name, for display.
    pub name: String,
    pub sessions: u64,
    pub last_active: i64,
}

/// Bump when what is searched is made or kept differently. An index of another
/// version loses it, and the next scan makes it again from the sessions.
const SCHEMA_VERSION: i64 = 4;
const DROP_SEARCH: &str = "
DROP TABLE IF EXISTS fts_places;
DROP TABLE IF EXISTS texts;
DROP TABLE IF EXISTS fts;
DROP TABLE IF EXISTS fts_keys;
DROP TABLE IF EXISTS memory_fts_terms;
DROP TABLE IF EXISTS memory_fts;
DROP TABLE IF EXISTS memory_sources;
DROP TABLE IF EXISTS memory_chunks;
DROP TABLE IF EXISTS memory_vectors;
";

/// Both full-text tables only have the words, not the text: it's in `texts` and
/// `memory_chunks` already. To take something out they have to be told again
/// what it was. The words stay in the file until `purge`, or if a text only changed
/// until SQLite merges its lists. With `secure-delete` they'd be gone at once, but
/// a long session would block all others for a minute.
///
/// `memory_*` are the passages and vectors of the search index (recall.rs), not
/// the AI tools' memory files. They keep this name, as does `memory/` in the
/// store: under a new one every session would have to be embedded again, and the
/// old packs would stay at the backup locations for good.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS chunks(hash TEXT PRIMARY KEY, pack TEXT NOT NULL, off INTEGER NOT NULL, len INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS chunks_pack ON chunks(pack);
CREATE TABLE IF NOT EXISTS packs(id TEXT PRIMARY KEY, bytes INTEGER NOT NULL, raw INTEGER NOT NULL, device TEXT NOT NULL, created INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS snapshots(
  id TEXT PRIMARY KEY, device TEXT NOT NULL, root TEXT NOT NULL, agent TEXT NOT NULL, session_id TEXT NOT NULL,
  created INTEGER NOT NULL, size INTEGER NOT NULL, fingerprint TEXT NOT NULL, reason TEXT NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 0, turns INTEGER NOT NULL DEFAULT 0, manifest TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS snapshots_session ON snapshots(root, session_id, created);
CREATE TABLE IF NOT EXISTS sessions(
  key TEXT PRIMARY KEY, root TEXT NOT NULL, agent TEXT NOT NULL, session_id TEXT NOT NULL,
  device TEXT NOT NULL, state TEXT NOT NULL,
  title TEXT, project TEXT, model TEXT, account TEXT, provider TEXT, origin TEXT, turns INTEGER,
  first_user TEXT, last_reply TEXT, started INTEGER,
  size INTEGER NOT NULL DEFAULT 0, mtime INTEGER NOT NULL DEFAULT 0, files INTEGER NOT NULL DEFAULT 0,
  fingerprint TEXT NOT NULL DEFAULT '', snapshot TEXT NOT NULL DEFAULT '', backed_up INTEGER NOT NULL DEFAULT 0,
  archived_at INTEGER NOT NULL DEFAULT 0, meta_fp TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS sessions_sid ON sessions(session_id);
CREATE TABLE IF NOT EXISTS texts(id INTEGER PRIMARY KEY AUTOINCREMENT, key TEXT NOT NULL, piece INTEGER NOT NULL, title TEXT NOT NULL, body BLOB NOT NULL, UNIQUE(key, piece));
CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(title, body, tokenize='trigram', content='', columnsize=0);
CREATE VIRTUAL TABLE IF NOT EXISTS fts_places USING fts5vocab(fts, instance);
CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY, name TEXT NOT NULL, os TEXT NOT NULL, updated INTEGER NOT NULL, sessions INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS requests(id TEXT PRIMARY KEY, kind TEXT NOT NULL, payload TEXT NOT NULL, summary TEXT NOT NULL,
  created INTEGER NOT NULL, status TEXT NOT NULL, result TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS usage_events(
  id BLOB PRIMARY KEY, agent TEXT NOT NULL, session TEXT NOT NULL, ts INTEGER NOT NULL, model TEXT NOT NULL,
  input INTEGER NOT NULL, cache_read INTEGER NOT NULL, cache_write INTEGER NOT NULL, cache_write_1h INTEGER NOT NULL,
  output INTEGER NOT NULL, reasoning INTEGER NOT NULL, fast INTEGER NOT NULL,
  effort TEXT NOT NULL, kind TEXT NOT NULL, request TEXT NOT NULL, ms INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS usage_events_ts ON usage_events(ts);
CREATE INDEX IF NOT EXISTS usage_events_session ON usage_events(session);
CREATE TABLE IF NOT EXISTS usage_files(root TEXT NOT NULL, rel TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
  PRIMARY KEY(root, rel)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kv(k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS deleted(id TEXT PRIMARY KEY, record TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS memory_sources(
  key TEXT PRIMARY KEY, title TEXT NOT NULL,
  fingerprint TEXT NOT NULL, snapshot TEXT NOT NULL DEFAULT '', model_id TEXT NOT NULL DEFAULT '',
  chunk_count INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL, unreadable INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS memory_chunks(
  id INTEGER PRIMARY KEY AUTOINCREMENT, key TEXT NOT NULL, chunk_idx INTEGER NOT NULL, ts INTEGER NOT NULL,
  turn_start INTEGER NOT NULL, turn_end INTEGER NOT NULL, msg_start INTEGER NOT NULL, msg_end INTEGER NOT NULL,
  body TEXT NOT NULL, segs TEXT NOT NULL, UNIQUE(key, chunk_idx));
CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(title, tokens, tokenize='unicode61 tokenchars ''_-:.+#''', content='');
CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts_terms USING fts5vocab(memory_fts, row);
CREATE TABLE IF NOT EXISTS memory_vectors(
  chunk_id INTEGER PRIMARY KEY, model_id TEXT NOT NULL, dims INTEGER NOT NULL,
  scale REAL NOT NULL, vec BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS memory_vectors_model ON memory_vectors(model_id);
"#;

const SESSION_COLS: &str = "key, root, agent, session_id, device, state, title, project, model, account, provider, origin, turns, first_user, last_reply, started, size, mtime, files, fingerprint, snapshot, backed_up, archived_at";

fn row_to_session(r: &rusqlite::Row) -> rusqlite::Result<SessionRow> {
    let agent: String = r.get(2)?;
    Ok(SessionRow {
        key: r.get(0)?,
        root: r.get(1)?,
        agent: AgentKind::parse(&agent).unwrap_or(AgentKind::Claude),
        session_id: r.get(3)?,
        device: r.get(4)?,
        state: State::parse(&r.get::<_, String>(5)?),
        meta: Meta {
            title: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            project: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
            model: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
            account: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
            provider: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
            origin: r.get::<_, Option<String>>(11)?.unwrap_or_default(),
            turns: r.get::<_, Option<i64>>(12)?.unwrap_or(0) as u32,
            first_user: r.get::<_, Option<String>>(13)?.unwrap_or_default(),
            last_reply: r.get::<_, Option<String>>(14)?.unwrap_or_default(),
            started: r.get::<_, Option<i64>>(15)?.unwrap_or(0),
            title_derived: false,
        },
        size: r.get::<_, i64>(16)? as u64,
        mtime: r.get(17)?,
        files: r.get::<_, i64>(18)? as u32,
        fingerprint: r.get(19)?,
        snapshot: r.get(20)?,
        backed_up: r.get(21)?,
        archived_at: r.get(22)?,
        protected_until: None,
    })
}

pub fn session_key(root: &str, id: &str) -> String {
    format!("{root}:{id}")
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        if let Some(p) = path.parent() {
            crate::util::private_dir(p)?;
        }
        // Until it has its log open, which `set_up` sees to.
        let mut _gate = gate(path, false);
        // SQLite doesn't wait for others that also turn on the log of a new one.
        if std::fs::metadata(path).map_or(true, |m| m.len() == 0) {
            drop(_gate);
            _gate = gate(path, true);
        }
        // Made here, as SQLite would let everyone read it. Its -wal and -shm
        // take the mode of the database. Never opened if it's there: closing it
        // again would drop the locks other connections of this process have.
        match crate::util::private_file().write(true).create_new(true).open(path) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        // Before it's opened: if another one comes in between, this one counts
        // as replaced, and not the other way round.
        let file = file_id(path);
        let conn = Connection::open(path)?;
        conn.busy_timeout(BUSY)?;
        // Later it would take the write lock, and change nothing.
        if std::fs::metadata(path).is_ok_and(|m| m.len() == 0) {
            conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL")?;
        }
        // What is deleted is overwritten.
        conn.execute_batch(&format!("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON; PRAGMA journal_size_limit={LOG_LIMIT};"))?;
        Index::set_up(conn, file, path)
    }

    /// Copy the log into the database and start a new one, unless others are in
    /// the way for longer than a moment.
    fn cut_log(&self) {
        let _ = self.conn.busy_timeout(std::time::Duration::from_millis(if self.deleted.get() { 2000 } else { 100 }));
        if self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0)).is_ok_and(|busy| busy == 0) {
            self.deleted.set(false);
        }
        let _ = self.conn.busy_timeout(BUSY);
    }

    /// After a lot was written or deleted: give pages that are left over back to
    /// the system. A few are used again soon.
    pub fn tidy(&self) -> Result<()> {
        let n = |sql: &str| self.conn.query_row(sql, [], |r| r.get::<_, i64>(0));
        if !self.conn.is_autocommit() || n("PRAGMA freelist_count")? <= (n("PRAGMA page_count")? / 5).max(2000) {
            return Ok(());
        }
        // In steps, so that nobody waits long.
        for _ in 0..n("PRAGMA freelist_count")? / 5000 + 1 {
            let tx = self.begin()?;
            {
                // It stops at a row for each page.
                let mut st = tx.prepare("PRAGMA incremental_vacuum(5000)")?;
                let mut pages = st.query([])?;
                while pages.next()?.is_some() {}
            }
            tx.commit()?;
        }
        Ok(())
    }

    /// How much room the index takes on the disk.
    pub fn disk_bytes(&self) -> u64 {
        ["", "-wal"].iter().filter_map(|end| std::fs::metadata(beside(&self.path, end)).ok()).map(|m| m.len()).sum()
    }

    /// Whether this is still the index at `path`. Another process may have put
    /// it aside as damaged, or someone deleted it.
    pub fn is_current(&self, path: &Path) -> bool {
        self.file.is_some() && self.file == file_id(path)
    }

    /// Whether it was just made and what is in the local store is still missing.
    pub fn is_new(&self) -> Result<bool> {
        Ok(self.kv_get(NEW)?.is_some())
    }
    pub fn not_new(&self) -> Result<()> {
        self.kv_remove(NEW)
    }

    /// From now on, wait until what is written is on the disk itself. Otherwise
    /// a power cut may take back the last of it.
    pub fn durable(&self, on: bool) -> Result<()> {
        Ok(self.conn.execute_batch(if on { "PRAGMA synchronous=FULL;" } else { "PRAGMA synchronous=NORMAL;" })?)
    }

    pub fn open_memory() -> Result<Index> {
        Index::set_up(Connection::open_in_memory()?, None, Path::new(""))
    }

    fn set_up(conn: Connection, file: Option<FileId>, path: &Path) -> Result<Index> {
        // Without its file until it's done: `open` may hold the gate alone, and
        // closing it again would wait for that.
        let mut index = Index { conn, file: None, path: path.to_path_buf(), deleted: Cell::new(false), closing: None };
        index.conn.create_scalar_function("fold", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |c| {
            Ok(c.get_raw(0).as_str_or_null()?.map(|t| fold(t).into_owned()))
        })?;
        let number = |pragma: &str| index.conn.query_row(&format!("PRAGMA {pragma}"), [], |r| r.get::<_, i64>(0));
        let version = || number("user_version");
        if version()? == SCHEMA_VERSION {
            index.shrink(number("auto_vacuum")?);
            index.file = file;
            return Ok(index);
        }
        // All of the old search tables is about to go, with every page they had.
        index.conn.execute_batch("PRAGMA secure_delete=OFF")?;
        let tx = index.begin()?;
        // Another process may have just done it.
        let had = version()?;
        if had != SCHEMA_VERSION {
            tx.execute_batch(DROP_SEARCH)?;
            tx.execute_batch(SCHEMA)?;
            tx.execute_batch(&format!("UPDATE sessions SET meta_fp=''; DELETE FROM kv WHERE k LIKE 'mem-imported:%'; PRAGMA user_version={SCHEMA_VERSION};"))?;
            if had == 0 {
                index.kv_set(NEW, "1")?;
            }
        }
        tx.commit()?;
        index.conn.execute_batch("PRAGMA secure_delete=ON")?;
        index.shrink(number("auto_vacuum")?);
        index.file = file;
        Ok(index)
    }

    /// One from before free pages were given back: write it anew without them.
    /// If someone is in the way, the next one to open it does.
    fn shrink(&self, auto_vacuum: i64) {
        if auto_vacuum == 0 && self.conn.path().is_some_and(|p| !p.is_empty()) {
            let _ = self.conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM;");
            self.cut_log();
        }
    }

    // ---------- kv ----------
    pub fn kv_get(&self, k: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT v FROM kv WHERE k=?", [k], |r| r.get(0)).optional()?)
    }
    pub fn kv_set(&self, k: &str, v: &str) -> Result<()> {
        self.conn.execute("INSERT INTO kv(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v", [k, v])?;
        Ok(())
    }

    pub fn kv_remove(&self, k: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE k=?", [k])?;
        Ok(())
    }
    /// Entries whose key starts with `prefix`.
    pub fn kv_with(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare_cached("SELECT k, v FROM kv WHERE substr(k, 1, length(?1))=?1")?;
        let rows = st.query_map([prefix], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---------- deleted snapshots and packs ----------
    /// Note what a deletion record (`deleted/…` in the store) lists.
    pub fn add_deleted(&self, record: &str, ids: &[String]) -> Result<()> {
        let tx = self.begin()?;
        {
            let mut st = tx.prepare("INSERT OR IGNORE INTO deleted(id, record) VALUES(?,?)")?;
            // The record itself too, so it's read only once.
            st.execute([record, record])?;
            for id in ids {
                st.execute([id.as_str(), record])?;
            }
        }
        Ok(tx.commit()?)
    }
    /// Whether a snapshot or pack was deleted (or a record is known already).
    pub fn is_deleted(&self, id: &str) -> Result<bool> {
        Ok(self.conn.prepare_cached("SELECT 1 FROM deleted WHERE id=?")?.query_row([id], |_| Ok(())).optional()?.is_some())
    }
    pub fn deleted_ids(&self) -> Result<std::collections::HashSet<String>> {
        let mut st = self.conn.prepare("SELECT id FROM deleted")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn deleted_snapshots_here(&self) -> Result<Vec<SnapshotRow>> {
        self.snap_rows(
            "SELECT id, device, root, agent, session_id, created, size, fingerprint, reason, pinned, turns FROM snapshots WHERE id IN (SELECT id FROM deleted)",
            &[],
        )
    }
    pub fn deleted_packs_here(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT id FROM packs WHERE id IN (SELECT id FROM deleted) ORDER BY id")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---------- chunks & packs ----------
    /// Whether a chunk is backed up, in a pack that isn't about to go.
    pub fn has_chunk(&self, hash: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM chunks WHERE hash=? AND NOT EXISTS(SELECT 1 FROM deleted WHERE id=chunks.pack)")?
            .query_row([hash], |_| Ok(()))
            .optional()?
            .is_some())
    }
    pub fn chunk(&self, hash: &str) -> Result<Option<(String, u64, u64)>> {
        Ok(self
            .conn
            .prepare_cached("SELECT pack, off, len FROM chunks WHERE hash=?")?
            .query_row([hash], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64))
            })
            .optional()?)
    }
    pub fn add_pack(&self, id: &str, bytes: u64, raw: u64, device: &str, entries: &[(String, u64, u64)]) -> Result<()> {
        let tx = self.begin()?;
        tx.execute(
            "INSERT OR REPLACE INTO packs(id, bytes, raw, device, created) VALUES(?,?,?,?,?)",
            params![id, bytes as i64, raw as i64, device, crate::util::now_ms()],
        )?;
        {
            // A chunk stays where it was first found, unless that pack is going.
            let mut st = tx.prepare(
                "INSERT INTO chunks(hash, pack, off, len) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(hash) DO UPDATE SET pack=excluded.pack, off=excluded.off, len=excluded.len
                 WHERE EXISTS(SELECT 1 FROM deleted WHERE id=chunks.pack) AND NOT EXISTS(SELECT 1 FROM deleted WHERE id=excluded.pack)",
            )?;
            for (h, off, len) in entries {
                st.execute(params![h, id, *off as i64, *len as i64])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
    /// Note where a chunk is, if that isn't known.
    pub fn add_chunk(&self, hash: &str, pack: &str, off: u64, len: u64) -> Result<()> {
        self.conn.prepare_cached("INSERT OR IGNORE INTO chunks(hash, pack, off, len) VALUES(?,?,?,?)")?.execute(params![hash, pack, off as i64, len as i64])?;
        Ok(())
    }
    /// Use the copy of a chunk in this pack from now on.
    pub fn move_chunk(&self, hash: &str, pack: &str, off: u64, len: u64) -> Result<()> {
        self.conn.prepare_cached("INSERT OR REPLACE INTO chunks(hash, pack, off, len) VALUES(?,?,?,?)")?.execute(params![hash, pack, off as i64, len as i64])?;
        Ok(())
    }
    pub fn has_pack(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row("SELECT 1 FROM packs WHERE id=?", [id], |_| Ok(())).optional()?.is_some())
    }
    pub fn packs(&self) -> Result<Vec<(String, u64, u64, String)>> {
        let mut st = self.conn.prepare("SELECT id, bytes, raw, device FROM packs")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    /// Packs made elsewhere (their stored size isn't known) and found since `t`.
    pub fn packs_found_since(&self, t: i64) -> Result<std::collections::HashSet<String>> {
        let mut st = self.conn.prepare("SELECT id FROM packs WHERE bytes=0 AND created>=?")?;
        let rows = st.query_map([t], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn remove_pack(&self, id: &str) -> Result<()> {
        self.atomically(|| {
            self.conn.execute("DELETE FROM chunks WHERE pack=?", [id])?;
            self.conn.execute("DELETE FROM packs WHERE id=?", [id])?;
            Ok(())
        })
    }
    pub fn chunks_in_pack(&self, id: &str) -> Result<Vec<(String, u64, u64)>> {
        let mut st = self.conn.prepare("SELECT hash, off, len FROM chunks WHERE pack=?")?;
        let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    /// (stored bytes, raw bytes) over all packs.
    pub fn store_totals(&self) -> Result<(u64, u64)> {
        Ok(self.conn.query_row("SELECT COALESCE(SUM(bytes),0), COALESCE(SUM(raw),0) FROM packs", [], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
        })?)
    }

    // ---------- snapshots ----------
    pub fn add_snapshot(&self, s: &SnapshotRow, manifest_json: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO snapshots(id, device, root, agent, session_id, created, size, fingerprint, reason, pinned, turns, manifest)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                s.id, s.device, s.root, s.agent, s.session_id, s.created, s.size as i64, s.fingerprint, s.reason,
                s.pinned as i64, s.turns as i64, manifest_json
            ],
        )?;
        Ok(())
    }
    pub fn set_snapshot_fingerprint(&self, id: &str, fp: &str) -> Result<()> {
        self.conn.execute("UPDATE snapshots SET fingerprint=? WHERE id=?", [fp, id])?;
        Ok(())
    }
    pub fn has_snapshot(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row("SELECT 1 FROM snapshots WHERE id=?", [id], |_| Ok(())).optional()?.is_some())
    }
    pub fn snapshot_manifest(&self, id: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT manifest FROM snapshots WHERE id=?", [id], |r| r.get(0)).optional()?)
    }
    fn snap_rows(&self, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Result<Vec<SnapshotRow>> {
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map(p, |r| {
            Ok(SnapshotRow {
                id: r.get(0)?,
                device: r.get(1)?,
                root: r.get(2)?,
                agent: r.get(3)?,
                session_id: r.get(4)?,
                created: r.get(5)?,
                size: r.get::<_, i64>(6)? as u64,
                fingerprint: r.get(7)?,
                reason: r.get(8)?,
                pinned: r.get::<_, i64>(9)? != 0,
                turns: r.get::<_, i64>(10)? as u32,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn snapshots_of(&self, root: &str, session_id: &str) -> Result<Vec<SnapshotRow>> {
        self.snap_rows(
            "SELECT id, device, root, agent, session_id, created, size, fingerprint, reason, pinned, turns FROM snapshots WHERE root=? AND session_id=? ORDER BY created DESC, pinned DESC, id DESC",
            &[&root, &session_id],
        )
    }
    /// `snapshots_of` for people: a version and its copies (protected when
    /// hibernating, or made by another computer) are one, `me`'s if there is.
    pub fn versions_of(&self, root: &str, session_id: &str, me: &str) -> Result<Vec<SnapshotRow>> {
        let all = self.snapshots_of(root, session_id)?;
        let rank = |s: &SnapshotRow| (s.device == me, s.pinned, s.id.clone());
        let copied = |s: &SnapshotRow| all.iter().any(|c| c.created == s.created && rank(c) > rank(s));
        Ok(all.iter().filter(|s| !copied(s)).cloned().collect())
    }
    pub fn all_snapshots(&self) -> Result<Vec<SnapshotRow>> {
        self.snap_rows(
            "SELECT id, device, root, agent, session_id, created, size, fingerprint, reason, pinned, turns FROM snapshots ORDER BY created DESC",
            &[],
        )
    }
    pub fn latest_snapshot(&self, root: &str, session_id: &str) -> Result<Option<SnapshotRow>> {
        Ok(self.snapshots_of(root, session_id)?.into_iter().next())
    }
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        // Also in the record: `verify` may have to write that again.
        self.conn.execute(
            "UPDATE snapshots SET pinned=?1, manifest=json_set(manifest, '$.pinned', json(?2)) WHERE id=?3",
            params![pinned as i64, if pinned { "true" } else { "false" }, id],
        )?;
        Ok(())
    }
    pub fn remove_snapshot(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM snapshots WHERE id=?", [id])?;
        Ok(())
    }
    pub fn all_manifests(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT manifest FROM snapshots")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---------- sessions ----------
    pub fn session(&self, key: &str) -> Result<Option<SessionRow>> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {SESSION_COLS} FROM sessions WHERE key=?"), [key], row_to_session)
            .optional()?)
    }

    /// Find sessions whose id starts with `prefix` (or whose key equals it).
    pub fn find_sessions(&self, prefix: &str) -> Result<Vec<SessionRow>> {
        let start = prefix.replace('%', "");
        if start.is_empty() {
            return Ok(vec![]); // an unset variable in a script must not mean "whichever there is"
        }
        let like = format!("{}%", start.replace('_', "\\_"));
        let mut st = self.conn.prepare(&format!(
            "SELECT {SESSION_COLS} FROM sessions WHERE key=?1 OR session_id LIKE ?2 ESCAPE '\\' ORDER BY mtime DESC LIMIT 20"
        ))?;
        let rows = st.query_map(params![prefix, like], row_to_session)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn session_meta_fp(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT meta_fp FROM sessions WHERE key=?", [key], |r| r.get(0)).optional()?)
    }

    /// The sessions here whose text has been read, and what their files were like then.
    pub fn local_fingerprints(&self, device: &str) -> Result<HashMap<String, (String, String)>> {
        let mut st = self.conn.prepare("SELECT key, fingerprint, meta_fp FROM sessions WHERE state='local' AND device=? AND meta_fp<>''")?;
        let rows = st.query_map([device], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_local(
        &self,
        root: &str,
        agent: AgentKind,
        id: &str,
        device: &str,
        meta: Option<&Meta>,
        size: u64,
        mtime: i64,
        files: u32,
        fingerprint: &str,
    ) -> Result<()> {
        let key = session_key(root, id);
        self.conn.execute(
            "INSERT INTO sessions(key, root, agent, session_id, device, state, size, mtime, files, fingerprint)
             VALUES(?1,?2,?3,?4,?5,'local',?6,?7,?8,?9)
             ON CONFLICT(key) DO UPDATE SET state='local', device=?5, size=?6, mtime=?7, files=?8, fingerprint=?9, archived_at=0",
            params![key, root, agent.slug(), id, device, size as i64, mtime, files as i64, fingerprint],
        )?;
        if let Some(m) = meta {
            self.set_meta(&key, m, Some(fingerprint))?;
        }
        Ok(())
    }

    /// Secrets are masked on the way in, here and in `set_text`, whoever calls.
    pub fn set_meta(&self, key: &str, m: &Meta, meta_fp: Option<&str>) -> Result<()> {
        let clean = crate::redact::sanitize_indexed;
        self.conn.execute(
            "UPDATE sessions SET title=?2, project=?3, model=?4, account=?5, provider=?6, origin=?7, turns=?8,
             first_user=?9, last_reply=?10, started=?11, meta_fp=COALESCE(?12, meta_fp) WHERE key=?1",
            params![
                key, clean(&m.title), clean(&m.project), m.model, m.account, m.provider, m.origin, m.turns as i64, clean(&m.first_user), clean(&m.last_reply),
                m.started, meta_fp
            ],
        )?;
        Ok(())
    }

    /// Insert a session known only from a backup (another device, or archived/gone here).
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_from_snapshot(
        &self,
        root: &str,
        agent: &str,
        id: &str,
        device: &str,
        state: State,
        meta: &Meta,
        size: u64,
        mtime: i64,
        files: u32,
        fingerprint: &str,
        snapshot: &str,
        created: i64,
    ) -> Result<()> {
        let key = session_key(root, id);
        self.conn.execute(
            "INSERT INTO sessions(key, root, agent, session_id, device, state, size, mtime, files, fingerprint, snapshot, backed_up)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
             ON CONFLICT(key) DO UPDATE SET state=?6, device=?5, size=?7, mtime=?8, files=?9, fingerprint=?10, snapshot=?11, backed_up=?12",
            params![key, root, agent, id, device, state.as_str(), size as i64, mtime, files as i64, fingerprint, snapshot, created],
        )?;
        self.set_meta(&key, meta, None)
    }

    pub fn set_state(&self, key: &str, state: State) -> Result<()> {
        let archived_at = if matches!(state, State::Archived | State::Moved) { crate::util::now_ms() } else { 0 };
        self.conn.execute(
            "UPDATE sessions SET state=?2, archived_at=CASE WHEN ?2 IN ('archived','moved') THEN ?3 WHEN ?2='local' THEN 0 ELSE archived_at END WHERE key=?1",
            params![key, state.as_str(), archived_at],
        )?;
        Ok(())
    }

    pub fn set_archived_at(&self, key: &str, at: i64) -> Result<()> {
        self.conn.execute("UPDATE sessions SET archived_at=?2 WHERE key=?1", params![key, at])?;
        Ok(())
    }

    /// `set_state`, only if it is still in `from`. Says whether it was.
    pub fn change_state(&self, key: &str, from: State, to: State) -> Result<bool> {
        let tx = self.begin()?;
        let ok = self.session_state(key)? == Some(from);
        if ok {
            self.set_state(key, to)?;
        }
        tx.commit()?;
        Ok(ok)
    }

    pub fn set_backed_up(&self, key: &str, snapshot: &str, at: i64) -> Result<()> {
        self.conn.execute("UPDATE sessions SET snapshot=?2, backed_up=?3 WHERE key=?1", params![key, snapshot, at])?;
        Ok(())
    }

    pub fn local_keys(&self, device: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT key FROM sessions WHERE state='local' AND device=?")?;
        let rows = st.query_map([device], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Drop other computers' sessions that have no version left.
    pub fn forget_empty_sessions(&self, me: &str) -> Result<()> {
        let mut st = self.conn.prepare(
            "SELECT key FROM sessions s WHERE state='remote' AND device<>?
             AND NOT EXISTS(SELECT 1 FROM snapshots n WHERE n.root=s.root AND n.session_id=s.session_id)",
        )?;
        for key in st.query_map([me], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()? {
            self.remove_session(&key)?;
        }
        Ok(())
    }

    pub fn remove_session(&self, key: &str) -> Result<()> {
        self.atomically(|| {
            self.conn.execute("DELETE FROM sessions WHERE key=?", [key])?;
            self.delete_text(key)?;
            crate::recall::delete_session_passages(self, key)?;
            self.kv_set(PURGE, "1")
        })?;
        // The log still has it.
        self.deleted.set(true);
        Ok(())
    }

    /// After sessions were removed: write the full-text tables anew without
    /// their words, all at once. Takes about a second for 300 MB.
    pub fn purge(&self) -> Result<()> {
        if self.kv_get(PURGE)?.is_none() {
            return Ok(());
        }
        self.atomically(|| {
            self.conn.execute_batch("INSERT INTO fts(fts) VALUES('optimize'); INSERT INTO memory_fts(memory_fts) VALUES('optimize');")?;
            self.kv_remove(PURGE)
        })?;
        self.deleted.set(true);
        Ok(())
    }

    /// Just what the overview counts, for every session (no text columns).
    pub fn session_stats(&self) -> Result<Vec<SessionStat>> {
        let mut st = self.conn.prepare_cached("SELECT agent, state, device, size, mtime, key FROM sessions")?;
        let rows = st.query_map([], |r| {
            Ok(SessionStat {
                agent: AgentKind::parse(&r.get::<_, String>(0)?).unwrap_or(AgentKind::Claude),
                state: State::parse(&r.get::<_, String>(1)?),
                device: r.get(2)?,
                size: r.get::<_, i64>(3)? as u64,
                mtime: r.get(4)?,
                key: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn list_sessions(&self, f: &Filter) -> Result<(Vec<SessionRow>, usize)> {
        let mut wh: Vec<String> = vec!["1=1".into()];
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![];
        if let Some(a) = f.agent {
            wh.push("agent=?".into());
            args.push(Box::new(a.slug().to_string()));
        }
        if !f.states.is_empty() {
            let q: Vec<&str> = f.states.iter().map(|_| "?").collect();
            wh.push(format!("state IN ({})", q.join(",")));
            for s in &f.states {
                args.push(Box::new(s.as_str().to_string()));
            }
        }
        if let Some(d) = &f.device {
            wh.push("device=?".into());
            args.push(Box::new(d.clone()));
        }
        if let Some(a) = &f.account {
            wh.push("(account=? OR provider=?)".into());
            args.push(Box::new(a.clone()));
            args.push(Box::new(a.clone()));
        }
        if let Some(p) = &f.project {
            wh.push("project=?".into());
            args.push(Box::new(p.clone()));
        }
        if let Some(ms) = f.idle_ms {
            wh.push("mtime < ?".into());
            args.push(Box::new(crate::util::now_ms() - ms));
        }
        if let Some(t) = f.since_ms {
            wh.push("mtime >= ?".into());
            args.push(Box::new(t));
        }
        if let Some(q) = f.query.as_ref().filter(|q| !q.trim().is_empty()) {
            // Every word has to be somewhere in the session, not all in one place.
            for w in search_words(q) {
                // Only signs that nobody can see, or type: no session has them.
                if w.is_empty() {
                    wh.push("0".into());
                    continue;
                }
                let w = fold(&w);
                let literal = w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
                let like = format!("%{literal}%");
                // The index has every three characters in a row. Of a shorter word it
                // knows what comes after it, too.
                let text = if w.chars().count() >= 3 {
                    args.push(Box::new(fts_phrase(&w)));
                    "SELECT rowid FROM fts WHERE fts MATCH ?"
                } else {
                    let w = w.to_lowercase();
                    args.push(Box::new(format!("{w}\u{10FFFF}")));
                    args.push(Box::new(w));
                    "SELECT doc FROM fts_places WHERE term<? AND term>=?"
                };
                wh.push(format!(
                    r"(key IN (SELECT key FROM texts WHERE id IN ({text})) OR fold(title) LIKE ? ESCAPE '\' OR fold(project) LIKE ? ESCAPE '\' OR session_id LIKE ? ESCAPE '\')"
                ));
                args.push(Box::new(like.clone()));
                args.push(Box::new(like));
                args.push(Box::new(format!("{literal}%")));
            }
        }
        let where_sql = wh.join(" AND ");
        let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let order = if f.sort_size { "size DESC" } else { "mtime DESC" };
        let limit = f.limit.map(|l| format!(" LIMIT {} OFFSET {}", l, f.offset)).unwrap_or_default();
        // The total rides along with each row, so a search's FTS match runs once, not twice.
        let mut st = self
            .conn
            .prepare(&format!("SELECT {SESSION_COLS}, COUNT(*) OVER() FROM sessions WHERE {where_sql} ORDER BY {order}{limit}"))?;
        let mut total: i64 = 0;
        let rows: Vec<SessionRow> = st
            .query_map(params.as_slice(), |r| {
                total = r.get(23)?;
                row_to_session(r)
            })?
            .collect::<Result<_, _>>()?;
        // A page past the end, or of no rows, has none to carry the total.
        if rows.is_empty() && (f.offset > 0 || f.limit == Some(0)) {
            total = self.conn.query_row(&format!("SELECT COUNT(*) FROM sessions WHERE {where_sql}"), params.as_slice(), |r| r.get(0))?;
        }
        Ok((rows, total as usize))
    }

    /// Every project there are sessions of, the latest used first.
    pub fn projects(&self) -> Result<Vec<ProjectRow>> {
        let mut st = self.conn.prepare("SELECT project, COUNT(*), MAX(mtime) FROM sessions WHERE project<>'' GROUP BY project ORDER BY MAX(mtime) DESC, project")?;
        let rows = st.query_map([], |r| {
            let project: String = r.get(0)?;
            let name = Meta { project: project.clone(), ..Default::default() }.project_name();
            Ok(ProjectRow { name, project, sessions: r.get::<_, i64>(1)? as u64, last_active: r.get(2)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Run `f` as one unit, also when another process writes at the same time: it
    /// has the write lock before anything is read. Inside a transaction it's a part of that.
    pub fn atomically<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.conn.is_autocommit() {
            let tx = self.begin()?;
            let r = f()?;
            tx.commit()?;
            return Ok(r);
        }
        self.conn.execute_batch("SAVEPOINT part")?;
        let r = f();
        self.conn.execute_batch(if r.is_ok() { "RELEASE part" } else { "ROLLBACK TO part; RELEASE part" })?;
        r
    }

    /// A session's title and text as they are kept: rows and pieces.
    fn text(&self, key: &str) -> Result<(Vec<i64>, String, Vec<String>)> {
        let mut st = self.conn.prepare_cached("SELECT id, title, body FROM texts WHERE key=? ORDER BY piece")?;
        let mut rows = st.query([key])?;
        let (mut ids, mut titles, mut pieces) = (vec![], String::new(), vec![]);
        while let Some(r) = rows.next()? {
            ids.push(r.get(0)?);
            titles.push_str(r.get_ref(1)?.as_str()?);
            pieces.push(unpack(r.get_ref(2)?.as_blob()?)?);
        }
        Ok((ids, titles, pieces))
    }

    fn delete_text(&self, key: &str) -> Result<()> {
        let (ids, title, was) = self.text(key)?;
        for (id, words) in ids.iter().zip(searched(&title, &was)) {
            self.forget_words(*id, &words)?;
        }
        self.conn.prepare_cached("DELETE FROM texts WHERE key=?")?.execute([key])?;
        Ok(())
    }

    fn forget_words(&self, id: i64, (title, body): &(String, String)) -> Result<()> {
        self.conn.prepare_cached("INSERT INTO fts(fts, rowid, title, body) VALUES('delete',?,?,?)")?.execute(params![id, title, body])?;
        Ok(())
    }

    /// Only pieces that are different are written.
    pub fn set_text(&self, key: &str, title: &str, body: &str) -> Result<()> {
        let (title, body) = (crate::redact::sanitize_indexed(title), crate::redact::sanitize_indexed(body));
        let now: Vec<String> = pieces(&body).map(str::to_string).collect();
        self.atomically(|| {
            let (ids, old_title, was) = self.text(key)?;
            let (old_words, new_words) = (searched(&old_title, &was), searched(&title, &now));
            for i in 0..was.len().max(now.len()) {
                if old_words.get(i) == new_words.get(i) && was.get(i) == now.get(i) && (i > 0 || old_title == title) {
                    continue;
                }
                if let Some(words) = old_words.get(i) {
                    self.forget_words(ids[i], words)?;
                    self.conn.prepare_cached("DELETE FROM texts WHERE id=?")?.execute([ids[i]])?;
                }
                if let Some((title_words, words)) = new_words.get(i) {
                    self.conn
                        .prepare_cached("INSERT INTO texts(key, piece, title, body) VALUES(?,?,?,?)")?
                        .execute(params![key, i as i64, if i == 0 { &title } else { "" }, pack(&now[i])?])?;
                    self.conn.prepare_cached("INSERT INTO fts(rowid, title, body) VALUES(?,?,?)")?.execute(params![self.conn.last_insert_rowid(), title_words, words])?;
                }
            }
            Ok(())
        })
    }

    pub fn has_text(&self, key: &str) -> Result<bool> {
        Ok(self.conn.prepare_cached("SELECT 1 FROM texts WHERE key=?")?.exists([key])?)
    }

    /// A short snippet around the query as a whole, or else its first word there is.
    pub fn snippet(&self, key: &str, q: &str) -> Result<String> {
        let words: Vec<String> = std::iter::once(q.trim()).chain(search_words(q).iter().map(String::as_str)).map(fold_lower).collect();
        let mut st = self.conn.prepare_cached("SELECT body FROM texts WHERE key=?1 AND piece BETWEEN ?2 AND ?3 ORDER BY piece")?;
        // Which of them comes first, and in which piece.
        let mut best: Option<(usize, i64)> = None;
        let mut rows = st.query(params![key, 0, i64::MAX])?;
        let mut text = String::new();
        let mut n = 0;
        while let (Some(r), true) = (rows.next()?, best.is_none_or(|b| b.0 > 0)) {
            text.drain(..tail(&text));
            text.push_str(&unpack(r.get_ref(0)?.as_blob()?)?);
            let lower = fold_lower(&text);
            if let Some(i) = words[..best.map_or(words.len(), |b| b.0)].iter().position(|w| lower.contains(w)) {
                best = Some((i, n));
            }
            n += 1;
        }
        drop(rows);
        let Some((i, n)) = best else { return Ok(String::new()) };
        let around = st.query_map(params![key, n - 1, n + 1], |r| r.get::<_, Vec<u8>>(0))?.map(|b| unpack(&b?)).collect::<Result<Vec<_>>>()?;
        let body = around.concat();
        // Lowercasing can change byte lengths (K → k, İ → i̇): land on a char boundary of `body`.
        let mut pos = fold_lower(&body).find(&words[i]).unwrap_or(0).min(body.len());
        while !body.is_char_boundary(pos) {
            pos -= 1;
        }
        let start = body[..pos].char_indices().rev().nth(40).map(|(i, _)| i).unwrap_or(0);
        let tail: String = body[pos..].chars().take(120).collect();
        Ok(crate::util::one_line(&format!("{}{}", &body[start..pos], tail), 200))
    }

    // ---------- devices ----------
    pub fn upsert_device(&self, id: &str, name: &str, os: &str, updated: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO devices(id,name,os,updated) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET name=?2, os=?3, updated=MAX(updated, ?4)",
            params![id, name, os, updated],
        )?;
        Ok(())
    }
    pub fn devices(&self) -> Result<Vec<(String, String, String, i64, u64)>> {
        let mut st = self.conn.prepare(
            "SELECT d.id, d.name, d.os, d.updated, (SELECT COUNT(*) FROM sessions s WHERE s.device=d.id) FROM devices d ORDER BY d.updated DESC",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? as u64)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn device_name(&self, id: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT name FROM devices WHERE id=?", [id], |r| r.get(0)).optional()?)
    }

    pub fn session_state(&self, key: &str) -> Result<Option<State>> {
        let mut st = self.conn.prepare_cached("SELECT state FROM sessions WHERE key=?")?;
        Ok(st.query_row([key], |r| r.get::<_, String>(0)).optional()?.map(|s| State::parse(&s)))
    }

    /// Start writing. Taking the write lock right away means waiting for another
    /// writer; reading first and writing later fails at once if there was one.
    pub fn begin(&self) -> Result<rusqlite::Transaction<'_>> {
        let large = || std::fs::metadata(beside(&self.path, "-wal")).is_ok_and(|m| m.len() > LOG_LIMIT);
        if self.conn.is_autocommit() && self.file.is_some() && (self.deleted.get() || large()) {
            self.cut_log();
        }
        Ok(rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)?)
    }

    // ---------- token usage ----------
    /// Record requests of one session. One already known (streamed in parts, or
    /// copied into another session) keeps its session and its larger counts.
    pub fn add_usage(&self, agent: AgentKind, session: &str, events: &[Event]) -> Result<()> {
        let mut st = self.conn.prepare_cached(
            "INSERT INTO usage_events(id, agent, session, ts, model, input, cache_read, cache_write, cache_write_1h, output, reasoning, fast, effort, kind, request, ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
             ON CONFLICT(id) DO UPDATE SET model=?5, input=?6, cache_read=?7, cache_write=?8, cache_write_1h=?9, output=?10, reasoning=?11, fast=?12,
               effort=?13, request=?15, ms=?16
             WHERE ?6+?7+?8+?10 > input+cache_read+cache_write+output
                OR (?6+?7+?8+?10 = input+cache_read+cache_write+output AND (?5 <> model OR ?16 > ms))",
        )?;
        // Of a conversation that goes on, nearly all are known: asking for them in
        // one go is much faster than trying each.
        let known = if events.len() > 32 { self.usage_counts(session)? } else { HashMap::new() };
        for e in events {
            if known.get(&e.id).is_some_and(|(total, model, ms)| *total > e.total() || *total == e.total() && *model == e.model && *ms >= e.ms) {
                continue;
            }
            st.execute(params![
                &e.id[..], agent.slug(), session, e.ts, e.model, e.input as i64, e.cache_read as i64, e.cache_write as i64,
                e.cache_write_1h as i64, e.output as i64, e.reasoning as i64, e.fast, e.effort, e.kind, e.request, e.ms
            ])?;
        }
        Ok(())
    }

    /// Count what session `from` used under `to`, which started it.
    pub fn move_usage(&self, from: &str, to: &str) -> Result<()> {
        self.conn.execute("UPDATE usage_events SET session=?2, kind=CASE kind WHEN '' THEN 'subagent' ELSE kind END WHERE session=?1", [from, to])?;
        Ok(())
    }

    /// The requests of a session: all its tokens, the model and how long it took.
    fn usage_counts(&self, session: &str) -> Result<HashMap<[u8; 16], (u64, String, i64)>> {
        let mut st = self.conn.prepare_cached("SELECT id, input+cache_read+cache_write+output, model, ms FROM usage_events WHERE session=?")?;
        let rows = st.query_map([session], |r| Ok((r.get(0)?, (r.get::<_, i64>(1)? as u64, r.get(2)?, r.get(3)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Take over from a damaged index what can still be read there and nothing
    /// else can bring back: token counts, and the notes that start with one of
    /// `notes`. Hands back when each session was archived.
    pub fn salvage(&self, from: &Path, notes: &[&str]) -> Result<HashMap<String, i64>> {
        let mut archived = HashMap::new();
        let Ok(old) = Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return Ok(archived) };
        // Up to a damaged page from either side. A row that makes no sense is left out.
        let both_ways = |sql: &str, args: &[&dyn rusqlite::ToSql], f: &mut dyn FnMut(&rusqlite::Row) -> Result<()>| {
            for dir in ["ASC", "DESC"] {
                let mut read = || -> rusqlite::Result<()> {
                    let mut st = old.prepare(&format!("{sql} {dir}"))?;
                    let mut rows = st.query(args)?;
                    while let Some(r) = rows.next()? {
                        let _ = f(r);
                    }
                    Ok(())
                };
                if read().is_ok() {
                    break;
                }
            }
        };
        let tx = self.begin()?;
        // The ids are hashes, so this looks at a few pages at a time.
        for first in 0..=255u8 {
            let end = if first == 255 { vec![255; 17] } else { vec![first + 1] };
            both_ways(
                "SELECT id, agent, session, ts, model, input, cache_read, cache_write, cache_write_1h, output, reasoning, fast, effort, kind, request, ms
                 FROM usage_events WHERE id>=? AND id<? ORDER BY id",
                &[&vec![first], &end],
                &mut |r| {
                    let n = |i| r.get::<_, i64>(i).map(|v| v.max(0) as u64);
                    let e = Event {
                        id: r.get(0)?,
                        ts: r.get(3)?,
                        model: r.get(4)?,
                        input: n(5)?,
                        cache_read: n(6)?,
                        cache_write: n(7)?,
                        cache_write_1h: n(8)?,
                        output: n(9)?,
                        reasoning: n(10)?,
                        fast: r.get(11)?,
                        effort: r.get(12)?,
                        kind: r.get(13)?,
                        request: r.get(14)?,
                        ms: r.get(15)?,
                    };
                    match AgentKind::parse(&r.get::<_, String>(1)?) {
                        Some(a) => self.add_usage(a, &r.get::<_, String>(2)?, &[e]),
                        None => Ok(()),
                    }
                },
            );
        }
        for start in notes {
            both_ways("SELECT k, v FROM kv WHERE substr(k, 1, length(?1))=?1 ORDER BY k", &[start], &mut |r| self.kv_set(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?));
        }
        both_ways("SELECT key, archived_at FROM sessions WHERE archived_at>0 ORDER BY key", &[], &mut |r| {
            archived.insert(r.get(0)?, r.get(1)?);
            Ok(())
        });
        tx.commit()?;
        Ok(archived)
    }

    /// Whether `span` has so many of all requests that reading the table in its
    /// own order is faster than going through the index on `ts`: ten times for all.
    fn most_usage(&self, (from, to): (i64, i64)) -> Result<bool> {
        let mut st = self.conn.prepare_cached("SELECT COUNT(*)*4 > (SELECT COUNT(*) FROM usage_events) FROM usage_events WHERE ts>=? AND ts<?")?;
        Ok(st.query_row([from, to], |r| r.get(0))?)
    }

    /// Hand every request in `span` (ms, end excluded) that `scope` lets through to `f`.
    pub fn each_usage(&self, span: (i64, i64), scope: Scope, mut f: impl FnMut(AgentKind, &Event)) -> Result<()> {
        let (mut cond, args) = usage_where(span, scope);
        if scope.session.is_none() && self.most_usage(span)? {
            cond = cond.replace("u.ts", "+u.ts"); // not by the index on it
        }
        let sql = format!(
            "SELECT u.agent, u.ts, u.model, u.input, u.cache_read, u.cache_write, u.cache_write_1h, u.output, u.reasoning, u.fast FROM usage_events u WHERE {cond}"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let mut rows = st.query(rusqlite::params_from_iter(&args))?;
        while let Some(r) = rows.next()? {
            let n = |i| r.get::<_, i64>(i).map(|v| v as u64);
            let e = Event {
                id: [0; 16],
                ts: r.get(1)?,
                model: r.get(2)?,
                input: n(3)?,
                cache_read: n(4)?,
                cache_write: n(5)?,
                cache_write_1h: n(6)?,
                output: n(7)?,
                reasoning: n(8)?,
                fast: r.get(9)?,
                ..Default::default()
            };
            f(AgentKind::parse(r.get_ref(0)?.as_str()?).unwrap_or(AgentKind::Claude), &e);
        }
        Ok(())
    }

    /// Every model name in use, as the agents write them.
    pub fn usage_models(&self) -> Result<Vec<(AgentKind, String)>> {
        let mut st = self.conn.prepare_cached("SELECT DISTINCT agent, model FROM usage_events")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?.into_iter().filter_map(|(a, m)| Some((AgentKind::parse(&a)?, m))).collect())
    }

    /// Single requests in `span` (agent, session, its title and project, the request)
    /// and how many match in all. `models`: only these names (see `usage_models`).
    #[allow(clippy::type_complexity)]
    pub fn usage_requests(
        &self,
        span: (i64, i64),
        f: &RequestFilter,
        models: Option<&[(AgentKind, String)]>,
    ) -> Result<(Vec<(AgentKind, String, Option<String>, Option<String>, Event)>, u64)> {
        let (mut cond, mut args) = usage_where(span, f.scope());
        if let Some(models) = models {
            let each = vec!["(u.agent=? AND u.model=?)"; models.len()].join(" OR ");
            cond.push_str(&format!(" AND ({})", if each.is_empty() { "0" } else { &each }));
            for (a, m) in models {
                args.push(a.slug().to_string().into());
                args.push(m.clone().into());
            }
        }
        // Prices live in the program, not in the database: only it can sort by them.
        let price = if f.unpriced || f.sort == Sort::Cost {
            self.add_usage_cost()?;
            "usage_cost(u.agent, u.model, u.input, u.cache_read, u.cache_write, u.cache_write_1h, u.output, u.fast, u.ts)"
        } else {
            "NULL"
        };
        if f.unpriced {
            cond.push_str(&format!(" AND {price} IS NULL"));
        }
        let total: i64 =
            self.conn.query_row(&format!("SELECT COUNT(*) FROM usage_events u WHERE {cond}"), rusqlite::params_from_iter(&args), |r| r.get(0))?;
        let dir = if f.asc { "ASC" } else { "DESC" };
        let order = match f.sort {
            // `+`: walking the index on `ts` looking for a rare match is slow.
            Sort::Newest if span.0 == i64::MIN && (f.agent.is_some() || f.project.is_some() || f.unpriced || models.is_some()) => format!("+u.ts {dir}"),
            Sort::Newest => format!("u.ts {dir}"),
            Sort::Tokens => format!("u.input+u.cache_write+u.output {dir}, u.ts DESC"),
            // Those without a time or a price go last either way.
            Sort::Slowest => format!("u.ms=0, u.ms {dir}, u.ts DESC"),
            Sort::Cost => format!("cost IS NULL, cost {dir}, u.ts DESC"),
        };
        let mut st = self.conn.prepare(&format!(
            "SELECT u.agent, u.session, s.title, s.project, u.id, u.ts, u.model, u.input, u.cache_read, u.cache_write, u.cache_write_1h, u.output, u.reasoning,
               u.fast, u.effort, u.kind, u.request, u.ms
             FROM (SELECT u.*, {price} AS cost FROM usage_events u WHERE {cond} ORDER BY {order}, u.id LIMIT {} OFFSET {}) u
             LEFT JOIN sessions s ON s.key=u.session ORDER BY {order}, u.id",
            f.limit.min(i64::MAX as usize),
            f.offset.min(i64::MAX as usize)
        ))?;
        let rows = st.query_map(rusqlite::params_from_iter(&args), |r| {
            let n = |i| r.get::<_, i64>(i).map(|v| v as u64);
            let e = Event {
                id: r.get(4)?,
                ts: r.get(5)?,
                model: r.get(6)?,
                input: n(7)?,
                cache_read: n(8)?,
                cache_write: n(9)?,
                cache_write_1h: n(10)?,
                output: n(11)?,
                reasoning: n(12)?,
                fast: r.get(13)?,
                effort: r.get(14)?,
                kind: r.get(15)?,
                request: r.get(16)?,
                ms: r.get(17)?,
            };
            Ok((AgentKind::parse(r.get_ref(0)?.as_str()?).unwrap_or(AgentKind::Claude), r.get(1)?, r.get(2)?, r.get(3)?, e))
        })?;
        Ok((rows.collect::<Result<Vec<_>, _>>()?, total as u64))
    }

    /// Make `usage_cost(…)` available in queries: the list price in USD, or NULL.
    fn add_usage_cost(&self) -> Result<()> {
        self.conn.create_scalar_function("usage_cost", 9, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |c| {
            let n = |i| c.get::<i64>(i).map(|v| v as u64);
            let e = Event {
                model: c.get(1)?,
                input: n(2)?,
                cache_read: n(3)?,
                cache_write: n(4)?,
                cache_write_1h: n(5)?,
                output: n(6)?,
                fast: c.get(7)?,
                ts: c.get(8)?,
                ..Default::default()
            };
            Ok(crate::usage::list_price(AgentKind::parse(c.get_raw(0).as_str()?).unwrap_or(AgentKind::Claude), &e))
        })?;
        Ok(())
    }

    /// When the oldest request `scope` lets through was made, not before `since` (ms).
    pub fn first_usage(&self, since: i64, scope: Scope) -> Result<Option<i64>> {
        let (cond, args) = usage_where((since, i64::MAX), scope);
        Ok(self.conn.query_row(&format!("SELECT MIN(u.ts) FROM usage_events u WHERE {cond}"), rusqlite::params_from_iter(&args), |r| r.get(0))?)
    }

    /// Projects with requests in `span`: (project, tokens, requests), most tokens first.
    /// "" stands for requests whose project isn't known.
    pub fn usage_projects(&self, span: (i64, i64), scope: Scope) -> Result<Vec<(String, u64, u64)>> {
        let (cond, args) = usage_where(span, scope);
        let mut st = self.conn.prepare(&format!(
            "SELECT COALESCE(s.project,'') p, SUM(u.input+u.cache_write+u.output) t, COUNT(*) FROM usage_events u LEFT JOIN sessions s ON s.key=u.session
             WHERE {cond} GROUP BY p ORDER BY t DESC, p"
        ))?;
        let rows = st.query_map(rusqlite::params_from_iter(&args), |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// When each request of a session was made and its `kind`, oldest first.
    pub fn usage_times(&self, session: &str) -> Result<Vec<(i64, String)>> {
        let mut st = self.conn.prepare_cached("SELECT ts, kind FROM usage_events WHERE session=? ORDER BY ts")?;
        let rows = st.query_map([session], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Files already read for token counts: (root, path) → (size, mtime).
    pub fn usage_files(&self) -> Result<HashMap<(String, String), (u64, i64)>> {
        let mut st = self.conn.prepare("SELECT root, rel, size, mtime FROM usage_files")?;
        let rows = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get::<_, i64>(2)? as u64, r.get(3)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn set_usage_file(&self, root: &str, rel: &str, size: u64, mtime: i64) -> Result<()> {
        self.conn
            .prepare_cached("INSERT OR REPLACE INTO usage_files(root, rel, size, mtime) VALUES(?,?,?,?)")?
            .execute(params![root, rel, size as i64, mtime])?;
        Ok(())
    }
    pub fn remove_usage_file(&self, root: &str, rel: &str) -> Result<()> {
        self.conn.prepare_cached("DELETE FROM usage_files WHERE root=? AND rel=?")?.execute([root, rel])?;
        Ok(())
    }

    // ---------- approval requests (from MCP) ----------
    pub fn add_request(&self, id: &str, kind: &str, payload: &str, summary: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO requests(id, kind, payload, summary, created, status) VALUES(?,?,?,?,?, 'pending')",
            params![id, kind, payload, summary, crate::util::now_ms()],
        )?;
        Ok(())
    }
    pub fn requests(&self, only_pending: bool) -> Result<Vec<Request>> {
        let sql = if only_pending {
            "SELECT id, kind, payload, summary, created, status, result FROM requests WHERE status='pending' ORDER BY created"
        } else {
            "SELECT id, kind, payload, summary, created, status, result FROM requests ORDER BY created DESC LIMIT 50"
        };
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map([], |r| {
            Ok(Request {
                id: r.get(0)?,
                kind: r.get(1)?,
                payload: r.get(2)?,
                summary: r.get(3)?,
                created: r.get(4)?,
                status: r.get(5)?,
                result: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn request(&self, id: &str) -> Result<Option<Request>> {
        let mut all = self.requests(true)?;
        all.extend(self.requests(false)?);
        let exact = all.iter().position(|r| r.id == id);
        // The start of an id is enough, but not nothing at all.
        let at = exact.or_else(|| all.iter().position(|r| id.len() >= 4 && r.id.starts_with(id)));
        Ok(at.map(|i| all.swap_remove(i)))
    }
    pub fn set_request(&self, id: &str, status: &str, result: &str) -> Result<()> {
        self.conn.execute("UPDATE requests SET status=?2, result=?3 WHERE id=?1", params![id, status, result])?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub id: String,
    pub kind: String,
    pub payload: String,
    pub summary: String,
    pub created: i64,
    pub status: String,
    pub result: String,
}

/// What is looked for of a word, in characters. The start of a longer one tells
/// enough, and SQLite takes no pattern of more than 50,000 bytes.
const LONGEST_WORD: usize = 128;
/// A text is kept and indexed in pieces of this many characters. When a
/// conversation goes on, only the last one is written again.
const PIECE: usize = 4096;

/// At least one, also of nothing.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let (piece, more) = rest?.split_at(rest?.char_indices().nth(PIECE).map_or(rest?.len(), |(i, _)| i));
        rest = Some(more).filter(|m| !m.is_empty());
        Some(piece)
    })
}

/// Pieces are small and many: getting ready for each would take longer than the work.
fn pack(piece: &str) -> Result<Vec<u8>> {
    thread_local!(static PACKS: std::cell::RefCell<Option<zstd::bulk::Compressor<'static>>> = const { std::cell::RefCell::new(None) });
    PACKS.with_borrow_mut(|c| {
        let c = match c {
            Some(c) => c,
            None => c.insert(zstd::bulk::Compressor::new(3)?),
        };
        Ok(c.compress(piece.as_bytes())?)
    })
}

fn unpack(piece: &[u8]) -> Result<String> {
    thread_local!(static UNPACKS: std::cell::RefCell<Option<zstd::bulk::Decompressor<'static>>> = const { std::cell::RefCell::new(None) });
    UNPACKS.with_borrow_mut(|d| {
        let d = match d {
            Some(d) => d,
            None => d.insert(zstd::bulk::Decompressor::new()?),
        };
        Ok(String::from_utf8(d.decompress(piece, PIECE * 4)?)?)
    })
}

/// Where the last characters of a piece start, as many as a word may have.
fn tail(piece: &str) -> usize {
    piece.char_indices().rev().nth(LONGEST_WORD - 1).map_or(0, |(at, _)| at)
}

/// What `fts` has of each piece: (title, text), the title with the first one.
/// Each begins with the end of the one before, or a word where they meet would
/// be in neither. After the end come two line breaks: see how short words are found.
fn searched(title: &str, pieces: &[String]) -> Vec<(String, String)> {
    let mut before = "";
    let mut out = vec![];
    for piece in pieces {
        let title = if out.is_empty() { format!("{}\n\n", fold(title)) } else { String::new() };
        out.push((title, format!("{}{}\n\n", fold(&before[tail(before)..]), fold(piece))));
        before = piece;
    }
    out
}

/// What a search looks for: each word by itself, and "what is quoted" as one.
fn search_words(q: &str) -> Vec<String> {
    let unseen = |c: char| c.is_control() && !c.is_whitespace();
    let space = |c: char| c.is_whitespace() || c.is_control();
    let mut out: Vec<String> = vec![];
    let mut rest = q.trim_matches(space);
    while !rest.is_empty() {
        // Chinese keyboards type curly quotes. One that is never closed means nothing.
        let quoted = rest.strip_prefix(['"', '“']).map(|r| (r, r.find(['"', '”'])));
        let word = match quoted {
            Some((r, Some(end))) => {
                rest = r[end..].strip_prefix(['"', '”']).unwrap_or_default();
                r[..end].trim_matches(space).replace(unseen, " ")
            }
            Some((r, None)) => {
                rest = r;
                continue;
            }
            None => {
                let (w, r) = rest.split_at(rest.find(space).unwrap_or(rest.len()));
                rest = r;
                w.to_string()
            }
        };
        rest = rest.trim_start_matches(space);
        let word: String = word.chars().take(LONGEST_WORD).collect();
        if !word.is_empty() && !out.contains(&word) {
            out.push(word);
        }
    }
    // Nothing but quotes must not stand for "any session".
    if out.is_empty() {
        out.push(q.trim_matches(space).replace(unseen, " ").chars().take(LONGEST_WORD).collect());
    }
    // A pasted text: its first words tell it apart, also if it was wrapped anew.
    out.truncate(50);
    out
}

/// Quote a user query as an FTS5 phrase.
fn fts_phrase(q: &str) -> String {
    format!("\"{}\"", q.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sessions_and_search() {
        let ix = Index::open_memory().unwrap();
        let meta = Meta { title: "写数据迁移脚本".into(), project: "/w/data-pipeline".into(), ..Default::default() };
        ix.upsert_local("claude", AgentKind::Claude, "2c81d0e4-aaaa", "dev1", Some(&meta), 10, 1, 1, "fp").unwrap();
        ix.set_text("claude:2c81d0e4-aaaa", &meta.title, "用批次加检查点的方式做迁移").unwrap();
        let f = Filter { query: Some("检查点".into()), ..Default::default() };
        assert_eq!(ix.list_sessions(&f).unwrap().1, 1);
        let f = Filter { query: Some("批次加检查".into()), ..Default::default() };
        assert_eq!(ix.list_sessions(&f).unwrap().1, 1);
        let f = Filter { query: Some("不存在的词".into()), ..Default::default() };
        assert_eq!(ix.list_sessions(&f).unwrap().1, 0);
        assert_eq!(ix.find_sessions("2c81").unwrap().len(), 1);
        ix.set_state("claude:2c81d0e4-aaaa", State::Archived).unwrap();
        let f = Filter { states: vec![State::Archived], ..Default::default() };
        assert_eq!(ix.list_sessions(&f).unwrap().1, 1);
    }

    /// Of the requests of a long session only what is new counts, also when most
    /// of them are known; and all are found, however many of them are asked for.
    #[test]
    fn requests_that_are_known() {
        let ix = Index::open_memory().unwrap();
        let event = |n: u8, output: u64, ms: i64| Event { id: [n; 16], ts: n as i64, model: "m".into(), output, ms, ..Default::default() };
        let mut events: Vec<Event> = (0..100).map(|n| event(n, 10, 5)).collect();
        ix.add_usage(AgentKind::Claude, "claude:a", &events).unwrap();
        // One that another session had first stays there.
        ix.add_usage(AgentKind::Claude, "claude:b", &[event(100, 10, 5)]).unwrap();
        let writes = ix.conn.total_changes();
        ix.add_usage(AgentKind::Claude, "claude:a", &events).unwrap();
        assert_eq!(ix.conn.total_changes(), writes);
        events[1].output = 11;
        events[2].output = 9;
        events[3].ms = 6;
        events[4].ms = 4;
        events[5].model = "n".into();
        events.extend([event(100, 10, 5), event(101, 10, 5)]);
        ix.add_usage(AgentKind::Claude, "claude:a", &events).unwrap();
        assert_eq!(ix.conn.total_changes(), writes + 4);
        let get = |span: (i64, i64)| {
            let mut all: Vec<(i64, u64, String)> = vec![];
            ix.each_usage(span, Scope::default(), |_, e| all.push((e.ts, e.output, e.model.clone()))).unwrap();
            all.sort();
            all
        };
        let all = get((i64::MIN, i64::MAX));
        assert_eq!(all.len(), 102);
        assert_eq!((all[1].1, all[2].1, all[5].2.as_str()), (11, 10, "n"));
        assert_eq!(ix.usage_times("claude:a").unwrap().len(), 101);
        for (from, to) in [(0, 102), (10, 101), (90, 93), (101, 200), (200, 300)] {
            assert_eq!(get((from, to)), all.iter().filter(|e| (from..to).contains(&e.0)).cloned().collect::<Vec<_>>());
        }
    }

    #[test]
    fn every_word_has_to_be_there() {
        let ix = Index::open_memory().unwrap();
        for (id, title, project, body) in [
            ("s1", "Orders table", "/w/shop_app", "The backfill keeps a checkpoint after every batch. Written in C++ and C#, 50% done."),
            ("s2", "Orders page", "/w/shopXapp", "The checkpoint comes first, no filling back. Written in C, 500 lines."),
            ("s3", "数据迁移", "/w/etl", "用批次加检查点的方式做迁移"),
            ("s4", "Two lines", "/w/etl", "Once for every batch.\nWritten twice."),
        ] {
            let meta = Meta { title: title.into(), project: project.into(), ..Default::default() };
            ix.upsert_local("claude", AgentKind::Claude, id, "me", Some(&meta), 1, 1, 1, "fp").unwrap();
            ix.set_text(&format!("claude:{id}"), title, body).unwrap();
        }
        let find = |q: &str| {
            let (rows, total) = ix.list_sessions(&Filter { query: Some(q.into()), ..Default::default() }).unwrap_or_else(|e| panic!("{q}: {e}"));
            assert_eq!(rows.len(), total);
            let mut ids: Vec<String> = rows.into_iter().map(|r| r.session_id).collect();
            ids.sort();
            ids.join(" ")
        };
        for (q, ids) in [
            ("orders backfill checkpoint", "s1"),
            ("checkpoint  ORDERS", "s1 s2"),
            ("orders checkpoint 迁移", ""),
            // As typed, in that order.
            ("\"checkpoint after every\"", "s1"),
            ("\"checkpoint every\"", ""),
            ("“comes first” orders", "s2"),
            ("\"checkpoint", "s1 s2"),
            ("迁移 检查点", "s3"),
            ("\"批次加检查点\" 数据", "s3"),
            ("C++", "s1"),
            ("c# checkpoint", "s1"),
            // Signs stand for themselves.
            ("50%", "s1"),
            ("0%", "s1"),
            ("shop_app", "s1"),
            ("p_", "s1"),
            // As pasted, over two lines.
            ("\"every batch.\nWritten\"", "s4"),
            ("\0\0\0", ""),
            ("\u{1}", ""),
            // Only quotes: not a search for anything at all.
            ("\"\"", ""),
            ("\"  \"", ""),
        ] {
            assert_eq!(find(q), ids, "{q}");
        }
        // Too long to be a pattern for SQLite, or endless to look for: its start counts.
        ix.set_text("claude:s4", "Two lines", &format!("{} end", "x".repeat(300))).unwrap();
        for (q, ids) in [("x".repeat(1_000_000), "s4"), ("测".repeat(17_000), ""), (format!("\"{}\"", "x y ".repeat(20_000)), "")] {
            assert_eq!(find(&q), ids);
        }
        for q in ["a AND", "NOT", "(orders", "orders*", "title:x", "NEAR(a b)", "^a", "-orders", "a\"b", "'", "\\", "{x}", "a\0b orders", "\0\0\0", "+++", "\"a\"\"b\""] {
            find(q);
        }
        // A pasted text may be long, and wrapped in another way.
        let long = (0..3000).map(|i| format!("word{i}")).collect::<Vec<_>>();
        assert_eq!(find(&long.join(" ")), "");
        ix.set_text("claude:s3", "数据迁移", &long.join("\n")).unwrap();
        assert_eq!((find(&long.join(" ")), find(&long[9..99].join("\n"))), ("s3".into(), "s3".into()));

        let snippet = |q: &str| ix.snippet("claude:s1", q).unwrap();
        assert!(snippet("orders checkpoint batch").contains("keeps a checkpoint after"));
        assert!(snippet("\"every batch\"").contains("every batch"));
        assert_eq!(snippet("orders"), "", "only in the title");
    }

    #[test]
    fn both_chinese_scripts_find_each_other() {
        let ix = Index::open_memory().unwrap();
        for (id, title, project, body) in [("s1", "資料庫備份", "/w/測試", "先驗證，再還原。結果：扣費正常"), ("s2", "数据库备份", "/w/测试", "先验证，再还原。结果：扣费正常")] {
            let meta = Meta { title: title.into(), project: project.into(), ..Default::default() };
            ix.upsert_local("claude", AgentKind::Claude, id, "me", Some(&meta), 1, 1, 1, "fp").unwrap();
            ix.set_text(&format!("claude:{id}"), title, body).unwrap();
        }
        let find = |q: &str| ix.list_sessions(&Filter { query: Some(q.into()), ..Default::default() }).unwrap().1;
        // In the text, the title and the folder; of one, two and more characters, also the last ones.
        for q in ["验证", "驗證", "先验证", "先驗證", "还原。结果", "還原。結果", "備份", "备份", "测试", "測試", "扣費正", "费", "費", "常", "正常"] {
            assert_eq!(find(q), 2, "{q}");
        }
        assert_eq!((find("资料库"), find("数据"), find("常正")), (1, 1, 0));
        // Shown as written.
        assert_eq!(ix.snippet("claude:s1", "验证").unwrap(), "先驗證，再還原。結果：扣費正常");
        assert_eq!(ix.snippet("claude:s2", "驗證").unwrap(), "先验证，再还原。结果：扣费正常");
    }

    /// All words of the text table: (term, doc, column, place).
    fn words(ix: &Index) -> Vec<(String, i64, String, i64)> {
        let mut st = ix.conn.prepare("SELECT p.term, t.piece, p.col, p.offset FROM fts_places p JOIN texts t ON t.id=p.doc ORDER BY 1,2,3,4").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn a_long_text_is_found_to_the_end_and_only_its_last_piece_is_written_again() {
        let ix = Index::open_memory().unwrap();
        let line = |i: usize| format!("第{i}行：line {i} 的內容 of the conversation\n");
        let mut body: String = (0..12_000).map(line).collect();
        assert!(body.len() > 500_000);
        ix.upsert_local("claude", AgentKind::Claude, "s", "me", Some(&Meta { title: "t".into(), ..Default::default() }), 1, 1, 1, "fp").unwrap();
        let find = |q: &str| ix.list_sessions(&Filter { query: Some(q.into()), ..Default::default() }).unwrap().1;
        ix.set_text("claude:s", "t", &body).unwrap();
        // Also where two pieces meet.
        let chars: Vec<char> = body.chars().collect();
        for at in (PIECE - 60..chars.len() - 60).step_by(PIECE) {
            for d in [0, 30, 57, 60] {
                let q: String = chars[at + d..at + d + 60].iter().collect();
                assert_eq!(find(&format!("\"{q}\"")), 1, "{at} {d}: {q}");
            }
        }
        assert!(find("第11999行") == 1 && ix.snippet("claude:s", "第11999行").unwrap().contains("line 11999"));
        // The snippet goes on in the next piece.
        let q: String = chars[2 * PIECE - 40..2 * PIECE].iter().collect();
        let near: String = chars[2 * PIECE - 40..2 * PIECE + 60].iter().collect();
        assert!(ix.snippet("claude:s", &format!("\"{q}\"")).unwrap().contains(&crate::util::one_line(&near, 200)), "{q}");

        let rows = || -> Vec<(i64, Vec<u8>)> { ix.conn.prepare("SELECT id, body FROM texts ORDER BY piece").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect() };
        let (before, changes) = (rows(), ix.conn.total_changes());
        ix.set_text("claude:s", "t", &body).unwrap();
        assert_eq!(ix.conn.total_changes(), changes, "nothing is new");
        body += &line(12_000);
        ix.set_text("claude:s", "t", &body).unwrap();
        let after = rows();
        assert_eq!(before[..before.len() - 1], after[..before.len() - 1]);
        assert!(find("第12000行") == 1 && find("第12001行") == 0);
    }

    /// The full-text table keeps no text, so it has to be told what to forget. After
    /// any change it is as if it was made at once.
    #[test]
    fn changed_texts_leave_no_words_behind() {
        let line = |n: u64| format!("{}\n", ["備份在第", "the checkpoint ", "İstanbul K8s é", "a\u{0}b", "😀 emoji "][n as usize % 5].repeat(1 + n as usize % 40));
        let mut seed = 7u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            seed >> 33
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        drop(Index::open(&path).unwrap());
        let ix = Index::open(&path).unwrap();
        let mut lines: Vec<String> = vec![];
        for round in 0..120 {
            let at = next() as usize % (lines.len() + 1);
            match next() % 6 {
                0 => lines.truncate(at),
                1 if at < lines.len() => lines[at] = line(next()),
                _ => (0..next() % 30).for_each(|_| lines.push(line(next()))),
            }
            let title = format!("標題 {}", round / 10);
            ix.set_text("a", &title, &lines.concat()).unwrap();
            if round % 20 == 19 {
                let new = Index::open_memory().unwrap();
                new.set_text("a", &title, &lines.concat()).unwrap();
                assert!(words(&ix) == words(&new), "round {round}");
                assert!(check(&path).unwrap(), "round {round}");
            }
        }
        ix.remove_session("a").unwrap();
        assert_eq!(ix.conn.query_row("SELECT COUNT(*) FROM fts_places", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        ix.purge().unwrap();
        assert!(check(&path).unwrap() && ix.kv_get(PURGE).unwrap().is_none());
    }

    /// Someone who reads all the time, or writes, keeps SQLite from starting the log over.
    #[test]
    fn the_log_and_the_file_get_small_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        let size = |end: &str| std::fs::metadata(beside(&path, end)).unwrap().len();
        let ix = Index::open(&path).unwrap();
        let reads = Index::open(&path).unwrap();
        reads.conn.execute_batch("BEGIN; SELECT COUNT(*) FROM kv").unwrap();
        for i in 0..50 {
            ix.kv_set(&format!("{i}"), &"x".repeat(1_000_000)).unwrap();
        }
        assert!(size("-wal") > LOG_LIMIT);
        assert_eq!(ix.disk_bytes(), size("") + size("-wal"));
        reads.conn.execute_batch("COMMIT").unwrap();
        ix.begin().unwrap().commit().unwrap();
        assert_eq!(size("-wal"), 0);
        let full = size("");
        ix.conn.execute("DELETE FROM kv WHERE k<>'new'", []).unwrap();
        ix.tidy().unwrap();
        ix.cut_log();
        assert!(size("") < full / 10, "{} of {full}", size(""));
        assert!(check(&path).unwrap());
    }

    #[test]
    fn a_deleted_text_is_gone_from_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        let secret = "The zebra crossing was painted purple overnight";
        let on_disk = || -> Vec<u8> { ["", "-wal"].iter().flat_map(|end| std::fs::read(beside(&path, end)).unwrap_or_default()).collect() };
        let has = |t: &str| memchr::memmem::find(&on_disk(), t.as_bytes()).is_some();
        // Another program has it open the whole time, so the log stays.
        let other = Index::open(&path).unwrap();
        let ix = Index::open(&path).unwrap();
        for (id, text) in [("a", secret), ("b", "Something else about the crossing")] {
            ix.upsert_local("claude", AgentKind::Claude, id, "me", Some(&Meta { title: text.into(), first_user: text.into(), ..Default::default() }), 1, 1, 1, "fp").unwrap();
            ix.set_text(&format!("claude:{id}"), text, text).unwrap();
        }
        assert!(has(secret));
        ix.remove_session("claude:a").unwrap();
        ix.purge().unwrap();
        drop(ix);
        assert!(!has(secret));
        let terms: Vec<String> = other.conn.prepare("SELECT DISTINCT term FROM fts_places").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert!(terms.iter().any(|t| t == "cro") && !terms.iter().any(|t| t == "zeb" || t == "urp"));
        assert!(!has("zeb"));
    }

    #[test]
    fn total_with_pages() {
        let ix = Index::open_memory().unwrap();
        for i in 0..5 {
            let meta = Meta { title: format!("t{i}"), ..Default::default() };
            ix.upsert_local("claude", AgentKind::Claude, &format!("s{i}"), "dev1", Some(&meta), 10, i, 1, "fp").unwrap();
        }
        let page = |limit, offset| ix.list_sessions(&Filter { limit: Some(limit), offset, ..Default::default() }).unwrap();
        assert_eq!((page(2, 0).0.len(), page(2, 0).1), (2, 5));
        assert_eq!((page(2, 4).0.len(), page(2, 4).1), (1, 5));
        assert_eq!((page(2, 10).0.len(), page(2, 10).1), (0, 5));
        let none = Filter { query: Some("nothing-here".into()), limit: Some(2), ..Default::default() };
        assert_eq!(ix.list_sessions(&none).unwrap().1, 0);
    }

    #[test]
    fn text_by_key() {
        let ix = Index::open_memory().unwrap();
        assert!(!ix.has_text("a").unwrap());
        ix.set_text("a", "t", "first body").unwrap();
        ix.set_text("b", "t", "other body").unwrap();
        ix.set_text("a", "t", "second body").unwrap();
        assert!(ix.has_text("a").unwrap());
        let n: i64 = ix.conn.query_row("SELECT COUNT(*) FROM texts", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        assert!(ix.snippet("a", "second").unwrap().contains("second"));
        assert_eq!(ix.snippet("a", "first").unwrap(), "");
        ix.set_text("k", "t", "\u{212A}\u{e9}\u{e9} login").unwrap();
        assert!(ix.snippet("k", "login").is_ok());
        ix.remove_session("a").unwrap();
        assert!(!ix.has_text("a").unwrap());
        assert!(ix.has_text("b").unwrap());
    }

    /// A full disk while the first index is made: an error, not a wait for itself.
    #[test]
    fn an_index_that_cant_be_made_is_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("index.db");
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _gate = gate(&path, true);
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA max_page_count=4").unwrap();
            let _ = send.send(Index::set_up(conn, file_id(&path), &path).is_err());
        });
        assert_eq!(recv.recv_timeout(std::time::Duration::from_secs(30)), Ok(true));
    }

    /// Another version's search tables go; sessions and backups stay.
    #[test]
    fn another_schema_version_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        {
            let ix = Index::open(&path).unwrap();
            ix.upsert_local("claude", AgentKind::Claude, "a", "me", Some(&Meta { title: "t".into(), ..Default::default() }), 1, 1, 1, "fp").unwrap();
            ix.set_text("claude:a", "t", "old").unwrap();
            ix.conn.execute_batch("PRAGMA user_version=1; DROP TABLE memory_chunks; CREATE TABLE memory_chunks(id INTEGER); PRAGMA auto_vacuum=NONE; VACUUM;").unwrap();
        }
        for _ in 0..2 {
            let ix = Index::open(&path).unwrap();
            assert!(!ix.has_text("claude:a").unwrap());
            assert_eq!(ix.session_meta_fp("claude:a").unwrap().as_deref(), Some(""));
            assert_eq!(ix.conn.query_row("SELECT COUNT(msg_start) FROM memory_chunks", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
            // What was dropped is given back.
            assert_eq!(ix.conn.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
            assert_eq!(ix.conn.query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        }
    }

    /// Windows can't move a file that another program has open.
    #[cfg(windows)]
    #[test]
    fn put_aside_waits_until_it_is_closed() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("index.db");
        std::fs::write(&path, "damaged").unwrap();
        std::fs::write(beside(&path, "-wal"), "log").unwrap();
        // To be read and written by others, but not moved.
        let open = std::fs::File::options().read(true).share_mode(3).open(&path).unwrap();
        assert!(try_put_aside(&path).is_err());
        assert!(path.exists() && beside(&path, "-wal").exists() && !beside(&aside(&path), "-wal").exists());
        let closes = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(open);
        });
        put_aside(&path).unwrap();
        closes.join().unwrap();
        assert!(!path.exists() && !beside(&path, "-wal").exists());
        assert_eq!(std::fs::read_to_string(beside(&aside(&path), "-wal")).unwrap(), "log");
    }

    /// Programs that open the index while it's put aside get the old or the
    /// next one, and never the database of one with the log of the other.
    #[test]
    #[cfg(unix)] // Windows can't move a file that is open
    fn opening_while_it_is_put_aside() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("index.db");
        drop(Index::open(&path).unwrap());
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            let open: Vec<_> = (0..4)
                .map(|t| {
                    let (path, done) = (&path, &done);
                    s.spawn(move || -> Result<()> {
                        for n in 0.. {
                            if done.load(Ordering::SeqCst) {
                                break;
                            }
                            let ix = Index::open(path)?;
                            ix.kv_set(&format!("{t}:{n}"), &"x".repeat(5000))?;
                            anyhow::ensure!(ix.kv_get(&format!("{t}:{n}"))?.is_some());
                        }
                        Ok(())
                    })
                })
                .collect();
            for _ in 0..60 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                if path.exists() {
                    put_aside(&path).unwrap();
                }
            }
            done.store(true, Ordering::SeqCst);
            for h in open {
                h.join().unwrap().unwrap();
            }
        });
        assert!(check(&path).unwrap() && check(&aside(&path)).unwrap());
    }
}
