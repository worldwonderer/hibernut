//! Local index (SQLite): what sessions exist, which snapshots hold them,
//! where each chunk lives, and a full-text index for search. Everything in
//! here can be rebuilt from the encrypted store (`hibernut reindex`), except
//! token counts of sessions whose files are gone (`usage_events`).

use crate::agents::{AgentKind, Meta};
use crate::usage::{Event, RequestFilter, Scope, Sort};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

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
    pub fn butler_label(&self) -> &'static str {
        if self.is_put_away() {
            crate::i18n::s("收起来了", "Put away")
        } else {
            crate::i18n::s("在手边", "On hand")
        }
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
const SCHEMA_VERSION: i64 = 2;
const DROP_SEARCH: &str = "
DROP TABLE IF EXISTS fts;
DROP TABLE IF EXISTS fts_keys;
DROP TABLE IF EXISTS memory_fts_terms;
DROP TABLE IF EXISTS memory_fts;
DROP TABLE IF EXISTS memory_sources;
DROP TABLE IF EXISTS memory_chunks;
DROP TABLE IF EXISTS memory_vectors;
";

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
CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(key UNINDEXED, title, body, tokenize='trigram');
CREATE TABLE IF NOT EXISTS fts_keys(key TEXT PRIMARY KEY, rid INTEGER NOT NULL);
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
  key TEXT PRIMARY KEY, agent TEXT NOT NULL, session_id TEXT NOT NULL, device TEXT NOT NULL,
  fingerprint TEXT NOT NULL, snapshot TEXT NOT NULL DEFAULT '', model_id TEXT NOT NULL DEFAULT '',
  chunk_count INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL, unreadable INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS memory_chunks(
  id INTEGER PRIMARY KEY AUTOINCREMENT, key TEXT NOT NULL, chunk_idx INTEGER NOT NULL,
  agent TEXT NOT NULL, session_id TEXT NOT NULL, device TEXT NOT NULL,
  title TEXT NOT NULL, project TEXT NOT NULL, ts INTEGER NOT NULL,
  turn_start INTEGER NOT NULL, turn_end INTEGER NOT NULL, msg_start INTEGER NOT NULL, msg_end INTEGER NOT NULL,
  body TEXT NOT NULL, segs TEXT NOT NULL, tokens TEXT NOT NULL, UNIQUE(key, chunk_idx));
CREATE INDEX IF NOT EXISTS memory_chunks_key ON memory_chunks(key, chunk_idx);
CREATE INDEX IF NOT EXISTS memory_chunks_filter ON memory_chunks(agent, ts);
CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(title, tokens, tokenize='unicode61 tokenchars ''_-:.''');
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
        // Made here, as SQLite would let everyone read it. Its -wal and -shm
        // take the mode of the database. Never opened if it's there: closing it
        // again would drop the locks other connections of this process have.
        match crate::util::private_file().write(true).create_new(true).open(path) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        Index::set_up(conn)
    }

    /// From now on, wait until what is written is on the disk itself. Otherwise
    /// a power cut may take back the last of it.
    pub fn durable(&self, on: bool) -> Result<()> {
        Ok(self.conn.execute_batch(if on { "PRAGMA synchronous=FULL;" } else { "PRAGMA synchronous=NORMAL;" })?)
    }

    pub fn open_memory() -> Result<Index> {
        Index::set_up(Connection::open_in_memory()?)
    }

    fn set_up(conn: Connection) -> Result<Index> {
        let index = Index { conn };
        let version = || index.conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
        if version()? == SCHEMA_VERSION {
            return Ok(index);
        }
        let tx = index.begin()?;
        // Another process may have just done it.
        if version()? != SCHEMA_VERSION {
            tx.execute_batch(DROP_SEARCH)?;
            tx.execute_batch(SCHEMA)?;
            tx.execute_batch(&format!("UPDATE sessions SET meta_fp=''; DELETE FROM kv WHERE k LIKE 'mem-imported:%'; PRAGMA user_version={SCHEMA_VERSION};"))?;
        }
        tx.commit()?;
        Ok(index)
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
        self.conn.execute("UPDATE snapshots SET pinned=? WHERE id=?", params![pinned as i64, id])?;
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
        let clean = crate::redact::sanitize_memory;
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
        self.conn.execute("DELETE FROM sessions WHERE key=?", [key])?;
        self.delete_text(key)?;
        self.atomically(|| crate::memory::delete_session_memory_inner(self, key))?;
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
        if let Some(q) = f.query.as_ref().filter(|q| !q.trim().is_empty()) {
            let q = q.trim();
            let like = format!("%{}%", q.replace('%', ""));
            if q.chars().count() >= 3 {
                wh.push(
                    "(key IN (SELECT key FROM fts WHERE fts MATCH ?) OR title LIKE ? OR project LIKE ? OR session_id LIKE ?)"
                        .into(),
                );
                args.push(Box::new(fts_phrase(q)));
            } else {
                wh.push("(key IN (SELECT key FROM fts WHERE body LIKE ? OR title LIKE ?) OR title LIKE ? OR project LIKE ? OR session_id LIKE ?)".into());
                args.push(Box::new(like.clone()));
                args.push(Box::new(like.clone()));
            }
            args.push(Box::new(like.clone()));
            args.push(Box::new(like.clone()));
            args.push(Box::new(format!("{}%", q)));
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

    fn text_rowid(&self, key: &str) -> Result<Option<i64>> {
        Ok(self.conn.prepare_cached("SELECT rid FROM fts_keys WHERE key=?")?.query_row([key], |r| r.get(0)).optional()?)
    }

    /// Run `f` as one unit, also when another process writes at the same time
    /// (a savepoint nests inside the scan's transaction or starts its own).
    fn atomically(&self, f: impl FnOnce() -> Result<()>) -> Result<()> {
        self.conn.execute_batch("SAVEPOINT text")?;
        match f() {
            Ok(()) => Ok(self.conn.execute_batch("RELEASE text")?),
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK TO text; RELEASE text");
                Err(e)
            }
        }
    }

    /// Its first statement writes, so the write lock is taken before anything is read.
    fn delete_text_inner(&self, key: &str) -> Result<()> {
        let rids: Vec<i64> =
            self.conn.prepare_cached("DELETE FROM fts_keys WHERE key=? RETURNING rid")?.query_map([key], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for rid in rids {
            self.conn.prepare_cached("DELETE FROM fts WHERE rowid=?")?.execute([rid])?;
        }
        Ok(())
    }

    fn delete_text(&self, key: &str) -> Result<()> {
        self.atomically(|| self.delete_text_inner(key))
    }

    pub fn set_text(&self, key: &str, title: &str, body: &str) -> Result<()> {
        let (title, body) = (crate::redact::sanitize_memory(title), crate::redact::sanitize_memory(body));
        self.atomically(|| {
            self.delete_text_inner(key)?;
            self.conn.prepare_cached("INSERT INTO fts(key, title, body) VALUES(?,?,?)")?.execute([key, &title, &body])?;
            let rid = self.conn.last_insert_rowid();
            self.conn.prepare_cached("INSERT INTO fts_keys(key, rid) VALUES(?,?)")?.execute(params![key, rid])?;
            Ok(())
        })
    }

    pub fn has_text(&self, key: &str) -> Result<bool> {
        Ok(self.text_rowid(key)?.is_some())
    }

    /// A short snippet around the first match.
    pub fn snippet(&self, key: &str, q: &str) -> Result<String> {
        let Some(rid) = self.text_rowid(key)? else { return Ok(String::new()) };
        let body: Option<String> = self.conn.query_row("SELECT body FROM fts WHERE rowid=?", [rid], |r| r.get(0)).optional()?;
        let Some(body) = body else { return Ok(String::new()) };
        let lower = body.to_lowercase();
        let ql = q.to_lowercase();
        if let Some(mut pos) = lower.find(&ql) {
            // Lowercasing can change byte lengths (K → k, İ → i̇): land on a char boundary of `body`.
            pos = pos.min(body.len());
            while !body.is_char_boundary(pos) {
                pos -= 1;
            }
            let start = body[..pos].char_indices().rev().nth(40).map(|(i, _)| i).unwrap_or(0);
            let tail: String = body[pos..].chars().take(120).collect();
            return Ok(crate::util::one_line(&format!("{}{}", &body[start..pos], tail), 200));
        }
        Ok(String::new())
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
        for e in events {
            st.execute(params![
                &e.id[..], agent.slug(), session, e.ts, e.model, e.input as i64, e.cache_read as i64, e.cache_write as i64,
                e.cache_write_1h as i64, e.output as i64, e.reasoning as i64, e.fast, e.effort, e.kind, e.request, e.ms
            ])?;
        }
        Ok(())
    }

    /// Hand every request in `span` (ms, end excluded) that `scope` lets through to `f`.
    pub fn each_usage(&self, span: (i64, i64), scope: Scope, mut f: impl FnMut(AgentKind, &Event)) -> Result<()> {
        let (cond, args) = usage_where(span, scope);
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
        use rusqlite::functions::FunctionFlags;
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
    pub fn usage_projects(&self, span: (i64, i64), scope: Scope) -> Result<Vec<(String, u64, u64)>> {
        let (cond, args) = usage_where(span, scope);
        let mut st = self.conn.prepare(&format!(
            "SELECT s.project, SUM(u.input+u.cache_write+u.output) t, COUNT(*) FROM usage_events u JOIN sessions s ON s.key=u.session
             WHERE {cond} AND s.project<>'' GROUP BY s.project ORDER BY t DESC, s.project"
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
        let n: i64 = ix.conn.query_row("SELECT COUNT(*) FROM fts", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        assert!(ix.snippet("a", "second").unwrap().contains("second"));
        assert_eq!(ix.snippet("a", "first").unwrap(), "");
        ix.set_text("k", "t", "\u{212A}\u{e9}\u{e9} login").unwrap();
        assert!(ix.snippet("k", "login").is_ok());
        ix.remove_session("a").unwrap();
        assert!(!ix.has_text("a").unwrap());
        assert!(ix.has_text("b").unwrap());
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
            ix.conn.execute_batch("PRAGMA user_version=1; DROP TABLE memory_chunks; CREATE TABLE memory_chunks(id INTEGER)").unwrap();
        }
        for _ in 0..2 {
            let ix = Index::open(&path).unwrap();
            assert!(!ix.has_text("claude:a").unwrap());
            assert_eq!(ix.session_meta_fp("claude:a").unwrap().as_deref(), Some(""));
            assert_eq!(ix.conn.query_row("SELECT COUNT(msg_start) FROM memory_chunks", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        }
    }
}
