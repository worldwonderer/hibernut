//! Which old sessions are archived, and what became of each one.
//!
//! Every way to archive (the CLI, its dry run, `sessions --can-archive`, the
//! web preview and batch, MCP, the scheduler) picks sessions with
//! `Engine::select_archive`, so they all agree. `Engine::archive` then does the
//! work on the keys it's given and checks each again right before removing
//! anything.

use crate::agents::AgentKind;
use crate::engine::{ArchiveMode, Engine, Progress, SyncReport};
use crate::index::{Filter, SessionRow, State};
use crate::util::now_ms;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashSet;

/// Why a session wasn't archived. The first five are fine; the rest are failures.
pub const IN_USE: &str = "in_use";
pub const GRACE: &str = "grace";
pub const ALREADY: &str = "already_archived";
pub const NOT_HERE: &str = "not_here";
pub const NOT_FOUND: &str = "not_found";
/// Used again since it was picked, so it doesn't count as old any more.
pub const NOT_OLD: &str = "not_old";
/// A session that stays here goes on from it, see `Engine::still_needed`.
pub const NEEDED: &str = "needed_by_fork";
pub const DISK_FULL: &str = "disk_full";
pub const UNREACHABLE: &str = "destination_unreachable";
pub const VERIFY_FAILED: &str = "verify_failed";
pub const CHANGED: &str = "changed_meanwhile";
/// Archiving or restoring it was cut short before and isn't settled yet, so its
/// files may be set aside, or on a drive that is away.
pub const UNFINISHED: &str = "unfinished";
pub const OTHER: &str = "other";
/// Not of a session but of a request: a session named in it contradicts one of its filters.
pub const FILTER_CONFLICT: &str = "filter_conflict";
/// Not of archiving but of reading: the text is in a format only the tool knows.
pub const OLD_FORMAT: &str = "old_format";
/// Nor this one: nothing was said in it.
pub const NO_MESSAGES: &str = "no_messages";

/// An error that knows which of the codes above it is.
#[derive(Debug)]
pub struct Why {
    pub code: &'static str,
    msg: String,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for Why {}

pub fn why(code: &'static str, msg: impl Into<String>) -> anyhow::Error {
    Why { code, msg: msg.into() }.into()
}

pub fn in_use_error() -> std::io::Error {
    std::io::Error::other(Why { code: IN_USE, msg: crate::t!("正在使用中，先跳过", "In use; skipped") })
}

/// Of a session that isn't being used but is open in a terminal or an app.
pub fn open_text() -> String {
    crate::t!("这个会话正在工具中打开，请先在那里关闭它", "This session is open in its tool. Close it there first")
}

/// Which code an error is, from what caused it.
pub fn code_of(e: &anyhow::Error) -> &'static str {
    for c in e.chain() {
        if let Some(w) = c.downcast_ref::<Why>() {
            return w.code;
        }
        if let Some(k) = c.downcast_ref::<crate::crypto::KeyError>() {
            return k.code();
        }
        if let Some(io) = c.downcast_ref::<std::io::Error>() {
            if let Some(w) = io.get_ref().and_then(|i| i.downcast_ref::<Why>()) {
                return w.code;
            }
        }
        if says_full(c) {
            return DISK_FULL;
        }
    }
    OTHER
}

/// The system's own word that a disk is full.
fn says_full(e: &(dyn std::error::Error + 'static)) -> bool {
    if let Some(io) = e.downcast_ref::<std::io::Error>() {
        return matches!(io.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded);
    }
    matches!(e.downcast_ref::<rusqlite::Error>(), Some(rusqlite::Error::SqliteFailure(f, _)) if f.code == rusqlite::ErrorCode::DiskFull)
}

/// An error in words. For a full disk the system's are English and technical
/// ("os error 28", "Error code 13"), and somebody short of space is sure to
/// meet it, so that one says what to do instead.
pub fn plain(e: &anyhow::Error) -> String {
    let Some(at) = e.chain().position(says_full) else { return format!("{e:#}") };
    let before = e.chain().take(at).map(|c| format!("{c}: ")).collect::<String>();
    before + &crate::t!("磁盘空间不够。清空废纸篓或删掉一些大文件，再试一次。", "The disk is full. Empty the trash or delete some large files, then try again.")
}

/// A session that stayed as it was, and why.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ArchiveItem {
    pub key: String,
    /// The tool's own session id.
    pub id: String,
    pub title: String,
    pub reason: String,
    pub code: &'static str,
    /// Only for `grace`: when it can be archived automatically again (ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protected_until: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
pub struct ArchiveReport {
    pub mode: ArchiveMode,
    pub dry_run: bool,
    /// Keys. In a dry run, those that would be archived.
    pub archived: Vec<String>,
    pub skipped_in_use: Vec<ArchiveItem>,
    /// Restored a moment ago, so left alone for now.
    pub skipped_grace: Vec<ArchiveItem>,
    /// Nothing to do for these: already archived, or not on this computer.
    pub skipped: Vec<ArchiveItem>,
    pub failed: Vec<ArchiveItem>,
    /// Bytes brought back to this computer (moved-out sessions kept here again).
    pub fetched: u64,
    /// Net space given back on this computer: `originals_removed_bytes` minus
    /// `store_growth_bytes`, plus what moving out archived sessions gave back.
    pub freed: u64,
    pub originals_removed_bytes: u64,
    /// How much hibernut's own store on this computer grew by.
    pub store_growth_bytes: u64,
}

impl ArchiveReport {
    pub fn add(&mut self, item: ArchiveItem) {
        match item.code {
            IN_USE => &mut self.skipped_in_use,
            GRACE => &mut self.skipped_grace,
            ALREADY | NOT_HERE | NOT_FOUND | NOT_OLD | NEEDED => &mut self.skipped,
            _ => &mut self.failed,
        }
        .push(item);
    }

    /// Every session that was left alone or failed, failures first.
    pub fn not_archived(&self) -> impl Iterator<Item = &ArchiveItem> {
        self.failed.iter().chain(&self.skipped_in_use).chain(&self.skipped_grace).chain(&self.skipped)
    }
}

/// Which sessions to archive. Everything given must hold; `limit` comes last.
#[derive(Debug, Default, Clone)]
pub struct ArchiveSelect {
    pub agent: Option<AgentKind>,
    pub device: Option<String>,
    pub account: Option<String>,
    pub query: Option<String>,
    /// This folder, or anything inside it.
    pub project: Option<String>,
    /// Not used for at least this long (ms).
    pub idle_ms: Option<i64>,
    /// Only these (keys or id prefixes).
    pub ids: Option<Vec<String>>,
    /// `ids` were ticked in a list some time ago, not named by the user just
    /// now: the grace period holds for them, and what no longer fits is
    /// reported rather than refused.
    pub batch: bool,
    pub limit: Option<usize>,
    pub sort_size: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct ArchiveSelection {
    /// In list order: most recently used first, or largest first.
    pub candidates: Vec<SessionRow>,
    pub skipped_in_use: Vec<ArchiveItem>,
    pub skipped_grace: Vec<ArchiveItem>,
    pub skipped: Vec<ArchiveItem>,
    /// How many there are before `limit`.
    pub total: usize,
}

impl ArchiveSelection {
    pub fn keys(&self) -> Vec<String> {
        self.candidates.iter().map(|r| r.key.clone()).collect()
    }
    pub fn bytes(&self) -> u64 {
        self.candidates.iter().map(|r| r.size).sum()
    }
    fn skip(&mut self, r: &SessionRow, code: &'static str, reason: String) {
        let it = ArchiveItem {
            key: r.key.clone(),
            id: r.session_id.clone(),
            title: r.meta.title.clone(),
            reason,
            code,
            protected_until: r.protected_until.filter(|_| code == GRACE),
        };
        match code {
            IN_USE => &mut self.skipped_in_use,
            GRACE => &mut self.skipped_grace,
            _ => &mut self.skipped,
        }
        .push(it);
    }
}

pub(crate) fn grace_text() -> String {
    crate::t!("刚刚恢复，暂不归档", "Just restored, so left alone for now")
}

/// `state`: how it is put away.
pub(crate) fn already_text(state: State) -> String {
    match state {
        State::Moved => crate::t!("已经移走了", "Already moved out"),
        _ => crate::t!("已经归档了", "Already archived"),
    }
}

pub(crate) fn needed_text() -> String {
    crate::t!("有较新的分叉会话还要用到它", "A newer fork still needs this conversation")
}

fn day_text(ms: i64) -> String {
    let days = ms / 86_400_000;
    if days > 0 && ms % 86_400_000 == 0 {
        return format!("{days}d");
    }
    if ms % 3_600_000 == 0 {
        return format!("{}h", ms / 3_600_000);
    }
    format!("{}m", ms / 60_000)
}

impl Engine {
    /// How long a session that was just put back is left alone (ms).
    pub fn grace_ms(&self) -> i64 {
        self.cfg.in_use_minutes.max(30) as i64 * 60_000
    }

    /// When a session's protection ends, if it's still protected.
    pub fn protected_until(&self, key: &str) -> Option<i64> {
        let woken = self.index.kv_get(&format!("woken:{key}")).ok().flatten()?.parse::<i64>().ok()?;
        self.protection(woken, now_ms())
    }

    /// `woken` in the future (the clock was set back) protects no longer than usual.
    fn protection(&self, woken: i64, now: i64) -> Option<i64> {
        Some(woken.min(now) + self.grace_ms()).filter(|t| *t > now)
    }

    /// Everything that is protected right now: key, until when.
    pub fn protected(&self) -> Result<std::collections::HashMap<String, i64>> {
        let now = now_ms();
        let all = self.index.kv_with("woken:")?;
        Ok(all.into_iter().filter_map(|(k, v)| Some((k["woken:".len()..].to_string(), self.protection(v.parse().ok()?, now)?))).collect())
    }

    /// Fill in `protected_until`.
    pub fn mark_protected(&self, rows: &mut [SessionRow]) -> Result<()> {
        let until = self.protected()?;
        for r in rows.iter_mut() {
            r.protected_until = until.get(&r.key).copied().filter(|_| r.state == State::Local);
        }
        Ok(())
    }

    /// The age that counts as old when none is given.
    pub fn default_idle_ms(&self) -> i64 {
        self.cfg.old_after_days.max(1) as i64 * 86_400_000
    }

    /// Pick the sessions to archive. Reads the index, so `scan` first.
    pub fn select_archive(&self, sel: &ArchiveSelect) -> Result<ArchiveSelection> {
        let mut out = ArchiveSelection::default();
        let in_use = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        let me = self.cfg.device_id.as_str();
        let in_project = |r: &SessionRow| sel.project.as_deref().is_none_or(|p| crate::repoint::map_path(&r.meta.project, p, p).is_some());
        if sel.ids.is_none() {
            if sel.device.as_deref().is_some_and(|d| d != me) {
                // Only what is on this computer can be archived here.
                return Ok(out);
            }
            let f = Filter {
                agent: sel.agent,
                states: vec![State::Local],
                device: Some(me.to_string()),
                account: sel.account.clone(),
                query: sel.query.clone(),
                idle_ms: sel.idle_ms,
                sort_size: sel.sort_size,
                ..Default::default()
            };
            let mut rows = self.index.list_sessions(&f)?.0;
            self.mark_protected(&mut rows)?;
            let open = self.open_in_tool();
            for r in rows.into_iter().filter(in_project) {
                if r.mtime >= in_use {
                    out.skip(&r, IN_USE, crate::t!("正在使用", "In use"));
                } else if open.contains(&r.key) {
                    out.skip(&r, IN_USE, open_text());
                } else if r.protected_until.is_some() {
                    out.skip(&r, GRACE, grace_text());
                } else {
                    out.candidates.push(r);
                }
            }
        } else {
            self.select_named(sel, in_use, &in_project, &mut out)?;
        }
        let held = self.still_needed(&out.keys())?;
        let (held, free): (Vec<_>, Vec<_>) = std::mem::take(&mut out.candidates).into_iter().partition(|r| held.contains(&r.key));
        out.candidates = free;
        held.iter().for_each(|r| out.skip(r, NEEDED, needed_text()));
        out.total = out.candidates.len();
        // One whose fork is past the limit waits like the fork does, and the
        // next in line takes its place.
        loop {
            let n = sel.limit.unwrap_or(usize::MAX).min(out.candidates.len());
            let held = self.still_needed(&out.keys()[..n])?;
            if held.is_empty() {
                out.candidates.truncate(n);
                return Ok(out);
            }
            out.candidates.retain(|r| !held.contains(&r.key));
        }
    }

    fn select_named(&self, sel: &ArchiveSelect, in_use: i64, in_project: &dyn Fn(&SessionRow) -> bool, out: &mut ArchiveSelection) -> Result<()> {
        // Searching needs the index; the other filters can be read off the row.
        let hits: Option<HashSet<String>> = match sel.query.as_deref().filter(|q| !q.trim().is_empty()) {
            Some(q) => Some(self.index.list_sessions(&Filter { query: Some(q.into()), ..Default::default() })?.0.into_iter().map(|r| r.key).collect()),
            None => None,
        };
        let cutoff = sel.idle_ms.map(|ms| now_ms() - ms);
        let mut rows: Vec<SessionRow> = vec![];
        for needle in sel.ids.iter().flatten() {
            let r = match self.index.session(needle)? {
                Some(r) => r,
                None if sel.batch => {
                    let gone = ArchiveItem { key: needle.clone(), id: needle.clone(), reason: crate::t!("找不到", "Not found"), code: NOT_FOUND, ..Default::default() };
                    out.skipped.push(gone);
                    continue;
                }
                None => self.resolve(needle)?,
            };
            if rows.iter().any(|o| o.key == r.key) {
                continue;
            }
            let clash = if sel.agent.is_some_and(|a| a != r.agent) {
                Some(format!("--agent {}", sel.agent.map(|a| a.slug()).unwrap_or_default()))
            } else if sel.device.as_ref().is_some_and(|d| *d != r.device) {
                Some(format!("--device {}", self.device_label(sel.device.as_deref().unwrap_or_default())))
            } else if sel.account.as_ref().is_some_and(|a| *a != r.meta.account && *a != r.meta.provider) {
                Some(format!("--account {}", sel.account.as_deref().unwrap_or_default()))
            } else if hits.as_ref().is_some_and(|h| !h.contains(&r.key)) {
                Some(format!("--query {}", sel.query.as_deref().unwrap_or_default()))
            } else if !in_project(&r) {
                Some(format!("--project {}", sel.project.as_deref().unwrap_or_default()))
            } else if cutoff.is_some_and(|c| r.mtime >= c) && !(sel.batch && r.mtime >= in_use) {
                Some(format!("--older-than {}", day_text(sel.idle_ms.unwrap_or_default())))
            } else {
                None
            };
            match clash {
                Some(filter) if !sel.batch => return Err(why(
                    FILTER_CONFLICT,
                    crate::t!("会话 {needle}（{}）不符合 {filter}，没有归档任何会话。请去掉这个会话或这个筛选条件。", "Session {needle} ({}) doesn't match {filter}, so nothing was archived. Drop the session or the filter.", crate::util::short(&r.meta.title, 60)),
                )),
                Some(_) => out.skip(&r, NOT_OLD, crate::t!("刚刚用过或有变化，不再符合条件", "Used or changed since, so it no longer qualifies")),
                None => rows.push(r),
            }
        }
        self.mark_protected(&mut rows)?;
        let open = self.open_in_tool();
        for r in rows {
            let local = r.state == State::Local && r.device == self.cfg.device_id;
            if !local && sel.batch {
                // Another window may have archived it.
                let here = r.device == self.cfg.device_id && matches!(r.state, State::Archived | State::Moved);
                let (code, reason) = if here { (ALREADY, crate::t!("已经归档了", "Already archived")) } else { (NOT_HERE, crate::t!("不在本机", "Not on this computer")) };
                out.skip(&r, code, reason);
            } else if local && r.mtime >= in_use {
                out.skip(&r, IN_USE, crate::t!("正在使用", "In use"));
            } else if local && open.contains(&r.key) {
                out.skip(&r, IN_USE, open_text());
            } else if sel.batch && r.protected_until.is_some() {
                out.skip(&r, GRACE, grace_text());
            } else {
                out.candidates.push(r);
            }
        }
        if sel.sort_size {
            out.candidates.sort_by_key(|r| std::cmp::Reverse(r.size));
        }
        Ok(())
    }

    /// Pick and archive in one go. What was left out is in the report too.
    pub fn archive_selected(&mut self, sel: &ArchiveSelect, mode: ArchiveMode, dry_run: bool, progress: Progress) -> Result<ArchiveReport> {
        // Decide from what's on disk right now, not a stale index.
        self.scan(progress)?;
        let picked = self.select_archive(sel)?;
        let mut rep = self.archive_scanned(&picked.keys(), mode, dry_run, progress)?;
        for it in picked.skipped_in_use.into_iter().chain(picked.skipped_grace).chain(picked.skipped) {
            rep.add(it);
        }
        Ok(rep)
    }

    /// A line of a report about `key`.
    pub fn archive_item(&self, key: &str, code: &'static str, reason: impl Into<String>) -> ArchiveItem {
        let row = self.index.session(key).ok().flatten();
        let (id, title) = row.map(|r| (r.session_id, r.meta.title)).unwrap_or_else(|| (key.to_string(), String::new()));
        ArchiveItem { key: key.to_string(), id, title, reason: reason.into(), code, protected_until: self.protected_until(key).filter(|_| code == GRACE) }
    }

    /// The sessions of a plan, as the web preview and `--json` list them.
    pub fn archive_rows(&self, keys: &[String], mode: ArchiveMode) -> Result<Vec<serde_json::Value>> {
        let place = self.archive_place(mode);
        let ids = self.short_ids()?;
        let mut out = vec![];
        for k in keys {
            let Some(r) = self.index.session(k)? else { continue };
            out.push(serde_json::json!({
                "key": r.key,
                "id": r.session_id,
                "short_id": ids.of(&r.session_id),
                "title": r.meta.title,
                "project": r.meta.project,
                "project_name": r.meta.project_name(),
                "agent": r.agent,
                "mtime": r.mtime,
                "size": r.size,
                "state": r.state,
                "destination": place,
            }));
        }
        Ok(out)
    }

    /// Where archived sessions are kept in this mode, as people call it.
    pub fn archive_place(&self, mode: ArchiveMode) -> String {
        match mode {
            ArchiveMode::Keep => crate::t!("本机（已压缩）", "This computer (compressed)"),
            ArchiveMode::Move => self.cfg.destinations.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(crate::i18n::s("、", ", ")),
        }
    }
}

/// Backup locations that failed in a sync, as a sentence each.
pub fn sync_problems(reps: &[SyncReport]) -> Vec<String> {
    let said = |r: &SyncReport| r.error.as_ref().map(|e| crate::t!("{} 同步失败：{e}", "Sync to {} failed: {e}", r.destination));
    reps.iter().filter_map(said).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn errors_know_their_code() {
        let full = || std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(code_of(&anyhow::Error::new(full()).context("couldn't write packs/x")), DISK_FULL);
        assert_eq!(code_of(&anyhow::Error::new(in_use_error()).context("couldn't delete it")), IN_USE);
        assert_eq!(code_of(&why(VERIFY_FAILED, "bad").context("more")), VERIFY_FAILED);
        assert_eq!(code_of(&anyhow::anyhow!("no idea")), OTHER);
        let r: Result<()> = Err(std::io::Error::from(std::io::ErrorKind::NotFound)).context("gone");
        assert_eq!(code_of(&r.unwrap_err()), OTHER);
        #[cfg(unix)]
        assert_eq!(code_of(&std::io::Error::from_raw_os_error(28).into()), DISK_FULL);
    }

    #[test]
    fn a_full_disk_is_said_in_plain_words() {
        let io = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::StorageFull));
        let sqlite = anyhow::Error::new(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL), Some("database or disk is full".into())));
        for e in [io, sqlite] {
            assert_eq!(code_of(&e), DISK_FULL);
            let said = plain(&e);
            assert!(said == "The disk is full. Empty the trash or delete some large files, then try again." || said.starts_with("磁盘空间不够"), "{said}");
            assert_eq!(plain(&e.context("packs/x")), format!("packs/x: {said}"));
        }
        assert_eq!(plain(&anyhow::anyhow!("no idea").context("more")), "more: no idea");
    }

    #[test]
    fn ages_read_like_they_are_typed() {
        assert_eq!((day_text(30 * 86_400_000), day_text(5 * 3_600_000), day_text(90 * 60_000)), ("30d".into(), "5h".into(), "90m".into()));
    }
}
