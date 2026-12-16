//! Local index (SQLite): what sessions exist, which snapshots hold them,
//! where each chunk lives, and a full-text index for search. Everything in
//! here can be rebuilt from the encrypted store (`hibernut reindex`).

use crate::agents::{AgentKind, Meta};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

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
            State::Archived => crate::i18n::s("已收起", "Hibernating"),
            State::Moved => crate::i18n::s("已移走", "Moved out"),
            State::Gone => crate::i18n::s("只在备份里", "In backup"),
            State::Remote => crate::i18n::s("在另一台", "Elsewhere"),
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
    /// Only sessions not opened for at least this long (ms).
    pub idle_ms: Option<i64>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub sort_size: bool,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;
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
CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY, name TEXT NOT NULL, os TEXT NOT NULL, updated INTEGER NOT NULL, sessions INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS requests(id TEXT PRIMARY KEY, kind TEXT NOT NULL, payload TEXT NOT NULL, summary TEXT NOT NULL,
  created INTEGER NOT NULL, status TEXT NOT NULL, result TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS kv(k TEXT PRIMARY KEY, v TEXT NOT NULL);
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
        },
        size: r.get::<_, i64>(16)? as u64,
        mtime: r.get(17)?,
        files: r.get::<_, i64>(18)? as u32,
        fingerprint: r.get(19)?,
        snapshot: r.get(20)?,
        backed_up: r.get(21)?,
        archived_at: r.get(22)?,
    })
}

pub fn session_key(root: &str, id: &str) -> String {
    format!("{root}:{id}")
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Index { conn })
    }

    pub fn open_memory() -> Result<Index> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Index { conn })
    }

    // ---------- kv ----------
    pub fn kv_get(&self, k: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT v FROM kv WHERE k=?", [k], |r| r.get(0)).optional()?)
    }
    pub fn kv_set(&self, k: &str, v: &str) -> Result<()> {
        self.conn.execute("INSERT INTO kv(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v", [k, v])?;
        Ok(())
    }

    // ---------- chunks & packs ----------
    pub fn has_chunk(&self, hash: &str) -> Result<bool> {
        Ok(self.conn.query_row("SELECT 1 FROM chunks WHERE hash=?", [hash], |_| Ok(())).optional()?.is_some())
    }
    pub fn chunk(&self, hash: &str) -> Result<Option<(String, u64, u64)>> {
        Ok(self
            .conn
            .query_row("SELECT pack, off, len FROM chunks WHERE hash=?", [hash], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64))
            })
            .optional()?)
    }
    pub fn add_pack(&self, id: &str, bytes: u64, raw: u64, device: &str, entries: &[(String, u64, u64)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO packs(id, bytes, raw, device, created) VALUES(?,?,?,?,?)",
            params![id, bytes as i64, raw as i64, device, crate::util::now_ms()],
        )?;
        {
            let mut st = tx.prepare("INSERT OR IGNORE INTO chunks(hash, pack, off, len) VALUES(?,?,?,?)")?;
            for (h, off, len) in entries {
                st.execute(params![h, id, *off as i64, *len as i64])?;
            }
        }
        tx.commit()?;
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
    pub fn remove_pack(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM chunks WHERE pack=?", [id])?;
        self.conn.execute("DELETE FROM packs WHERE id=?", [id])?;
        Ok(())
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
            "SELECT id, device, root, agent, session_id, created, size, fingerprint, reason, pinned, turns FROM snapshots WHERE root=? AND session_id=? ORDER BY created DESC",
            &[&root, &session_id],
        )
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
        let like = format!("{}%", prefix.replace('%', "").replace('_', "\\_"));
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

    pub fn set_meta(&self, key: &str, m: &Meta, meta_fp: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE sessions SET title=?2, project=?3, model=?4, account=?5, provider=?6, origin=?7, turns=?8,
             first_user=?9, last_reply=?10, started=?11, meta_fp=COALESCE(?12, meta_fp) WHERE key=?1",
            params![
                key, m.title, m.project, m.model, m.account, m.provider, m.origin, m.turns as i64, m.first_user, m.last_reply,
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

    pub fn set_backed_up(&self, key: &str, snapshot: &str, at: i64) -> Result<()> {
        self.conn.execute("UPDATE sessions SET snapshot=?2, backed_up=?3 WHERE key=?1", params![key, snapshot, at])?;
        Ok(())
    }

    pub fn local_keys(&self, device: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT key FROM sessions WHERE state='local' AND device=?")?;
        let rows = st.query_map([device], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn remove_session(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sessions WHERE key=?", [key])?;
        self.conn.execute("DELETE FROM fts WHERE key=?", [key])?;
        Ok(())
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
        let total: i64 =
            self.conn.query_row(&format!("SELECT COUNT(*) FROM sessions WHERE {where_sql}"), params.as_slice(), |r| r.get(0))?;
        let order = if f.sort_size { "size DESC" } else { "mtime DESC" };
        let limit = f.limit.map(|l| format!(" LIMIT {} OFFSET {}", l, f.offset)).unwrap_or_default();
        let mut st = self.conn.prepare(&format!("SELECT {SESSION_COLS} FROM sessions WHERE {where_sql} ORDER BY {order}{limit}"))?;
        let rows = st.query_map(params.as_slice(), row_to_session)?;
        Ok((rows.collect::<Result<_, _>>()?, total as usize))
    }

    pub fn set_text(&self, key: &str, title: &str, body: &str) -> Result<()> {
        self.conn.execute("DELETE FROM fts WHERE key=?", [key])?;
        self.conn.execute("INSERT INTO fts(key, title, body) VALUES(?,?,?)", [key, title, body])?;
        Ok(())
    }

    pub fn has_text(&self, key: &str) -> Result<bool> {
        Ok(self.conn.query_row("SELECT 1 FROM fts WHERE key=? LIMIT 1", [key], |_| Ok(())).optional()?.is_some())
    }

    /// A short snippet around the first match.
    pub fn snippet(&self, key: &str, q: &str) -> Result<String> {
        let body: Option<String> = self.conn.query_row("SELECT body FROM fts WHERE key=?", [key], |r| r.get(0)).optional()?;
        let Some(body) = body else { return Ok(String::new()) };
        let lower = body.to_lowercase();
        let ql = q.to_lowercase();
        if let Some(pos) = lower.find(&ql) {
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
        Ok(self.requests(false)?.into_iter().find(|r| r.id == id || r.id.starts_with(id)))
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
}
