//! The core: scan → back up → archive / restore → sync → prune.
//! Every front end (CLI, web UI, MCP, TUI, tray app) calls into this.

pub use crate::archive::{ArchiveItem, ArchiveReport, ArchiveSelect, ArchiveSelection};
use crate::archive::{self, code_of, why};
use crate::agents::{self, AgentKind, FileStat, Found, Meta, Root};
use crate::backend::{self, Backend, LocalBackend};
use crate::config::{Config, Paths, PutAwayMode};
use crate::crypto::{KeyError, Keys, WrappedKey};
use crate::index::{self, is_damaged, session_key, Filter, Index, SessionRow, SnapshotRow, State};
pub use crate::lock::FileLock;
use crate::store::{chunk_reader, pack_key, place_of, wrapped_key_in, DeviceInfo, FileEntry, Manifest, Packer, RepoInfo, Store, WRAPPED_KEY_FILE};
use crate::swap::{size_and_time, stamp_matches_stat, Stage, Stamp, Swap};
use crate::transcript::Parsed;
use crate::usage::{self, Source};
use crate::util::now_ms;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Progress callback: (stage, done, total, detail).
pub type Progress<'a> = &'a (dyn Fn(&str, usize, usize, &str) + Sync);

/// Bump when session parsing changes, so cached titles get refreshed.
const META_VERSION: &str = "7";

/// Notes in the index's `kv` about sessions being put away or woken.
const UNFINISHED: &str = "unfinished:";

/// In `kv`: titles kept from a backup, see `settle_title`.
const KEPT_TITLE: &str = "title:";

/// In `kv`: which Codex sessions here go on from which others, see `forks`.
const FORKS: &str = "forks";

/// In `kv`: a folder of Codex has been unreadable since before `FORKS` was
/// first noted, so what goes on in there from other sessions isn't known.
const FORKS_UNKNOWN: &str = "forks-unknown";

/// In `kv`: content of some sessions is gone from the backup.
const READ_AGAIN: &str = "read-again";

/// In `kv`: folders the last scan couldn't read.
const UNREAD: &str = "unread";

/// In `kv`: the index was made anew, see `IndexRebuilt`.
const REBUILT: &str = "index-rebuilt";

/// In `usage_files`, marks a hibernated snapshot (not a file) as read.
const USAGE_SNAPSHOT: &str = "@";

/// In the order they were started, so a request copied into a fork stays with
/// the session that made it. Codex has the time in the file's name.
fn in_order(sources: &mut [Source]) {
    sources.sort_by_cached_key(|s| match s.agent {
        AgentKind::Codex => (0, s.path.file_name().map(|n| n.to_os_string())),
        _ => {
            let created = std::fs::metadata(&s.path).and_then(|m| m.created()).ok();
            let ms = created.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
            (ms.unwrap_or(s.stat.mtime), None)
        }
    });
}

/// The first of the folders of a tool that couldn't be read.
fn first_unread(root: &Root, unread: Vec<(PathBuf, std::io::Error)>) -> Option<Unread> {
    let (path, e) = unread.into_iter().next()?;
    let error = (e.kind() != std::io::ErrorKind::PermissionDenied).then(|| e.to_string());
    Some(Unread { label: root.label.clone(), agent: root.agent, path, error })
}

fn usage_mark(row: &SessionRow) -> String {
    format!("{USAGE_SNAPSHOT}{}", row.snapshot)
}

pub fn no_progress(_: &str, _: usize, _: usize, _: &str) {}

pub struct Engine {
    pub paths: Paths,
    pub cfg: Config,
    pub index: Index,
    pub store: Store,
    /// The destinations `store` was opened with.
    connected: Vec<crate::config::Destination>,
}

#[derive(Debug, Default, Serialize)]
pub struct ScanReport {
    pub found: usize,
    pub changed: usize,
    pub gone: usize,
    /// What is in these is shown as it was before.
    pub unread: Vec<Unread>,
}

/// A tool's folder that is there but can't be read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unread {
    pub label: String,
    pub agent: AgentKind,
    pub path: PathBuf,
    /// None: permission denied.
    pub error: Option<String>,
}

impl Unread {
    pub fn text(&self) -> String {
        let why = self.error.as_deref().unwrap_or(crate::i18n::s("没有读取权限", "permission denied"));
        crate::t!("{}：无法读取文件夹（{why}）：{}", "{}: folder can't be read ({why}): {}", self.agent.name(), crate::util::tilde(&self.path))
    }
}

/// index.db was damaged or gone, and what's in the local store is back in it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexRebuilt {
    pub at: i64,
    /// Otherwise it was missing.
    pub damaged: bool,
    /// There were archived sessions or versions in the store.
    pub stored: bool,
    /// Versions of them that can't be read.
    pub unreadable: usize,
    /// Archived sessions that nobody could look for: a backup location was away.
    pub unchecked: usize,
}

impl IndexRebuilt {
    pub fn text(&self) -> String {
        let what = if self.damaged {
            crate::i18n::s("搜索索引已损坏，现已重建。", "The search index was damaged and has been rebuilt.")
        } else {
            crate::i18n::s("搜索索引不见了，现已重建。", "The search index was missing and has been rebuilt.")
        };
        let bad = match self.unreadable {
            0 if self.stored && self.unchecked == 0 => crate::t!("已归档的会话都完好。", " Your archived sessions are intact."),
            0 => String::new(),
            n => crate::t!("但有 {n} 个已保存的版本读不出来，请运行 hibernut verify 查看。", " But {n} saved version(s) can't be read. Run hibernut verify for details."),
        };
        let away = match self.unchecked {
            0 => String::new(),
            n => crate::t!("有 {n} 个已归档的会话没能检查，因为有备份位置没有连接。", " {n} archived session(s) couldn't be checked, because a backup location isn't connected."),
        };
        format!("{what}{bad}{away}")
    }
}

/// Claude Code deletes old sessions by itself.
#[derive(Debug, Clone, Serialize)]
pub struct ClaudeCleanup {
    /// Those not changed for this many days.
    pub days: u32,
    /// As hibernut is set up now, they may go before it has a copy.
    pub gap: bool,
    /// It would be early enough, but nothing is done until this is over:
    /// "paused", or "recovery_key" if that isn't confirmed as saved.
    pub held_by: Option<&'static str>,
    /// Archiving after this many days would be early enough.
    pub archive_days: Option<u32>,
    /// Where the number of days is set.
    pub settings: PathBuf,
}

#[derive(Debug, Default, Serialize)]
pub struct BackupReport {
    pub sessions: usize,
    pub snapshots: usize,
    pub unchanged: usize,
    pub new_bytes: u64,
    pub stored_bytes: u64,
    pub failed: Vec<(String, String)>,
    /// The code of each of `failed`, see `archive::code_of`.
    #[serde(skip)]
    pub failed_codes: Vec<&'static str>,
}

/// What to do with old sessions' original files.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveMode {
    /// 收起: keep a compressed copy on this computer.
    #[default]
    Keep,
    /// 移走: keep it only in the backup destinations.
    Move,
}

#[derive(Debug, Default, Serialize)]
pub struct DeleteReport {
    pub deleted: Vec<String>,
    /// Space given back on this computer (originals and local backup data).
    pub freed: u64,
    pub skipped_in_use: Vec<String>,
    pub skipped_other: Vec<(String, String)>,
    /// Backup locations that couldn't be synced: what is there of these goes at
    /// the next sync that works.
    pub not_synced: Vec<String>,
}

/// Largest batch of originals handled at once by 收起 / 移走, so the extra
/// space needed in between stays small.
const BATCH_MAX: u64 = 2 << 30;

#[derive(Debug, Default, Clone)]
pub struct RestoreOpts {
    pub snapshot: Option<String>,
    /// Re-point the project path: (old prefix, new prefix).
    pub map: Option<(String, String)>,
    /// The project is in this folder now. Like `map`, from wherever it was.
    pub project_dir: Option<String>,
    /// Save as a new session (new id) instead of putting the original back.
    pub as_new: bool,
    /// Overwrite a different version already on disk (it is backed up first).
    pub force: bool,
    pub dry_run: bool,
}

/// A session that came back because the one asked for goes on from it.
#[derive(Debug, Clone, Serialize)]
pub struct AlsoRestored {
    pub key: String,
    pub title: String,
}

/// What was put back, and where. The receipt every front end shows.
#[derive(Debug, Clone, Serialize)]
pub struct RestoreReport {
    pub key: String,
    pub session_id: String,
    pub agent: AgentKind,
    pub title: String,
    pub project: String,
    /// Command to go on with it, if its tool has one.
    pub resume: Option<String>,
    /// The file that holds the conversation, and the folder it's in.
    pub path: String,
    pub dir: String,
    /// Files written, and their size in the backup.
    pub files: usize,
    pub bytes: u64,
    /// Files that were there already, with the same content.
    pub skipped_same: usize,
    /// Every file on disk was read back and has the content that was backed up.
    pub verified: bool,
    /// blake3 of the file at `path`.
    pub hash: Option<String>,
    /// Automatic and batch archiving leave it alone until then (ms).
    pub protected_until: Option<i64>,
    /// So old that Claude Code will delete it again: it does after this many
    /// days without a change.
    pub cleanup_days: Option<u32>,
    /// It was here all along; nothing was written.
    pub already_local: bool,
    pub woken: bool,
    pub dry_run: bool,
    /// Archived sessions it goes on from, put back with it.
    pub also_restored: Vec<AlsoRestored>,
}

impl RestoreReport {
    /// `also_restored` in words. None if there are none.
    pub fn also_text(&self) -> Option<String> {
        let titles: Vec<String> = self.also_restored.iter().map(|a| crate::util::short(&a.title, 60)).collect();
        let titles = titles.join(crate::i18n::s("」「", "”, “"));
        (!titles.is_empty()).then(|| crate::t!("它接着「{titles}」往下聊，所以那个会话也一起恢复。", "It continues from “{titles}”, which is restored along with it."))
    }

    /// The same, but only what would happen: nothing was written or checked.
    pub fn planned(self) -> Self {
        Self { verified: false, hash: None, protected_until: None, dry_run: true, ..self }
    }
}

/// The total of the usage page's "30d": the last 30 local days, today included.
#[derive(Debug, Default, Clone, Serialize)]
pub struct MonthUsage {
    #[serde(flatten)]
    pub period: usage::Period,
    pub tokens: u64,
    #[serde(flatten)]
    pub sum: usage::Sum,
    pub hit_rate: f64,
    pub ready: bool,
}

/// All session ids, sorted.
pub struct ShortIds(Vec<String>);

impl ShortIds {
    /// The first 8 characters of an id, or more if another one starts the same:
    /// Codex ids do when they were made within about a minute.
    pub fn of<'a>(&self, id: &'a str) -> &'a str {
        let at = self.0.partition_point(|o| o.as_str() < id);
        // In this order, the most similar ones are next to it.
        let near = self.0[at.saturating_sub(1)..].iter().take(3).filter(|o| *o != id);
        let same = near.map(|o| o.bytes().zip(id.bytes()).take_while(|(a, b)| a == b).count()).max().unwrap_or(0);
        &id[..id.ceil_char_boundary((same + 1).max(8))]
    }
}

/// Restore refused because the project folder is gone; the UI asks for a new one.
#[derive(Debug)]
pub struct PathGone {
    pub project: String,
}
impl std::fmt::Display for PathGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = crate::t!(
            "原来的项目目录不见了：{}。请用 --project-dir <新路径>（或 --map 旧路径=新路径）指定新目录。",
            "Original project folder not found: {}. Pass --project-dir <NEW_PATH> (or --map OLD=NEW) to point it to a new folder.",
            self.project
        );
        f.write_str(&msg)
    }
}
impl std::error::Error for PathGone {}

#[derive(Debug, Default, Serialize)]
pub struct SyncReport {
    pub destination: String,
    pub uploaded: usize,
    pub uploaded_bytes: u64,
    pub deleted: usize,
    pub imported_snapshots: usize,
    pub imported_packs: usize,
    /// Versions there whose list can't be read.
    pub damaged: usize,
    /// Versions there that only a newer hibernut can read.
    pub newer: usize,
    pub error: Option<String>,
    /// What kind of error: `destination_unreachable`, `disk_full` or `other`.
    pub code: Option<&'static str>,
}

/// Where the version a put-away session wakes from is.
#[derive(Debug, Default, Serialize)]
pub struct Copies {
    /// There is such a version, and it is known where each piece of it is, or
    /// was when that was last looked at.
    pub complete: bool,
    /// All of it is on this computer.
    pub here: bool,
    /// The destinations that had all of it when they were last synced.
    pub confirmed: Vec<String>,
    /// They had it too, but the last sync with them failed. A drive that isn't
    /// connected looks the same as one that was emptied.
    pub last_seen: Vec<String>,
    /// The others. They may have it, or part of it.
    pub unconfirmed: Vec<String>,
}

/// Whether a destination has the backup passphrase that was just set.
#[derive(Debug, Serialize)]
pub struct PassphraseReport {
    pub destination: String,
    pub error: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct PruneReport {
    pub snapshots_removed: usize,
    /// Without those whose copy stays (see `versions_of`).
    pub versions_removed: usize,
    pub packs_removed: usize,
    pub packs_rewritten: usize,
    pub bytes_freed: u64,
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct VerifyReport {
    /// Whether everything was read, and not only looked for.
    pub deep: bool,
    pub snapshots: usize,
    pub chunks_checked: usize,
    pub missing_chunks: usize,
    pub corrupt_chunks: usize,
    /// Damaged lists of versions that were written again.
    pub mended: usize,
    pub problems: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct AgentStat {
    pub agent: AgentKind,
    pub name: &'static str,
    pub sessions: u64,
    pub raw: u64,
    pub archivable: u64,
    pub archivable_bytes: u64,
    pub archived: u64,
    /// Sessions whose files are on this computer right now.
    pub here: u64,
    pub here_bytes: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Overview {
    pub sessions: u64,
    /// Sessions whose files are on this computer right now.
    pub here: u64,
    pub devices: u64,
    pub raw_bytes: u64,
    pub local_bytes: u64,
    pub stored_bytes: u64,
    pub stored_raw: u64,
    pub ratio: f64,
    pub archivable: u64,
    pub archivable_bytes: u64,
    /// As old, but left alone for now: just restored, or a fork needs them.
    pub archivable_held: u64,
    /// Compressed locally: count, original size.
    pub archived: u64,
    pub archived_bytes: u64,
    /// Offloaded to backup destination: count, original size.
    pub moved: u64,
    pub moved_bytes: u64,
    /// Butler headline numbers: put-away count & actual disk bytes freed on this machine.
    pub put_away_sessions: u64,
    pub freed_bytes: u64,
    pub put_away_ready_sessions: u64,
    pub put_away_ready_freed: u64,
    /// Onboarding & automatic Butler policy summary.
    pub onboarding_done: bool,
    pub onboarding_needed: bool,
    pub auto_backup: bool,
    pub auto_put_away_enabled: bool,
    pub auto_put_away_days: u32,
    pub put_away_mode: PutAwayMode,
    pub effective_put_away_mode: ArchiveMode,
    /// Lightweight 30-day usage summary for the Overview ledger hero card.
    pub month_usage: MonthUsage,
    /// What hibernut's own store takes on this computer.
    pub store_local_bytes: u64,
    /// Sample-based zstd ratio of sessions still on disk (0 = not known yet).
    pub ratio_estimate: f64,
    pub free_bytes: u64,
    pub archive_days: u32,
    pub agents: Vec<AgentStat>,
    pub last_backup: i64,
    pub recovery_key_saved: bool,
    pub destinations: Vec<DestStatus>,
    pub pending_requests: usize,
    pub device_name: String,
    pub paused: bool,
    /// Only if Claude Code is used here.
    pub claude_cleanup: Option<ClaudeCleanup>,
    pub unread: Vec<Unread>,
    pub index_rebuilt: Option<IndexRebuilt>,
}

#[derive(Debug, Default, Serialize, Clone)]
pub struct DestStatus {
    pub name: String,
    pub kind: String,
    pub last_sync: i64,
    pub error: String,
}

impl Engine {
    /// Open (and on first run, initialise) everything.
    pub fn open() -> Result<Engine> {
        Self::open_at(Paths::resolve()?)
    }

    pub fn open_at(paths: Paths) -> Result<Engine> {
        let mut e = Self::open_quick(paths)?;
        e.fill_new_index()?;
        Ok(e)
    }

    /// `open_at` for who can't wait: if the index was damaged or gone, it's
    /// empty until `open_at` or `reload` was called somewhere.
    pub(crate) fn open_quick(paths: Paths) -> Result<Engine> {
        crate::util::private_dir(&paths.data_dir)?;
        let mut cfg = Config::load_or_init(&paths)?;
        crate::i18n::set(&cfg.language);
        if agents::remember_folders(&mut cfg) {
            cfg.save(&paths)?;
        }
        let keys = match Keys::load(&paths.identity_file())? {
            Some(k) => k,
            None => {
                // Settings can outlive the data (on Linux they're elsewhere):
                // nobody has saved the key that is made now.
                if cfg.recovery_key_saved {
                    cfg.recovery_key_saved = false;
                    cfg.save(&paths)?;
                }
                let k = Keys::generate();
                k.save(&paths.identity_file())?;
                k
            }
        };
        let local: Box<dyn Backend> = Box::new(LocalBackend::new(paths.store_dir(), crate::i18n::s("本机", "this computer")));
        let mut remotes = vec![];
        for d in &cfg.destinations {
            match backend::open_destination(d) {
                Ok(b) => remotes.push(b),
                Err(e) => eprintln!("{}", crate::t!("{}：{e:#}", "{}: {e:#}", backend::unreachable_text(&d.name, d.kind.is_cloud()))),
            }
        }
        let store = Store::new(local, remotes, keys, cfg.compression_level)?;
        let index = match Index::open(&paths.index_db()) {
            Err(e) if is_damaged(&e) => {
                Self::replace_damaged(&paths)?;
                Index::open(&paths.index_db())?
            }
            r => r?,
        };
        index.upsert_device(&cfg.device_id, &cfg.device_name, std::env::consts::OS, now_ms())?;
        let connected = cfg.destinations.clone();
        Ok(Engine { paths, cfg, index, store, connected })
    }

    /// Pick up config changes made elsewhere. Destinations may have been
    /// added or removed, maybe by this engine itself, or the key replaced
    /// (`hibernut key recover`), or the index.
    pub fn reload(&mut self) -> Result<()> {
        self.reload_quick()?;
        self.fill_new_index()
    }

    /// `reload`, but see `open_quick`.
    pub(crate) fn reload_quick(&mut self) -> Result<()> {
        self.cfg = Config::load_or_init(&self.paths)?;
        if self.cfg.destinations != self.connected || !self.has_current_key() || !self.index.is_current(&self.paths.index_db()) {
            *self = Engine::open_quick(self.paths.clone())?;
        }
        Ok(())
    }

    // ----------------------------------------------------------------- index

    /// Put a damaged index aside, so that the next one to open it starts a new
    /// one. Nothing in this process should have it open: Windows can't move it then.
    pub(crate) fn replace_damaged(paths: &Paths) -> Result<()> {
        // Nobody may be at work with it, or be filling a new one.
        let _lock = alone_within(paths, 600)?;
        // Another process may have replaced it in the meantime.
        if index::check(&paths.index_db())? {
            return Ok(());
        }
        index::put_aside(&paths.index_db()).with_context(|| {
            crate::i18n::s(
                "搜索索引已损坏，但另一个程序正在使用它。请退出 hibernut 应用和后台服务，再试一次",
                "The search index is damaged, but another program is using it. Quit the hibernut app and its background service, then try again",
            )
        })
    }

    /// After an error: if SQLite found the index damaged, make a new one. Says
    /// whether it did, so that what failed can be tried again.
    pub fn mended(paths: &Paths, e: &anyhow::Error) -> Result<bool> {
        if !is_damaged(e) {
            return Ok(false);
        }
        Self::replace_damaged(paths)?;
        Self::open_at(paths.clone()).map(|_| true)
    }

    fn mend(&mut self) -> Result<()> {
        self.index = Index::open_memory()?;
        let done = Self::replace_damaged(&self.paths);
        // Also if that failed: most of a damaged one can still be read.
        *self = Self::open_at(self.paths.clone())?;
        done
    }

    /// Run `f`, and once more with a new index if this one turns out to be damaged.
    /// Not while this thread has the lock.
    pub(crate) fn with_whole_index<T>(&mut self, f: impl Fn(&mut Engine) -> Result<T>) -> Result<T> {
        match f(self) {
            Err(e) if is_damaged(&e) => match self.mend() {
                Ok(()) => f(self),
                Err(_) => Err(e),
            },
            r => r,
        }
    }

    /// An index that was just made knows nothing. Unless this is a first run,
    /// read the local store into it, and what can be saved of the damaged one.
    fn fill_new_index(&mut self) -> Result<()> {
        if !self.index.is_new()? {
            return Ok(());
        }
        let old = index::aside(&self.paths.index_db());
        let stored = |e: &Engine| -> Result<bool> { Ok(e.store.local.list("snapshots")?.iter().any(|k| !hidden(k))) };
        if !old.exists() && !stored(self)? {
            return self.index.not_new();
        }
        // Others wait until it's complete, also in this process.
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _lock = FileLock::acquire(&self.paths.lock_file())?;
        if !self.index.is_new()? {
            return Ok(());
        }
        let filled = (|| -> Result<IndexRebuilt> {
            let archived = if old.exists() {
                self.index.salvage(&old, &[UNFINISHED, KEPT_TITLE, FORKS, "woken:", "last_backup", crate::recall::PAUSED])?
            } else {
                HashMap::new()
            };
            // Before the scan looks at the files.
            self.recover_unfinished()?;
            self.reindex(&no_progress)?;
            let (unreadable, unchecked) = self.settle_put_away(&archived)?;
            // Only the index had the time of the last backup.
            let last = self.index.all_snapshots()?.into_iter().filter(|s| s.device == self.cfg.device_id).map(|s| s.created).max();
            if let (None, Some(t)) = (self.index.kv_get("last_backup")?, last) {
                self.index.kv_set("last_backup", &t.to_string())?;
            }
            Ok(IndexRebuilt { at: now_ms(), damaged: old.exists(), stored: stored(self)?, unreadable, unchecked })
        })();
        match filled {
            Ok(r) => {
                self.index.kv_set(REBUILT, &serde_json::to_string(&r)?)?;
                self.index.not_new()?;
                eprintln!("{}", r.text());
            }
            // Better than nothing, and tried again next time.
            Err(e) => eprintln!("{}", crate::t!("重建搜索索引时出错：{e:#}", "Couldn't rebuild all of the search index: {e:#}")),
        }
        Ok(())
    }

    /// The store doesn't say where a session is. One that was put away here has
    /// a protected version, and its packs are here or not. Another one is still
    /// here, unless its files are gone. Returns how many versions can't be read,
    /// and how many may be in a location that's away.
    fn settle_put_away(&self, archived: &HashMap<String, i64>) -> Result<(usize, usize)> {
        let (mut bad, mut away) = (0, 0);
        for k in self.store.local.list("snapshots")? {
            if !hidden(&k) && !self.index.has_snapshot(id_of(&k))? && !self.index.is_deleted(id_of(&k))? {
                bad += 1;
            }
        }
        let all_at_hand = self.all_at_hand();
        let unread = self.unread();
        let f = Filter { states: vec![State::Gone], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for row in self.index.list_sessions(&f)?.0 {
            let Some(s) = self.put_away_snapshot(&row)?.filter(|s| s.device == self.cfg.device_id) else { continue };
            if !s.pinned {
                // In a folder that can't be read nobody knows. A scan that can
                // read it tells.
                if unread.iter().any(|u| u.label == row.root) && self.out_of_sight(&self.manifest(&s.id)?) {
                    self.index.set_state(&row.key, State::Local)?;
                }
                continue;
            }
            let m = self.manifest(&s.id)?;
            // What isn't known here may be in a location that's away.
            let whole = self.check_complete(&m).is_ok();
            let here = whole && self.packs_of(&m)?.iter().all(|p| self.store.pack_is_local(p));
            bad += (!here && (self.cfg.destinations.is_empty() || !whole && all_at_hand)) as usize;
            away += (!whole && !all_at_hand) as usize;
            if !here && self.cfg.destinations.is_empty() {
                continue;
            }
            self.index.set_state(&row.key, if here { State::Archived } else { State::Moved })?;
            self.index.set_archived_at(&row.key, archived.get(&row.key).copied().unwrap_or(row.backed_up))?;
        }
        Ok((bad, away))
    }

    /// Whether nobody can tell if the files of this version are here.
    fn out_of_sight(&self, m: &Manifest) -> bool {
        use std::io::ErrorKind::{NotADirectory, NotFound};
        let Some(root) = self.root(&m.root) else { return false };
        m.files.iter().any(|f| std::fs::symlink_metadata(root.path.join(&f.stat.rel)).is_err_and(|e| !matches!(e.kind(), NotFound | NotADirectory)))
    }

    /// Nothing may be changed going by an index that isn't used any more.
    fn ensure_current_index(&self) -> Result<()> {
        anyhow::ensure!(self.index.is_current(&self.paths.index_db()), "{}", crate::i18n::s("搜索索引刚刚重建过，请重试", "The search index has just been rebuilt. Try again."));
        Ok(())
    }

    /// Set up this computer with an existing recovery key (new computer /
    /// reinstall). Whoever types it in has it saved.
    pub fn recover(paths: &Paths, recovery_key: &str) -> Result<()> {
        let keys = Keys::from_recovery_key(recovery_key)?;
        crate::util::private_dir(&paths.data_dir)?;
        let _lock = alone(paths)?;
        let existing = Keys::load(&paths.identity_file())?;
        if existing.is_none_or(|k| k.public_key() != keys.public_key()) {
            let store = paths.store_dir();
            let info: Option<RepoInfo> = std::fs::read(store.join("hibernut.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
            // Only the key file was lost: then this is the store's own key.
            if info.as_ref().is_none_or(|i| i.public_key != keys.public_key()) {
                anyhow::ensure!(
                    !store.join("hibernut.json").exists() || !store.join("packs").exists(),
                    "{}",
                    crate::t!(
                        "这台电脑已有另一把恢复密钥的备份（{}）。请先把该目录挪走或改名，再恢复。",
                        "This computer already has a backup made with a different recovery key ({}). Rename or remove that folder before recovering.",
                        store.display()
                    )
                );
                leave_old_key(&store);
            }
            keys.save(&paths.identity_file())?;
        }
        let mut cfg = Config::load_or_init(paths)?;
        cfg.recovery_key_saved = true;
        cfg.save(paths)
    }

    /// Start using a backup location. New backups need a backup passphrase,
    /// unless one is set already. If there are backups made with another key
    /// (this is a new or reinstalled computer), theirs is needed, and this
    /// computer switches to their key so that they open here: true then.
    /// If it fails, nothing has changed, here or there. See `KeyError`.
    pub fn add_destination(&mut self, d: crate::config::Destination, passphrase: Option<&str>) -> Result<bool> {
        self.ensure_new_place(&d)?;
        let remote = backend::open_destination(&d)?;
        let remote = remote.as_ref();
        // Only looks. A wrong passphrase is found out before anything is written.
        let (keys, wrapped) = self.key_for(remote, d.kind.is_cloud(), passphrase)?;
        let folder = match &d.kind {
            crate::config::DestinationKind::Folder { path } => Some(path.clone()),
            _ => None,
        };
        let store = folder.as_ref().map(|p| p.join("hibernut-store")).unwrap_or_default();
        let new_dirs: Vec<&Path> = store.ancestors().take_while(|p| !p.as_os_str().is_empty() && !p.exists()).collect();
        // What it held before of the files that `start_using` writes there.
        let mut before: Vec<(&str, Option<Vec<u8>>)> = vec![("hibernut-check", None)];
        let done = (|| -> Result<bool> {
            if let Some(p) = &folder {
                // The user's own folder, so with the usual permissions.
                std::fs::create_dir_all(p).with_context(|| crate::t!("无法使用 {}", "Can't use {}", p.display()))?;
            }
            // Joining only reads.
            for k in ["hibernut.json", "hibernut-place", WRAPPED_KEY_FILE].into_iter().filter(|_| keys.is_none()) {
                before.push((k, if remote.exists(k)? { Some(remote.get(k)?) } else { None }));
            }
            remote.put("hibernut-check", b"ok").context(crate::i18n::s("写入测试失败，请检查地址、账号和权限", "Write test failed. Check address, credentials, and permissions."))?;
            anyhow::ensure!(remote.get("hibernut-check")? == b"ok", "{}", crate::i18n::s("读回测试失败", "Read-back test failed"));
            remote.delete("hibernut-check")?;
            self.start_using(d, remote, keys, &wrapped)
        })();
        if done.is_err() {
            for (k, was) in before {
                let _ = match was {
                    Some(b) => remote.put(k, &b),
                    None => remote.delete(k),
                };
            }
            // Deepest first; one that isn't empty stays.
            for p in new_dirs {
                let _ = std::fs::remove_dir(p);
            }
        }
        done
    }

    /// The wrapped key a new backup location is used with, and the key itself
    /// if it isn't this computer's. Changes nothing.
    fn key_for(&self, remote: &dyn Backend, cloud: bool, passphrase: Option<&str>) -> Result<(Option<Keys>, WrappedKey)> {
        let passphrase = passphrase.filter(|p| !p.trim_end_matches(['\r', '\n']).is_empty());
        let unreachable = || backend::unreachable_text(&remote.label(), cloud);
        let there = wrapped_key_in(remote).with_context(unreachable)?;
        // Without `hibernut.json`, a wrapped key still tells whose backups they are.
        let owner = match remote.exists("hibernut.json").with_context(unreachable)? {
            true => Some(serde_json::from_slice::<RepoInfo>(&remote.get("hibernut.json")?)?.public_key),
            false => there.as_ref().map(|w| w.public_key.clone()),
        };
        if let Some(owner) = owner.filter(|o| *o != self.store.keys().public_key()) {
            self.check_no_backups(remote)?;
            let wrapped = there.filter(|w| w.public_key == owner).context(KeyError::NoWrappedKey)?;
            let keys = wrapped.open(passphrase.context(KeyError::PassphraseExisting)?)?;
            return Ok((Some(keys), wrapped));
        }
        let mine = self.wrapped_key();
        let there = there.filter(|t| t.is_of(self.store.keys()) && mine.as_ref().is_none_or(|m| t.newer_than(m)));
        let wrapped = match (there.or(mine), passphrase) {
            (Some(w), None) => w,
            // Not needed, but a different one mustn't go unnoticed.
            (Some(w), Some(p)) => w.open(p).map(|_| w)?,
            (None, Some(p)) => WrappedKey::new(self.store.keys(), p, now_ms())?,
            (None, None) => bail!(KeyError::PassphraseNew),
        };
        Ok((None, wrapped))
    }

    fn ensure_new_place(&self, d: &crate::config::Destination) -> Result<()> {
        let name = &d.name;
        anyhow::ensure!(!self.cfg.destinations.iter().any(|o| o.name == *name), "{}", crate::t!("已有叫 {name} 的备份位置，请换个名字", "Backup location {name} already exists. Pick another name."));
        // The same place under two names would look like two copies.
        if let Some(o) = self.cfg.destinations.iter().find(|o| same_place(&o.kind, &d.kind)) {
            bail!("{}", crate::t!("这里已经是备份位置「{}」了，不用重复添加", "This place is already in use as backup location “{}”", o.name));
        }
        Ok(())
    }

    /// The part of `add_destination` that changes things here.
    fn start_using(&mut self, d: crate::config::Destination, remote: &dyn Backend, keys: Option<Keys>, wrapped: &WrappedKey) -> Result<bool> {
        let joined = keys.is_some();
        let _lock = if joined { Some(alone(&self.paths)?) } else { None };
        // Typing the passphrase takes a while. What was changed elsewhere
        // meanwhile mustn't be undone by saving the settings below.
        self.ensure_current_key()?;
        self.cfg = Config::load_or_init(&self.paths)?;
        self.ensure_new_place(&d)?;
        if joined {
            // Another process may have backed up since `key_for`.
            self.check_no_backups(remote)?;
        } else {
            self.store.check_remote(remote)?;
            if wrapped_key_in(remote)?.as_ref() != Some(wrapped) {
                remote.put(WRAPPED_KEY_FILE, &wrapped.to_bytes()?)?;
            }
            // Again: a slow location may have taken a while too.
            self.ensure_current_key()?;
            self.cfg = Config::load_or_init(&self.paths)?;
            self.ensure_new_place(&d)?;
        }
        self.forget_destination(&d.name)?;
        let (old_cfg, old_wrapped) = (self.cfg.clone(), std::fs::read(self.paths.wrapped_key_file()).ok());
        let opened = (|| -> Result<Engine> {
            if let Some(k) = &keys {
                crate::util::write_atomic(&self.paths.wrapped_key_file(), &wrapped.to_bytes()?)?;
                // In this order: without `hibernut.json`, the store goes with
                // whichever key is there.
                leave_old_key(&self.paths.store_dir());
                k.save(&self.paths.identity_file())?;
                // It was the old key that was saved.
                self.cfg.recovery_key_saved = false;
            } else {
                self.keep_wrapped_key(wrapped)?;
            }
            self.cfg.destinations.push(d);
            self.save_config()?;
            Engine::open_at(self.paths.clone())
        })();
        match opened {
            Ok(e) => {
                // From here on, `hibernut.json` missing there means that it's away.
                if remote.exists("hibernut.json").unwrap_or(false) {
                    let _ = e.index.kv_set(&format!("added:{}", remote.label()), "1");
                }
                *self = e
            }
            Err(e) => {
                self.cfg = old_cfg;
                let _ = self.save_config();
                if joined {
                    let _ = self.store.keys().save(&self.paths.identity_file());
                }
                let _ = match old_wrapped {
                    Some(b) => crate::util::write_atomic(&self.paths.wrapped_key_file(), &b),
                    None => std::fs::remove_file(self.paths.wrapped_key_file()),
                };
                return Err(e);
            }
        }
        Ok(joined)
    }

    /// This computer has no backups of its own yet, here or elsewhere, so it can
    /// switch to the key of others.
    fn check_no_backups(&self, remote: &dyn Backend) -> Result<()> {
        let has_packs = std::fs::read_dir(self.paths.store_dir().join("packs"))
            .map(|d| d.flatten().any(|e| std::fs::read_dir(e.path()).map(|mut f| f.next().is_some()).unwrap_or(true)))
            .unwrap_or(false);
        anyhow::ensure!(
            !has_packs && self.cfg.destinations.is_empty() && self.index.all_snapshots()?.is_empty(),
            "{}",
            crate::t!(
                "{} 里已有另一套备份，不能和本机现有的备份或已归档会话合并。请换一个空文件夹。",
                "{} already holds a different backup set and can't be merged with the backups or archived sessions on this computer. Pick an empty folder.",
                remote.label()
            )
        );
        Ok(())
    }

    /// This computer's copy of the wrapped key. None: no backup passphrase is set.
    fn wrapped_key(&self) -> Option<WrappedKey> {
        std::fs::read(self.paths.wrapped_key_file()).ok().and_then(|b| WrappedKey::parse(&b)).filter(|w| w.is_of(self.store.keys()))
    }

    /// Keep a wrapped key here, unless there is a newer one by now.
    fn keep_wrapped_key(&self, w: &WrappedKey) -> Result<()> {
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.wrapped_key().is_none_or(|m| w.newer_than(&m)) {
            crate::util::write_atomic(&self.paths.wrapped_key_file(), &w.to_bytes()?)?;
        }
        Ok(())
    }

    /// Whether a backup passphrase is set.
    pub fn passphrase_set(&self) -> bool {
        self.wrapped_key().is_some()
    }

    /// Set or change the backup passphrase. Every destination gets it; one that
    /// can't be reached now (it has an error) does at the next sync.
    pub fn set_passphrase(&mut self, passphrase: &str) -> Result<Vec<PassphraseReport>> {
        crate::crypto::check_length(passphrase)?;
        // Newer than any there is, whatever the clocks of the computers say.
        let there = self.store.remotes.iter().filter_map(|r| wrapped_key_in(r.as_ref()).ok().flatten());
        let last = there.filter(|w| w.is_of(self.store.keys())).chain(self.wrapped_key()).map(|w| w.updated).max();
        let wrapped = WrappedKey::new(self.store.keys(), passphrase, now_ms().max(last.unwrap_or(0).saturating_add(1)))?;
        self.keep_wrapped_key(&wrapped)?;
        let mut out = vec![];
        for d in &self.cfg.destinations {
            let done = match self.store.remotes.iter().find(|r| r.label() == d.name) {
                Some(r) => self.check_place(r.as_ref()).and_then(|()| self.share_key(r.as_ref())),
                None => Err(anyhow::anyhow!("{}", backend::unreachable_text(&d.name, d.kind.is_cloud()))),
            };
            out.push(PassphraseReport { destination: d.name.clone(), error: done.err().map(|e| format!("{e:#}")) });
        }
        Ok(out)
    }

    /// The newest wrapped key goes everywhere: a passphrase changed on another
    /// computer, or while this destination was away, gets to both sides.
    fn share_key(&self, remote: &dyn Backend) -> Result<()> {
        let mine = self.wrapped_key();
        match (mine, wrapped_key_in(remote)?.filter(|t| t.is_of(self.store.keys()))) {
            (mine, Some(there)) if mine.as_ref().is_none_or(|m| there.newer_than(m)) => self.keep_wrapped_key(&there),
            (Some(mine), there) if there.as_ref() != Some(&mine) => remote.put(WRAPPED_KEY_FILE, &mine.to_bytes()?),
            _ => Ok(()),
        }
    }

    /// Before originals go: if this computer is lost, only the recovery key or
    /// the backup passphrase opens what is left. `KeyError::RecoveryKeyUnconfirmed`
    /// if archiving these would remove any, and nobody has confirmed yet that
    /// the key is saved. Goes by the last scan.
    pub fn check_recovery_key(&self, keys: &[String]) -> Result<()> {
        if self.cfg.recovery_key_saved {
            return Ok(());
        }
        let in_use_cutoff = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        for k in keys {
            if self.index.session(k)?.is_some_and(|r| r.device == self.cfg.device_id && r.state == State::Local && r.mtime < in_use_cutoff) {
                bail!(KeyError::RecoveryKeyUnconfirmed);
            }
        }
        Ok(())
    }

    pub fn save_config(&self) -> Result<()> {
        self.cfg.save(&self.paths)
    }

    /// Resolve configured `PutAwayMode` against whether backup destinations exist.
    pub fn effective_put_away_mode(&self) -> ArchiveMode {
        match self.cfg.put_away_mode {
            PutAwayMode::Local => ArchiveMode::Keep,
            PutAwayMode::Auto => {
                if !self.cfg.destinations.is_empty() {
                    ArchiveMode::Move
                } else {
                    ArchiveMode::Keep
                }
            }
        }
    }

    /// One round of automatic work: back up, count tokens, archive old
    /// sessions, clean up now and then, sync. A step that fails is noted in
    /// `errors` and doesn't keep the others from running.
    pub fn run_scheduled(&mut self, do_prune: bool, progress: Progress) -> Result<serde_json::Value> {
        use serde_json::json;
        let _ = self.reload();
        if self.cfg.paused {
            return Ok(json!({"paused": true}));
        }
        let mut out = json!({});
        let mut errors = vec![];
        let mut failed = |step: &str, e: anyhow::Error| errors.push(json!({"step": step, "error": archive::plain(&e), "code": code_of(&e)}));
        let do_auto_backup = self.cfg.auto_backup && !self.cfg.destinations.is_empty() && !self.store.remotes.is_empty();
        if do_auto_backup {
            match self.with_whole_index(|e| e.backup(None, "auto", progress)) {
                Ok(r) => out["backup"] = serde_json::to_value(r)?,
                Err(e) => failed("backup", e),
            }
        } else if let Err(e) = self.scan(progress) {
            failed("scan", e);
        }
        let _ = self.scan_usage(progress);
        if self.cfg.onboarding_pending() {
            // The default number of days is only a suggestion until then.
            out["archive_skipped"] = json!(crate::scheduler::ONBOARDING);
        } else if let Some(days) = self.cfg.auto_archive_days {
            match self.archive_old(days, progress) {
                Ok(Some(r)) => out["archive"] = serde_json::to_value(r)?,
                Ok(None) => {}
                // Not a failure: backing up goes on without it.
                Err(e) if KeyError::of(&e) == Some(KeyError::RecoveryKeyUnconfirmed) => out["archive_skipped"] = json!(KeyError::RecoveryKeyUnconfirmed.code()),
                Err(e) => failed("archive", e),
            }
        }
        if do_prune {
            match self.prune(false, progress) {
                Ok(r) => out["prune"] = serde_json::to_value(r)?,
                Err(e) => failed("prune", e),
            }
        }
        if !self.cfg.destinations.is_empty() {
            match if do_auto_backup { self.sync_fully(progress) } else { self.sync(progress) } {
                Ok(r) => out["sync"] = serde_json::to_value(r)?,
                Err(e) => failed("sync", e),
            }
        }
        if !errors.is_empty() {
            out["errors"] = json!(errors);
        }
        Ok(out)
    }

    /// The scheduler's archiving, right after a scan. None: nothing is due.
    fn archive_old(&mut self, days: u32, progress: Progress) -> Result<Option<ArchiveReport>> {
        let sel = ArchiveSelect { idle_ms: Some(days.max(1) as i64 * 86_400_000), ..Default::default() };
        if self.select_archive(&sel)?.candidates.is_empty() {
            return Ok(None);
        }
        let mut mode = self.effective_put_away_mode();
        if mode == ArchiveMode::Move && self.store.remotes.is_empty() {
            mode = ArchiveMode::Keep;
        }
        self.archive_selected(&sel, mode, false, progress).map(Some)
    }

    pub fn roots(&self) -> Vec<Root> {
        agents::roots(&self.cfg)
    }

    pub fn root(&self, label: &str) -> Option<Root> {
        // Look up even if the agent is disabled, so restores still work.
        let mut all = self.cfg.clone();
        all.agents.claude = true;
        all.agents.codex = true;
        all.agents.agy = true;
        agents::roots(&all).into_iter().find(|r| r.label == label)
    }

    fn device(&self) -> &str {
        &self.cfg.device_id
    }

    // ------------------------------------------------------------------ scan

    /// Look at every enabled root and refresh the session list.
    pub fn scan(&mut self, progress: Progress) -> Result<ScanReport> {
        if !self.index.is_current(&self.paths.index_db()) {
            self.reload()?;
        }
        self.with_whole_index(|e| Ok(e.scan_found(progress)?.0))
    }

    /// `scan`, also handing back the sessions it found on disk.
    fn scan_found(&mut self, progress: Progress) -> Result<(ScanReport, Vec<(Root, Found)>)> {
        self.finish_interrupted()?;
        let mut rep = ScanReport::default();
        // Re-read titles etc. when the parsers improve.
        if self.index.kv_get("meta_version")?.as_deref() != Some(META_VERSION) {
            self.index.conn.execute("UPDATE sessions SET meta_fp=''", [])?;
            self.index.kv_set("meta_version", META_VERSION)?;
        }
        let mut seen: HashSet<String> = HashSet::new();
        let ctx = agents::DescribeCtx::default();
        // Sessions shown under the title from their backup, until the tool has one.
        let kept_titles: HashSet<String> = self.index.kv_with(KEPT_TITLE)?.into_iter().map(|(k, _)| k[KEPT_TITLE.len()..].to_string()).collect();
        let device = self.device().to_string();
        let roots = self.roots();
        // Walking the folders can take a while on a big machine; say so.
        progress("scan", 0, 0, "");
        let bg = crate::util::is_background();
        let names = agents::names::Names::load(&self.paths.folders_file());
        let per_root: Vec<agents::Listing> = std::thread::scope(|s| {
            let hs: Vec<_> = roots
                .iter()
                .map(|r| {
                    let names = &names;
                    s.spawn(move || {
                        crate::util::inherit_background(bg);
                        agents::look_with(r, names)
                    })
                })
                .collect();
            hs.into_iter()
                .map(|h| h.join().unwrap_or_else(|_| agents::Listing { unread: vec![(PathBuf::new(), std::io::Error::other("panic"))], ..Default::default() }))
                .collect()
        });
        let mut all_found: Vec<(Root, Found)> = vec![];
        // What can't be read now isn't gone: these stay as they are.
        for (r, l) in roots.iter().zip(per_root) {
            rep.unread.extend(first_unread(r, l.unread));
            all_found.extend(l.found.into_iter().map(|f| (r.clone(), f)));
        }
        // One that may have more files in there isn't looked at either: what is
        // known of it stays.
        let mut partial: Vec<(Root, Found)> = vec![];
        for (r, f) in std::mem::take(&mut all_found) {
            match rep.unread.iter().any(|u| u.label == r.label) && self.may_lack_files(&r, &f)? {
                true => partial.push((r, f)),
                false => all_found.push((r, f)),
            }
        }
        // How well these sessions compress, so 收起 can say what it saves.
        if self.ratio_estimate() == 0.0 {
            let _ = self.estimate_ratio_from(&all_found);
        }
        let total = all_found.len();
        progress("scan", 0, total, "");
        // The second one also has the title that a tool keeps elsewhere.
        let fingerprints = crate::util::par_map(all_found.iter().collect(), crate::util::io_threads(), |(r, f)| (f.fingerprint(), agents::text_fingerprint(r, f, &ctx)));
        let mut tx = Some(self.index.begin()?);
        let mut committed = std::time::Instant::now();
        // Commit now and then so readers (the web UI) see sessions appear
        // during a long first scan, and other writers aren't held up.
        macro_rules! maybe_commit {
            () => {
                if committed.elapsed() > std::time::Duration::from_secs(1) {
                    if let Some(t) = tx.take() {
                        t.commit()?;
                    }
                    tx = Some(self.index.begin()?);
                    committed = std::time::Instant::now();
                }
            };
        }
        // The files were listed before taking the write lock: one may have been
        // hibernated, moved out or deleted since. Don't call it local again.
        // Nor look at one while its files come or go.
        let left = |root: &Root, f: &Found, key: &str| -> Result<bool> {
            if self.unfinished(key)? {
                return Ok(true);
            }
            let local = self.index.session_state(key)? == Some(State::Local);
            Ok(!local && !f.files.iter().any(|s| root.path.join(&s.rel).exists()))
        };
        // Unchanged sessions only need their size and time refreshed.
        let mut todo: Vec<usize> = vec![];
        // If a key turns up twice, the last one found is the one kept.
        let last: HashMap<String, usize> = all_found.iter().enumerate().map(|(i, (_, f))| (session_key(&f.root, &f.id), i)).collect();
        let known = self.index.local_fingerprints(&device)?;
        for (i, ((root, f), fp)) in all_found.iter().zip(fingerprints).enumerate() {
            maybe_commit!();
            let key = session_key(&f.root, &f.id);
            if last.get(&key) != Some(&i) {
                continue;
            }
            let new_title = kept_titles.contains(&key) && agents::has_tool_title(root, &f.id, &ctx);
            let has_text = self.index.has_text(&key)?;
            // Mostly there is nothing new, and nothing to write.
            let same = known.get(&key).is_some_and(|k| k.0 == fp.0 && (k.1 == fp.1 || !agents::is_known_elsewhere(root, &f.id, &ctx)));
            if has_text && !new_title && same {
                seen.insert(key);
                continue;
            }
            if left(root, f, &key)? {
                continue;
            }
            if new_title || !has_text || self.index.session_meta_fp(&key)?.as_ref() != Some(&fp.1) {
                todo.push(i);
            } else {
                self.index.upsert_local(&f.root, f.agent, &f.id, &device, None, f.size(), f.mtime(), f.files.len() as u32, &fp.0)?;
            }
            seen.insert(key);
        }
        for (root, f) in &partial {
            let key = session_key(&f.root, &f.id);
            // After the index was made again, only its backup was known.
            if self.index.session(&key)?.is_some_and(|r| r.state != State::Local && r.device == device) && !left(root, f, &key)? {
                self.index.set_state(&key, State::Local)?;
            }
        }
        // Read the new and changed ones on a few threads; write them here.
        let mut done = total - todo.len();
        progress("scan", done, total, "");
        if !todo.is_empty() {
            let threads = crate::util::io_threads().min(todo.len());
            let next = std::sync::atomic::AtomicUsize::new(0);
            let (send, recv) = std::sync::mpsc::sync_channel::<(usize, (Meta, String))>(threads * 2);
            let (ctx, next, todo, all_found_ref) = (&ctx, &next, &todo, &all_found);
            std::thread::scope(|s| -> Result<()> {
                for _ in 0..threads {
                    let send = send.clone();
                    s.spawn(move || loop {
                        crate::util::inherit_background(bg);
                        let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&i) = todo.get(j) else { break };
                        let (root, f) = &all_found_ref[i];
                        if send.send((i, agents::describe_with(root, f, ctx))).is_err() {
                            break;
                        }
                    });
                }
                drop(send);
                for (i, (mut meta, text)) in recv {
                    maybe_commit!();
                    let (root, f) = &all_found_ref[i];
                    let key = session_key(&f.root, &f.id);
                    if left(root, f, &key)? {
                        continue;
                    }
                    self.settle_title(&key, &mut meta, None)?;
                    self.index.upsert_local(&f.root, f.agent, &f.id, &device, None, f.size(), f.mtime(), f.files.len() as u32, &f.fingerprint())?;
                    self.index.set_meta(&key, &meta, Some(&agents::text_fingerprint(root, f, ctx)))?;
                    self.index.set_text(&key, &meta.title, &text)?;
                    rep.changed += 1;
                    done += 1;
                    progress("scan", done, total, &f.id);
                }
                Ok(())
            })?;
        }
        rep.found = total;
        // Sessions that were here but disappeared.
        let mut missing: Vec<(String, SessionRow)> = vec![];
        for key in self.index.local_keys(&device)? {
            if seen.contains(&key) {
                continue;
            }
            let Some(row) = self.index.session(&key)? else { continue };
            if roots.iter().any(|r| r.label == row.root) && !rep.unread.iter().any(|u| u.label == row.root) {
                missing.push((key, row));
            }
        }
        // One may have been woken after the files were listed, so look again.
        // Waking writes the files before the index, so these must be there.
        // Let others write meanwhile: listing can be slow on a network home.
        if !missing.is_empty() {
            if let Some(t) = tx.take() {
                t.commit()?;
            }
        }
        let mut back: HashSet<String> = HashSet::new();
        for r in roots.iter().filter(|r| missing.iter().any(|(_, row)| row.root == r.label)).collect::<Vec<_>>() {
            let l = agents::look_with(r, &names);
            back.extend(l.found.iter().map(|f| session_key(&f.root, &f.id)));
            if !l.unread.is_empty() {
                missing.retain(|(_, row)| row.root != r.label);
            }
        }
        if tx.is_none() {
            tx = Some(self.index.begin()?);
        }
        let mut started_by: HashMap<String, HashMap<String, String>> = HashMap::new();
        for r in roots.iter().filter(|r| r.agent == AgentKind::Agy && missing.iter().any(|(_, row)| row.root == r.label)) {
            started_by.insert(r.label.clone(), agents::agy::all_started_by(r));
        }
        for (key, row) in missing {
            maybe_commit!();
            // Not gone: only now it's known which one started this thread.
            if let Some(by) = started_by.get(&row.root).and_then(|s| s.get(&row.session_id)) {
                self.index.move_usage(&key, &session_key(&row.root, by))?;
            }
            if back.contains(&key) || self.index.session_state(&key)? != Some(State::Local) || self.unfinished(&key)? {
                continue;
            }
            if row.snapshot.is_empty() {
                // A backup made before this computer joined isn't on the row.
                let Some(s) = self.index.latest_snapshot(&row.root, &row.session_id)? else {
                    self.index.remove_session(&key)?;
                    continue;
                };
                self.index.set_backed_up(&key, &s.id, s.created)?;
            }
            self.index.set_state(&key, State::Gone)?;
            rep.gone += 1;
        }
        if roots.iter().any(|r| r.agent == AgentKind::Codex) {
            self.note_forks(&all_found, rep.unread.iter().any(|u| agents::agent_of_label(&u.label) == Some(AgentKind::Codex)))?;
        }
        let unread = serde_json::to_string(&rep.unread)?;
        if self.index.kv_get(UNREAD)?.as_ref() != Some(&unread) {
            self.index.kv_set(UNREAD, &unread)?;
        }
        if let Some(t) = tx.take() {
            t.commit()?;
        }
        // If others are writing, the next scan does it.
        if let Err(e) = self.index.purge() {
            if crate::index::is_damaged(&e) {
                return Err(e);
            }
        }
        names.save();
        progress("scan", total, total, "");
        Ok((rep, all_found))
    }

    /// Folders the last scan couldn't read.
    pub fn unread(&self) -> Vec<Unread> {
        self.index.kv_get(UNREAD).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
    }

    /// Whether Claude Code may delete sessions before there is a copy of them.
    pub fn claude_cleanup(&self) -> Option<ClaudeCleanup> {
        let root = self.roots().into_iter().find(|r| r.agent == AgentKind::Claude && r.path.exists())?;
        let (days, settings) = agents::claude::cleanup(&root.path);
        // Who chose to keep them for years has dealt with it.
        if days >= 365 {
            return None;
        }
        let backed_up = self.cfg.auto_backup && !self.cfg.destinations.is_empty();
        let archived = !self.cfg.onboarding_pending() && self.cfg.auto_archive_days.is_some_and(|d| d < days);
        let held_by = match (backed_up, archived) {
            (false, false) => None,
            _ if self.cfg.paused => Some("paused"),
            (false, true) if !self.cfg.recovery_key_saved => Some("recovery_key"),
            _ => None,
        };
        Some(ClaudeCleanup { days, gap: held_by.is_some() || !backed_up && !archived, held_by, archive_days: [14, 7, 3, 1].into_iter().find(|d| *d < days), settings })
    }

    /// Read token counts from new and changed session files. The first time
    /// this reads every transcript, so it isn't part of `scan`.
    pub fn scan_usage(&mut self, progress: Progress) -> Result<usize> {
        self.with_whole_index(|e| e.scan_usage_now(progress))
    }

    fn scan_usage_now(&mut self, progress: Progress) -> Result<usize> {
        if self.index.kv_get("usage_version")?.as_deref() != Some(usage::USAGE_VERSION) {
            self.index.conn.execute("DELETE FROM usage_files", [])?;
            // Counted under a rollout instead of the session it belongs to.
            self.index.conn.execute("DELETE FROM usage_events WHERE agent='codex' AND instr(session, '_')>0", [])?;
            self.index.kv_set("usage_version", usage::USAGE_VERSION)?;
        }
        progress("usage", 0, 0, "");
        let known = self.index.usage_files()?;
        // Before the ones still here: they are usually the older ones (see `in_order`).
        self.scan_usage_archived(&known, progress)?;
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut todo: Vec<Source> = vec![];
        let roots = self.roots();
        for s in roots.iter().flat_map(usage::sources) {
            let at = (s.root.clone(), s.stat.rel.clone());
            if known.get(&at) != Some(&(s.stat.size, s.stat.mtime)) {
                todo.push(s);
            }
            seen.insert(at);
        }
        in_order(&mut todo);
        let total = todo.len();
        let mut done = 0;
        progress("usage", 0, total, "");
        let bg = crate::util::is_background();
        let threads = crate::util::io_threads().min(total);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (send, recv) = std::sync::mpsc::sync_channel(threads * 2);
        let (next, todo) = (&next, &todo);
        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..threads {
                let send = send.clone();
                scope.spawn(move || {
                    crate::util::inherit_background(bg);
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(s) = todo.get(i) else { break };
                        if send.send((i, usage::read_source(s))).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send);
            // Files finish out of order; keep to the order above.
            let mut early = HashMap::new();
            for (i, events) in recv {
                early.insert(i, events);
                while let Some(events) = early.remove(&done) {
                    let s = &todo[done];
                    // A file that can't be read now (e.g. just moved) is tried again next time.
                    if let Ok(events) = events {
                        self.add_usage(s, &events)?;
                    }
                    done += 1;
                    progress("usage", done, total, &s.stat.rel);
                }
            }
            Ok(())
        })?;
        let unread = self.unread();
        for (root, rel) in known.keys().filter(|k| !unread.iter().any(|u| u.label == k.0)) {
            let gone = !rel.starts_with(USAGE_SNAPSHOT) && !seen.contains(&(root.clone(), rel.clone()));
            if gone && roots.iter().any(|r| r.label == *root) {
                self.index.remove_usage_file(root, rel)?;
            }
        }
        self.index.kv_set("usage_ready", usage::USAGE_VERSION)?;
        Ok(total)
    }

    /// Whether every session's token counts have been read at least once.
    pub fn usage_ready(&self) -> bool {
        self.index.kv_get("usage_ready").ok().flatten().as_deref() == Some(usage::USAGE_VERSION)
    }

    fn add_usage(&self, s: &Source, events: &[usage::Event]) -> Result<()> {
        let tx = self.index.begin()?;
        self.index.add_usage(s.agent, &session_key(&s.root, &s.session), events)?;
        self.index.set_usage_file(&s.root, &s.stat.rel, s.stat.size, s.stat.mtime)?;
        Ok(tx.commit()?)
    }

    /// Sessions hibernated before token counts existed: read their compressed copy here.
    fn scan_usage_archived(&self, known: &HashMap<(String, String), (u64, i64)>, progress: Progress) -> Result<()> {
        let f = Filter { states: vec![State::Archived], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        let mut rows = self.index.list_sessions(&f)?.0;
        rows.retain(|r| !r.snapshot.is_empty() && !known.contains_key(&(r.root.clone(), usage_mark(r))));
        // Neighbours share packs, and only a few packs are kept in memory.
        rows.sort_unstable_by(|a, b| a.snapshot.cmp(&b.snapshot));
        for (i, row) in rows.iter().enumerate() {
            progress("usage", i, rows.len(), &row.key);
            self.add_usage_archived(row)?;
        }
        Ok(())
    }

    /// Whether its copy could be read.
    fn add_usage_archived(&self, row: &SessionRow) -> Result<bool> {
        let Ok(m) = self.manifest(&row.snapshot) else { return Ok(false) };
        let files = m.files.iter().filter(|e| e.stat.link.is_none() && usage::is_source(row.agent, &e.stat.rel));
        let read: std::io::Result<Vec<_>> = files.map(|e| usage::read_file(row.agent, &row.session_id, &e.stat.rel, &mut self.file_reader(e), e.stat.mtime)).collect();
        let Ok(events) = read else { return Ok(false) };
        let tx = self.index.begin()?;
        self.index.add_usage(row.agent, &row.key, &events.concat())?;
        self.index.set_usage_file(&row.root, &usage_mark(row), 0, 0)?;
        tx.commit()?;
        Ok(true)
    }

    /// Count the tokens of these sessions before their files go away, whether or
    /// not their tool is switched on. Returns those counted in full.
    fn count_sessions(&self, keys: &[String]) -> Result<HashSet<String>> {
        let known = self.index.usage_files()?;
        let mut counted: HashSet<String> = HashSet::new();
        let mut roots: HashMap<String, Root> = HashMap::new();
        for key in keys {
            let Some(row) = self.index.session(key)? else { continue };
            match row.state {
                State::Local => {
                    if let Some(r) = self.root(&row.root) {
                        roots.insert(row.root.clone(), r);
                        counted.insert(row.key);
                    }
                }
                State::Archived if !known.contains_key(&(row.root.clone(), usage_mark(&row))) => _ = self.add_usage_archived(&row)?,
                _ => {}
            }
        }
        let mut todo: Vec<Source> = roots.values().flat_map(usage::sources).collect();
        todo.retain(|s| {
            counted.contains(&session_key(&s.root, &s.session))
                && known.get(&(s.root.clone(), s.stat.rel.clone())) != Some(&(s.stat.size, s.stat.mtime))
        });
        in_order(&mut todo);
        for s in todo {
            let key = session_key(&s.root, &s.session);
            match usage::read_source(&s) {
                Ok(events) => self.add_usage(&s, &events)?,
                Err(_) => _ = counted.remove(&key),
            }
        }
        Ok(counted)
    }

    /// The title a session is listed under. One restored from another computer
    /// has a title in its backup that the tool here doesn't know, so what would
    /// be made up from its first words doesn't replace that one. As soon as the
    /// tool has a title of its own (a rename), that one counts.
    /// `backup`: the title in the version that is being put back.
    fn settle_title(&self, key: &str, meta: &mut Meta, backup: Option<&str>) -> Result<()> {
        let note = format!("{KEPT_TITLE}{key}");
        let mut kept = self.index.kv_get(&note)?;
        if let Some(t) = backup.filter(|t| !t.trim().is_empty() && meta.title_derived) {
            kept = Some(t.to_string());
            if t != meta.title {
                self.index.kv_set(&note, t)?;
            } else {
                self.index.kv_remove(&note)?;
            }
        }
        match kept {
            Some(t) if meta.title_derived => {
                meta.title = t;
                Ok(())
            }
            Some(_) => self.index.kv_remove(&note),
            None => Ok(()),
        }
    }

    /// Find one session on disk right now.
    fn find_on_disk(&self, root: &Root, id: &str) -> Option<Found> {
        agents::discover_one(root, id)
    }

    /// The same before its files are removed. An error if there may be more of
    /// it in a folder that can't be read.
    fn find_whole(&self, root: &Root, id: &str) -> Result<Option<Found>> {
        // The files of a Codex session can be in any of its folders.
        let (found, unread) = if root.agent == AgentKind::Codex {
            let l = agents::look(root);
            (l.found.into_iter().find(|f| f.id == id), first_unread(root, l.unread))
        } else {
            (self.find_on_disk(root, id), self.unread().into_iter().find(|u| u.label == root.label))
        };
        let part = match (&found, &unread) {
            (_, None) => false,
            (None, _) => true,
            (Some(f), _) => self.may_lack_files(root, f)?,
        };
        anyhow::ensure!(!part, "{}", unread.map(|u| u.text()).unwrap_or_default());
        if let Some(f) = &found {
            self.ensure_readable(root, f)?;
        }
        Ok(found)
    }

    /// A folder in a session that can't be read must not be left out quietly.
    fn ensure_readable(&self, root: &Root, f: &Found) -> Result<()> {
        let unread = agents::unread_in(root, f).and_then(|u| first_unread(root, vec![u]));
        anyhow::ensure!(unread.is_none(), "{}", unread.map(|u| u.text()).unwrap_or_default());
        Ok(())
    }

    /// Whether a session that was found has files that weren't. Only for one of
    /// a tool with a folder that can't be read.
    fn may_lack_files(&self, root: &Root, f: &Found) -> Result<bool> {
        if root.agent != AgentKind::Codex {
            return Ok(false);
        }
        let known = self.index.session(&session_key(&f.root, &f.id))?.map_or(0, |r| r.files as usize);
        Ok(f.files.len() < known || agents::codex::lacks_files(root, f))
    }

    // ---------------------------------------------------------------- backup

    /// Back up sessions whose files changed since their last snapshot.
    /// `only`: limit to these session keys.
    /// Backups live in the backup locations, never only here: a manual
    /// backup with none set up would quietly fill this disk instead.
    pub fn require_destination(&self) -> Result<()> {
        anyhow::ensure!(
            !self.cfg.destinations.is_empty(),
            "{}",
            crate::t!(
                "还没有备份位置。先添加一个移动硬盘、NAS 或网盘，例如：hibernut dest add folder /Volumes/备份盘",
                "No backup location yet. Add a drive, NAS, or cloud storage first, e.g. hibernut dest add folder /Volumes/Backup"
            )
        );
        Ok(())
    }

    pub fn backup(&mut self, only: Option<&[String]>, reason: &str, progress: Progress) -> Result<BackupReport> {
        let _lock = self.lock()?;
        if self.cfg.destinations.is_empty() {
            // The last location was removed: what was only there is gone.
            let mut packs = self.index.packs()?;
            packs.retain(|p| !self.store.pack_is_local(&p.0));
            self.drop_packs(&packs.into_iter().map(|p| p.0).collect::<Vec<_>>())?;
        }
        if only.is_none() {
            self.index.kv_remove(READ_AGAIN)?;
        }
        let (_, found) = self.scan_found(progress)?;
        // With destinations, new packs go straight there and don't stay here,
        // except for 收起, which keeps its compressed copy on this computer.
        let offload = reason != "archive"
            && !self.store.remotes.is_empty()
            // Not if one may be an unplugged drive's empty folder.
            && (0..self.store.remotes.len()).all(|i| {
                let r = self.store.remotes[i].as_ref();
                self.check_place(r).is_ok() && (self.never_synced(r).unwrap_or(false) || self.known_place(i).unwrap_or(false))
            });
        self.store.offload.store(offload, std::sync::atomic::Ordering::Relaxed);
        let mut rep = BackupReport::default();
        let mut todo: Vec<(Root, Found)> = vec![];
        let mut unchanged_keys: Vec<String> = vec![];
        for (root, f) in found {
            let key = session_key(&f.root, &f.id);
            if let Some(only) = only {
                if !only.contains(&key) {
                    continue;
                }
            }
            if self.unfinished(&key)? {
                rep.failed.push((key.clone(), self.check_finished(&key).unwrap_err().to_string()));
                rep.failed_codes.push(archive::UNFINISHED);
                continue;
            }
            if let Some(s) = self.current_snapshot(&f.root, &f.id)?.filter(|s| s.fingerprint == f.fingerprint()) {
                let s = self.own_copy(&key, &s)?;
                // Waking leaves this open.
                if self.index.session(&key)?.is_some_and(|r| r.snapshot.is_empty()) {
                    self.index.set_backed_up(&key, &s.id, s.created)?;
                }
                unchanged_keys.push(key);
                rep.unchanged += 1;
                continue;
            }
            todo.push((root, f));
        }
        // Put away by a version that didn't make its own copy.
        let away = Filter { states: vec![State::Archived, State::Moved], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for row in self.index.list_sessions(&away)?.0 {
            if let Some(s) = self.put_away_snapshot(&row)? {
                self.own_copy(&row.key, &s)?;
            }
        }
        rep.sessions = todo.len();
        let mut packer = Packer::new(self.device());
        let mut pending: Vec<Manifest> = vec![];
        let mut same: Vec<(String, SnapshotRow)> = vec![];
        let total = todo.len();
        for (i, (root, f)) in todo.iter().enumerate() {
            let key = session_key(&f.root, &f.id);
            progress("backup", i, total, &key);
            match self.snapshot_session(root, f, reason, &mut packer, &mut same, &mut rep) {
                Ok(Some(m)) => pending.push(m),
                Ok(None) => rep.unchanged += 1,
                Err(e) => {
                    rep.failed_codes.push(code_of(&e));
                    rep.failed.push((key, format!("{e:#}")));
                }
            }
            if packer.is_full() {
                self.flush(&mut packer, &mut pending, &mut same, &mut rep)?;
            }
        }
        self.flush(&mut packer, &mut pending, &mut same, &mut rep)?;
        let mut recall_keys: Vec<String> = todo.iter().map(|(_, f)| session_key(&f.root, &f.id)).collect();
        recall_keys.extend(unchanged_keys.into_iter().take(32));
        let _ = crate::recall::index_keys_incremental(self, &recall_keys);
        self.store.write_device(&DeviceInfo {
            id: self.cfg.device_id.clone(),
            name: self.cfg.device_name.clone(),
            os: std::env::consts::OS.into(),
            updated: now_ms(),
        })?;
        self.index.kv_set("last_backup", &now_ms().to_string())?;
        progress("backup", total, total, "");
        Ok(rep)
    }

    /// Write the pack first, then the manifests that depend on it. `same`:
    /// versions that were read again, maybe because what they held was gone.
    fn flush(&mut self, packer: &mut Packer, pending: &mut Vec<Manifest>, same: &mut Vec<(String, SnapshotRow)>, rep: &mut BackupReport) -> Result<()> {
        flush_pack(&self.store, &self.index, packer, rep)?;
        for (key, s) in same.drain(..) {
            // Remember the new fingerprint so we don't re-read it every time.
            self.index.set_snapshot_fingerprint(&s.id, &s.fingerprint)?;
            self.index.set_backed_up(&key, &s.id, now_ms())?;
            self.own_copy(&key, &s)?;
        }
        for m in pending.drain(..) {
            self.store.write_manifest(&m)?;
            let json = serde_json::to_string(&m)?;
            self.index.add_snapshot(&snapshot_row(&m), &json)?;
            let key = session_key(&m.root, &m.session_id);
            self.index.set_backed_up(&key, &m.id, m.created)?;
            rep.snapshots += 1;
        }
        Ok(())
    }

    /// The version that has what a session here had when it was last looked at.
    /// Another computer, or another copy of this data folder, may have backed
    /// up something newer that isn't in these files.
    fn current_snapshot(&self, root: &str, session_id: &str) -> Result<Option<SnapshotRow>> {
        let all = self.index.snapshots_of(root, session_id)?;
        let last = self.index.session(&session_key(root, session_id))?.map(|r| r.snapshot).unwrap_or_default();
        let mine = |s: &&SnapshotRow| s.device == self.cfg.device_id;
        let best = all.iter().filter(mine).find(|s| s.id == last).or_else(|| all.iter().find(mine)).or(all.first());
        Ok(best.cloned())
    }

    /// Where that version is, as far as it is known without asking the backup
    /// locations, which may be slow or not connected.
    pub fn copies(&self, row: &SessionRow) -> Result<Copies> {
        let names = self.cfg.destinations.iter().map(|d| d.name.clone());
        let nowhere = Copies { unconfirmed: names.clone().collect(), ..Default::default() };
        let Some(s) = self.put_away_snapshot(row)? else { return Ok(nowhere) };
        let m = self.manifest(&s.id)?;
        if self.check_complete(&m).is_err() {
            return Ok(nowhere);
        }
        let packs = self.packs_of(&m)?;
        let mut c = Copies { complete: true, here: packs.iter().all(|p| self.store.pack_is_local(p)), ..Default::default() };
        for name in names {
            let holds = self.index.kv_get(&format!("holds:{name}"))?.unwrap_or_default();
            let holds: HashSet<&str> = holds.split(' ').collect();
            let all = holds.contains(s.id.as_str()) && packs.iter().all(|p| holds.contains(p.as_str()));
            let failed = self.index.kv_get(&format!("sync-error:{name}"))?.is_some_and(|e| !e.is_empty());
            let list = match (all, failed) {
                (false, _) => &mut c.unconfirmed,
                (true, true) => &mut c.last_seen,
                (true, false) => &mut c.confirmed,
            };
            list.push(name);
        }
        Ok(c)
    }

    /// Note the versions and packs a destination has, for `copies`. By what was
    /// seen there and not by time: another process may store a version while a
    /// sync that doesn't know of it is running. `sizes`: of the packs, as they
    /// were listed. One that is cut short there is no copy.
    fn note_holds(&self, name: &str, there: &HashSet<String>, sizes: &HashMap<String, Option<u64>>) -> Result<()> {
        let stored: HashMap<String, u64> = self.index.packs()?.into_iter().map(|p| (p.0, p.1)).collect();
        let cut = |k: &str| sizes.get(k).is_some_and(|n| cut_short(*n, stored.get(id_of(k)).copied().unwrap_or(0)));
        // Without its list, nobody else can read a pack.
        let whole = |k: &str| k.starts_with("snapshots/") || k.starts_with("packs/") && there.contains(&format!("index/{}", id_of(k))) && !cut(k);
        let mut ids: Vec<&str> = there.iter().filter(|k| whole(k)).map(|k| id_of(k)).collect();
        ids.sort_unstable();
        let (k, v) = (format!("holds:{name}"), ids.join(" "));
        if self.index.kv_get(&k)?.as_ref() != Some(&v) {
            self.index.kv_set(&k, &v)?;
        }
        Ok(())
    }

    /// The version a hibernated or moved-out session wakes from.
    fn put_away_snapshot(&self, row: &SessionRow) -> Result<Option<SnapshotRow>> {
        let all = self.index.snapshots_of(&row.root, &row.session_id)?;
        Ok(all.iter().find(|s| s.id == row.snapshot).or(all.first()).cloned())
    }

    /// Sessions here count as backed up by a version this computer keeps, not
    /// by another computer's, which goes when they delete theirs. The content
    /// is the same, so only the list of it is written.
    fn own_copy(&self, key: &str, s: &SnapshotRow) -> Result<SnapshotRow> {
        if s.device == self.cfg.device_id {
            return Ok(s.clone());
        }
        self.copy_version(key, s, false)
    }

    /// Protect the version a session is about to be put away with. One that
    /// other computers may have is final, so they get a protected copy: a copy
    /// of this data folder would clean up the other one.
    fn pin(&self, key: &str) -> Result<()> {
        let Some(row) = self.index.session(key)? else { return Ok(()) };
        let snap = self.current_snapshot(&row.root, &row.session_id)?.filter(|s| s.device == self.cfg.device_id && !s.pinned);
        let Some(s) = snap else { return Ok(()) };
        if !self.cfg.destinations.is_empty() {
            self.copy_version(key, &s, true)?;
            return Ok(());
        }
        let mut m = self.manifest(&s.id)?;
        m.pinned = true;
        self.store.write_manifest(&m)?;
        self.index.set_pinned(&s.id, true)
    }

    /// Only the list of what's in it is written again.
    fn copy_version(&self, key: &str, s: &SnapshotRow, pinned: bool) -> Result<SnapshotRow> {
        let mut m = self.manifest(&s.id)?;
        m.id = uuid::Uuid::now_v7().simple().to_string();
        m.device = self.cfg.device_id.clone();
        m.device_name = self.cfg.device_name.clone();
        m.pinned = pinned;
        // What the index has, in case the files were only touched.
        m.fingerprint = s.fingerprint.clone();
        self.store.write_manifest(&m)?;
        let row = snapshot_row(&m);
        self.index.add_snapshot(&row, &serde_json::to_string(&m)?)?;
        self.index.set_backed_up(key, &m.id, m.created)?;
        Ok(row)
    }

    fn snapshot_session(
        &mut self,
        root: &Root,
        f: &Found,
        reason: &str,
        packer: &mut Packer,
        unchanged: &mut Vec<(String, SnapshotRow)>,
        rep: &mut BackupReport,
    ) -> Result<Option<Manifest>> {
        let key = session_key(&f.root, &f.id);
        let prev = self.current_snapshot(&f.root, &f.id)?;
        let prev_manifest: Option<Manifest> = match &prev {
            Some(p) => self.index.snapshot_manifest(&p.id)?.and_then(|j| serde_json::from_str(&j).ok()),
            None => None,
        };
        self.ensure_readable(root, f)?;
        if matches!(reason, "archive" | "move") {
            // Else it would be saved here each time, and never go.
            ensure_all_own(root, f)?;
        }
        let mut entries = vec![];
        for stat in &f.files {
            let path = root.path.join(&stat.rel);
            let entry = self.read_into_packer(&path, stat, packer, rep)?;
            entries.push(entry);
        }
        // Nothing actually changed (only touched)?
        if let Some(pm) = &prev_manifest {
            let same = pm.files.len() == entries.len()
                && entries.iter().all(|e| pm.files.iter().any(|p| p.stat.rel == e.stat.rel && p.stat.link == e.stat.link && p.hash == e.hash));
            if same {
                // Only touched, or read again.
                unchanged.extend(prev.map(|s| (key, SnapshotRow { fingerprint: f.fingerprint(), ..s })));
                return Ok(None);
            }
        }
        let meta = self.index.session(&key)?.map(|r| r.meta).unwrap_or_default();
        // `pin` does the same for sessions that didn't change.
        let pinned = matches!(reason, "archive" | "move");
        let mut reason = reason.to_string();
        // Was a transcript rewritten rather than appended to (e.g. another tool edited it)?
        if let Some(pm) = prev_manifest.as_ref().filter(|pm| pm.device == self.cfg.device_id) {
            // A short one is a single chunk, which grows with it.
            let appended = |p: &FileEntry| p.chunks.len() == 1 && hash_start(&root.path.join(&p.stat.rel), p.stat.size).is_ok_and(|h| h == p.hash);
            let rewritten = pm.files.iter().filter(|p| p.stat.rel.ends_with(".jsonl")).any(|p| {
                entries.iter().find(|e| e.stat.rel == p.stat.rel).map(|e| {
                    e.stat.size < p.stat.size || (p.stat.size > 0 && !p.chunks.is_empty() && e.chunks.first() != p.chunks.first() && !appended(p))
                }).unwrap_or(false)
            });
            if rewritten {
                self.index.set_pinned(&pm.id, true)?;
                let mut pinned = pm.clone();
                pinned.pinned = true;
                self.store.write_manifest(&pinned)?;
                reason = "external-change".into();
            }
        }
        let m = Manifest {
            id: uuid::Uuid::now_v7().simple().to_string(),
            device: self.cfg.device_id.clone(),
            device_name: self.cfg.device_name.clone(),
            created: now_ms(),
            agent: f.agent.slug().into(),
            root: f.root.clone(),
            session_id: f.id.clone(),
            fingerprint: f.fingerprint(),
            meta,
            files: entries,
            reason,
            pinned,
            needs: if f.agent == AgentKind::Codex { agents::codex::needs(root, f) } else { vec![] },
        };
        Ok(Some(m))
    }

    fn read_into_packer(&self, path: &Path, stat: &FileStat, packer: &mut Packer, rep: &mut BackupReport) -> Result<FileEntry> {
        if let Some(to) = &stat.link {
            return Ok(FileEntry { stat: stat.clone(), hash: blake3::hash(to.as_bytes()).to_hex().to_string(), chunks: vec![], mode: 0 });
        }
        let is_db = path.extension().map(|e| e == "db" || e == "db-wal").unwrap_or(false);
        if !is_db {
            // Stream: new chunks go straight into packs, so memory stays flat for huge files.
            let file = std::fs::File::open(path).with_context(|| crate::t!("读取失败：{}", "Couldn't read {}", path.display()))?;
            let mut chunks = vec![];
            let mut size = 0u64;
            let hash = chunk_reader(std::io::BufReader::with_capacity(1 << 20, file), |h, data| {
                size += data.len() as u64;
                if !packer.has(&h) && !self.index.has_chunk(&h)? {
                    rep.new_bytes += data.len() as u64;
                    packer.add(h.clone(), &data);
                    if packer.is_full() {
                        flush_pack(&self.store, &self.index, packer, rep)?;
                    }
                }
                chunks.push(h);
                Ok(())
            })?;
            let after = std::fs::metadata(path)?;
            return Ok(FileEntry {
                stat: FileStat { rel: stat.rel.clone(), size, mtime: crate::util::mtime_ms(&after), link: None },
                hash,
                chunks,
                mode: file_mode(&after),
            });
        }
        // SQLite files can change while we read them: read, check it didn't move, retry.
        for attempt in 0..3 {
            let before = std::fs::metadata(path).with_context(|| crate::t!("读取失败：{}", "Couldn't read {}", path.display()))?;
            let file = std::fs::File::open(path)?;
            let mut chunks = vec![];
            let mut size = 0u64;
            let mut new_chunks: Vec<(String, Vec<u8>)> = vec![];
            let mut seen = std::collections::HashSet::new();
            let hash = chunk_reader(std::io::BufReader::new(file), |h, data| {
                size += data.len() as u64;
                if !packer.has(&h) && !self.index.has_chunk(&h)? && seen.insert(h.clone()) {
                    new_chunks.push((h.clone(), data));
                }
                chunks.push(h);
                Ok(())
            })?;
            let after = std::fs::metadata(path)?;
            let stable = crate::util::mtime_ms(&before) == crate::util::mtime_ms(&after) && before.len() == after.len();
            if stable || attempt == 2 {
                for (h, data) in new_chunks {
                    rep.new_bytes += data.len() as u64;
                    packer.add(h, &data);
                    if packer.is_full() {
                        flush_pack(&self.store, &self.index, packer, rep)?;
                    }
                }
                return Ok(FileEntry {
                    stat: FileStat { rel: stat.rel.clone(), size, mtime: crate::util::mtime_ms(&after), link: None },
                    hash,
                    chunks,
                    mode: file_mode(&after),
                });
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        unreachable!()
    }

    // ------------------------------------------------------------- reading

    /// Load a snapshot manifest (from the index, or the store).
    pub fn manifest(&self, snapshot_id: &str) -> Result<Manifest> {
        if let Some(j) = self.index.snapshot_manifest(snapshot_id)? {
            return Ok(serde_json::from_str(&j)?);
        }
        let rows = self.index.all_snapshots()?;
        let row = rows.iter().find(|r| r.id.starts_with(snapshot_id)).with_context(|| crate::t!("找不到这个版本", "Version not found"))?;
        Ok(serde_json::from_str(&self.index.snapshot_manifest(&row.id)?.unwrap_or_default())?)
    }

    /// Rebuild one file's bytes from the store, checking every chunk.
    pub fn read_file(&self, e: &FileEntry) -> Result<Vec<u8>> {
        use std::io::Read;
        let mut out = Vec::with_capacity(e.stat.size as usize);
        self.file_reader(e).read_to_end(&mut out).map_err(|err| anyhow::anyhow!("{err}"))?;
        Ok(out)
    }

    /// Stream one file out of the store; errors if any chunk or the whole file fails its hash.
    pub fn file_reader<'a>(&'a self, e: &'a FileEntry) -> ChunkStream<'a> {
        ChunkStream { engine: self, entry: e, next: 0, buf: Vec::new(), pos: 0, whole: blake3::Hasher::new(), done: false }
    }

    /// Resolve user input (id prefix or key) to exactly one session.
    pub fn resolve(&self, needle: &str) -> Result<SessionRow> {
        let needle = needle.trim();
        let found = self.index.find_sessions(needle)?;
        match found.len() {
            0 if needle.is_empty() => bail!("{}", crate::t!("缺少会话 ID", "Missing session ID")),
            0 => bail!("{}", crate::t!("找不到匹配的会话：{needle}，请检查 ID 或关键词", "No session matches {needle}. Check the ID or search term.")),
            1 => Ok(found.into_iter().next().unwrap()),
            _ => {
                if let Some(exact) = found.iter().find(|r| r.session_id == needle || r.key == needle) {
                    return Ok(exact.clone());
                }
                let ids = self.short_ids()?;
                let line = |r: &SessionRow| {
                    let when = chrono::DateTime::from_timestamp_millis(r.mtime).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
                    format!("{}  {}  {}", ids.of(&r.session_id), when.unwrap_or_default(), crate::util::short(&crate::redact::mask(&r.meta.title), 60))
                };
                let mut list: Vec<String> = found.iter().take(10).map(line).collect();
                if found.len() > list.len() {
                    list.push("…".into());
                }
                let list = list.join("\n  ");
                bail!("{}", crate::t!("有多个会话匹配 {needle}，请用下面的某个 ID：\n  {list}", "Multiple sessions match {needle}. Use one of these IDs:\n  {list}"))
            }
        }
    }

    /// `resolve`, looking for new sessions first if none that is known matches.
    pub fn resolve_new(&mut self, needle: &str, progress: Progress) -> Result<SessionRow> {
        if !needle.trim().is_empty() && self.index.find_sessions(needle.trim())?.is_empty() {
            self.scan(progress)?;
        }
        self.resolve(needle)
    }

    /// To show session ids so that they can be typed in again as shown.
    pub fn short_ids(&self) -> Result<ShortIds> {
        let mut st = self.index.conn.prepare("SELECT DISTINCT session_id FROM sessions ORDER BY session_id")?;
        let ids = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(ShortIds(ids))
    }

    /// The conversation of a session, from disk if it's here, else from its backup.
    pub fn transcript(&self, key: &str, snapshot: Option<&str>) -> Result<(SessionRow, Vec<crate::transcript::Turn>)> {
        self.read_transcript(key, snapshot).map_err(|e| self.out_of_reach(key, snapshot, e))
    }

    /// Like `transcript`, without finding out why it failed.
    pub(crate) fn read_transcript(&self, key: &str, snapshot: Option<&str>) -> Result<(SessionRow, Vec<crate::transcript::Turn>)> {
        let (row, parsed) = self.read_conversation(key, snapshot, Parsed::new(crate::transcript::FULL_BUDGET))?;
        Ok((row, parsed.turns))
    }

    /// Like `transcript`, with what else is known about its messages.
    pub fn conversation(&self, key: &str, snapshot: Option<&str>) -> Result<(SessionRow, Parsed)> {
        self.read_conversation(key, snapshot, Parsed::new(crate::transcript::FULL_BUDGET)).map_err(|e| self.out_of_reach(key, snapshot, e))
    }

    /// Picture `n` of a message (both counted from 0) in base64.
    pub fn picture(&self, key: &str, snapshot: Option<&str>, message: usize, n: usize) -> Result<Option<String>> {
        let r = self.read_conversation(key, snapshot, Parsed::for_picture(message, n));
        Ok(r.map_err(|e| self.out_of_reach(key, snapshot, e))?.1.picture())
    }

    /// Before a conversation is read again and again, for each picture and each
    /// search in it: get what is only in a backup location, if there is plenty
    /// of room. The next sync lets go of it again, which it only does with every
    /// location connected: without that, it's read from there each time.
    pub(crate) fn bring_here(&self, key: &str, snapshot: Option<&str>) -> Result<()> {
        let Some(row) = self.index.session(key)?.filter(|r| snapshot.is_some() || r.state != State::Local) else { return Ok(()) };
        let mut packs = self.packs_of(&self.manifest(snapshot.unwrap_or(&row.snapshot))?)?;
        packs.retain(|p| !self.store.pack_is_local(p));
        if packs.is_empty() || !self.all_at_hand() {
            return Ok(());
        }
        let need: u64 = self.index.packs()?.iter().filter(|p| packs.contains(&p.0)).map(|p| p.1.max(p.2)).sum();
        if crate::util::free_space(&self.paths.data_dir).is_some_and(|free| need < free / 2) {
            for p in &packs {
                self.store.ensure_local(p)?;
            }
        }
        Ok(())
    }

    /// A session short enough to paste into another tool (`transcript::brief`).
    pub fn brief(&self, key: &str) -> Result<crate::transcript::Brief> {
        let (row, turns) = self.transcript(key, None)?;
        let last = chrono::DateTime::from_timestamp_millis(row.mtime).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
        let head = crate::transcript::BriefHead {
            title: &row.meta.title,
            tool: row.agent.name(),
            project: &row.meta.project,
            last_active: &last,
            continues: self.continues_text(&row, true),
            read_with: self.cfg.ai.enabled.then_some(&row.session_id),
        };
        Ok(crate::transcript::brief(&head, &turns))
    }

    /// Read the conversation into `parsed`, from disk if it's here, else from its backup.
    fn read_conversation(&self, key: &str, snapshot: Option<&str>, mut parsed: Parsed) -> Result<(SessionRow, Parsed)> {
        let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
        // Without the file its text is in, a conversation is empty only if the
        // tool counts no steps in it either.
        let no_text = |steps: Option<u32>| match steps {
            Some(0) => why(archive::NO_MESSAGES, crate::t!("这个会话里没有任何对话内容", "There are no messages in this session")),
            Some(_) => anyhow::anyhow!("{}", crate::t!("这个会话的对话记录文件不见了，hibernut 读不出里面的文字", "The file with this session's messages is missing, so hibernut can't read its text")),
            None => anyhow::anyhow!("{}", crate::t!("这个会话里没有任何对话内容", "There are no messages in this session")),
        };
        let agy = row.agent == AgentKind::Agy;
        let mut steps = None;
        let mut here = false;
        if row.state == State::Local && snapshot.is_none() {
            if let Some(root) = self.root(&row.root) {
                let found = match self.find_on_disk(&root, &row.session_id) {
                    // A part of it mustn't pass for the whole conversation.
                    Some(f) if self.may_lack_files(&root, &f)? && !agents::look(&root).unread.is_empty() => None,
                    f => f,
                };
                if let Some(found) = found {
                    if row.agent == AgentKind::Codex {
                        return Ok((row, agents::codex::read(&root, &found, parsed)?));
                    }
                    let rels = found.rels();
                    if let Some(p) = agents::primary_file(row.agent, &row.session_id, &rels) {
                        parsed.read(row.agent, std::fs::File::open(root.path.join(&p))?, None);
                        return Ok((row, parsed.finish()));
                    }
                    readable_format(row.agent, &row.session_id, &rels)?;
                    steps = agy.then(|| agents::agy::steps(&root.path, &row.session_id)).flatten();
                    here = true;
                }
            }
        }
        let snap = match snapshot {
            Some(s) => s.to_string(),
            None if !row.snapshot.is_empty() => row.snapshot.clone(),
            None => match self.index.latest_snapshot(&row.root, &row.session_id)? {
                Some(s) => s.id,
                None if here => return Err(no_text(steps)),
                None => {
                    let root = self.root(&row.root).filter(|_| row.state == State::Local);
                    let unread = root.and_then(|r| first_unread(&r, agents::look(&r).unread));
                    bail!("{}", unread.map_or_else(|| crate::t!("这个会话还没有备份", "This session has no backup yet"), |u| u.text()))
                }
            },
        };
        let m = self.manifest(&snap)?;
        self.find_packs_of(&m)?;
        let rels = m.rels();
        readable_format(row.agent, &row.session_id, &rels)?;
        // Of a version in the backup, its steps were noted as its turns
        // (`agy::describe`), if there was a database to count them in.
        let steps = || if here { steps } else { (agy && rels.contains(&format!("conversations/{}.db", row.session_id))).then_some(m.meta.turns) };
        let p = agents::primary_file(row.agent, &row.session_id, &rels).ok_or_else(|| no_text(steps()))?;
        // The parser takes an error for the end. A copy that can't be read
        // mustn't pass for a conversation without messages.
        let open = |rel: &String| Watched { inner: self.file_reader(m.files.iter().find(|f| f.stat.rel == *rel).unwrap()), error: None };
        let pieces = if row.agent == AgentKind::Codex {
            agents::codex::pieces(&row.session_id, &rels, |rel| {
                let mut r = open(rel);
                let base = agents::codex::base_in(&mut r, rel);
                r.error.map_or(Ok(base), |e| Err(anyhow::anyhow!("{e}")))
            })?
        } else {
            vec![(p, None)]
        };
        for (rel, end) in pieces {
            let mut r = open(&rel);
            parsed.read(m_agent(&m), &mut r, end);
            if let Some(e) = r.error {
                bail!("{e}");
            }
            if parsed.has_picture() {
                break;
            }
        }
        Ok((row, parsed.finish()))
    }

    // ------------------------------------------------------------ Codex forks

    /// Note which of the Codex sessions found on disk go on from which others.
    fn note_forks(&self, found: &[(Root, Found)], unread: bool) -> Result<()> {
        let codex: Vec<_> = found.iter().filter(|(r, _)| r.agent == AgentKind::Codex).collect();
        let mut of: HashMap<String, String> = HashMap::new();
        for (_, f) in &codex {
            let ids = agents::codex::rollout_ids(f.files.iter().map(|s| s.rel.as_str()));
            of.extend(ids.into_iter().map(|id| (id, session_key(&f.root, &f.id))));
        }
        let mut forks: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for (root, f) in &codex {
            let key = session_key(&f.root, &f.id);
            // Archived by another process since the files were listed.
            if matches!(self.index.session_state(&key)?, Some(State::Archived | State::Moved)) {
                continue;
            }
            // One that isn't here has the id of its first rollout.
            let from = agents::codex::needs(root, f).into_iter().map(|id| of.get(&id).cloned().unwrap_or_else(|| session_key(&f.root, &id)));
            let from: Vec<String> = from.filter(|k| *k != key).collect();
            if !from.is_empty() {
                forks.insert(key, from);
            }
        }
        // What a folder that can't be read right now holds is still needed.
        match self.index.kv_get(FORKS)? {
            _ if !unread => self.index.kv_remove(FORKS_UNKNOWN)?,
            None => self.index.kv_set(FORKS_UNKNOWN, "1")?,
            Some(_) => {
                for (fork, from) in self.forks()? {
                    forks.entry(fork).or_insert(from);
                }
            }
        }
        let forks = serde_json::to_string(&forks)?;
        if self.index.kv_get(FORKS)?.as_ref() != Some(&forks) {
            self.index.kv_set(FORKS, &forks)?;
        }
        Ok(())
    }

    /// Codex sessions on this computer at the last scan and not archived since,
    /// and the sessions each can't be opened without: a fork only points to what
    /// was said before. Goes by this note and not by their state, which isn't
    /// certain for one in a folder that can't be read, if the index was made again.
    fn forks(&self) -> Result<HashMap<String, Vec<String>>> {
        Ok(self.index.kv_get(FORKS)?.map(|v| serde_json::from_str(&v)).transpose()?.unwrap_or_default())
    }

    /// Why nobody can tell whether another session goes on from this one: the
    /// folder that it would be in.
    fn forks_unknown(&self, row: &SessionRow) -> Result<Option<Unread>> {
        if row.agent != AgentKind::Codex || self.index.kv_get(FORKS_UNKNOWN)?.is_none() {
            return Ok(None);
        }
        Ok(self.unread().into_iter().find(|u| u.label == row.root))
    }

    /// The sessions a running tool has open, also if nothing was written for
    /// long. Without its file the tool would start a new one at the next
    /// message, with only what comes after. Only Claude Code tells.
    pub(crate) fn open_in_tool(&self) -> HashSet<String> {
        let Some(root) = self.root("claude") else { return HashSet::new() };
        agents::claude::open_sessions(&root.path).iter().map(|id| session_key(&root.label, id)).collect()
    }

    /// Which of `keys` have to stay if the rest of them go: a session that isn't
    /// among them goes on from it, or one of them that has to stay itself does.
    pub(crate) fn still_needed(&self, keys: &[String]) -> Result<HashSet<String>> {
        let forks = self.forks()?;
        let going: HashSet<&String> = keys.iter().collect();
        let mut held: HashSet<String> = HashSet::new();
        loop {
            let before = held.len();
            for (fork, from) in &forks {
                if !going.contains(fork) || held.contains(fork) {
                    held.extend(from.iter().filter(|k| going.contains(k)).cloned());
                }
            }
            if held.len() == before {
                return Ok(held);
            }
        }
    }

    /// A session that is here again needs what it goes on from, also before the
    /// next scan.
    fn remember_fork(&self, key: &str, root: &str, needs: &[String]) -> Result<()> {
        if needs.is_empty() {
            return Ok(());
        }
        let from: Vec<String> = needs.iter().map(|id| Ok(self.session_with(root, id)?.map_or_else(|| session_key(root, id), |r| r.key))).collect::<Result<_>>()?;
        let mut forks: std::collections::BTreeMap<String, Vec<String>> = self.forks()?.into_iter().collect();
        forks.insert(key.to_string(), from);
        self.index.kv_set(FORKS, &serde_json::to_string(&forks)?)
    }

    fn forget_forks(&self, gone: &[String]) -> Result<()> {
        let mut forks: std::collections::BTreeMap<String, Vec<String>> = self.forks()?.into_iter().collect();
        let before = forks.len();
        forks.retain(|k, _| !gone.contains(k));
        if forks.len() < before {
            self.index.kv_set(FORKS, &serde_json::to_string(&forks)?)?;
        }
        Ok(())
    }

    /// Whether another session on disk right now goes on from this one.
    fn needed_on_disk(&self, root: &Root, found: &Found) -> Result<bool> {
        if root.agent != AgentKind::Codex {
            return Ok(false);
        }
        let ids = agents::codex::rollout_ids(found.files.iter().map(|f| f.rel.as_str()));
        let all = agents::discover(root)?;
        Ok(all.iter().any(|f| f.id != found.id && agents::codex::needs(root, f).iter().any(|n| ids.contains(n))))
    }

    /// For deleting: the Codex sessions of this computer, here or put away, and
    /// the sessions each goes on from.
    fn all_forks(&self) -> Result<HashMap<String, Vec<String>>> {
        let mut forks = self.forks()?;
        for k in forks.values_mut().flatten() {
            // One that was put away before a scan could tell whose rollout it is.
            let r = k.split_once(':').map(|(root, id)| self.session_with(root, id)).transpose()?;
            if let Some(r) = r.flatten() {
                *k = r.key;
            }
        }
        let f = Filter { agent: Some(AgentKind::Codex), states: vec![State::Archived, State::Moved, State::Gone], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for row in self.index.list_sessions(&f)?.0 {
            let Some(s) = self.put_away_snapshot(&row)? else { continue };
            let mut from = vec![];
            for id in self.manifest(&s.id)?.needs {
                from.extend(self.session_with(&row.root, &id)?.map(|r| r.key).filter(|k| *k != row.key));
            }
            if !from.is_empty() {
                forks.insert(row.key, from);
            }
        }
        Ok(forks)
    }

    /// The session a Codex rollout is part of: its id, unless an earlier prompt
    /// was edited. Then only the names of the files tell, in backups or on disk.
    fn session_with(&self, root: &str, rollout: &str) -> Result<Option<SessionRow>> {
        if let Some(r) = self.index.session(&session_key(root, rollout))? {
            return Ok(Some(r));
        }
        let mut st = self.index.conn.prepare("SELECT id, session_id FROM snapshots WHERE root=?1 AND instr(manifest, ?2 || '.jsonl')>0 ORDER BY created DESC")?;
        let found = st.query_map([root, rollout], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        for (snapshot, id) in found {
            let m = self.manifest(&snapshot)?;
            if agents::codex::rollout_ids(m.files.iter().map(|f| f.stat.rel.as_str())).contains(rollout) {
                return self.index.session(&session_key(root, &id));
            }
        }
        let here = self.root(root).map(|r| agents::discover(&r)).transpose()?.unwrap_or_default();
        let of = here.iter().find(|f| agents::codex::rollout_ids(f.files.iter().map(|s| s.rel.as_str())).contains(rollout));
        of.map_or(Ok(None), |f| self.index.session(&session_key(root, &f.id)))
    }

    /// The session a Codex fork goes on from.
    pub fn continues_from(&self, row: &SessionRow) -> Result<Option<SessionRow>> {
        if row.agent != AgentKind::Codex {
            return Ok(None);
        }
        if let Some((root, id)) = self.forks()?.get(&row.key).and_then(|from| from.first()?.split_once(':')) {
            return self.session_with(root, id);
        }
        let Some(s) = self.put_away_snapshot(row)?.filter(|_| row.state != State::Local) else { return Ok(None) };
        let Some(id) = self.manifest(&s.id)?.needs.into_iter().next() else { return Ok(None) };
        Ok(self.session_with(&row.root, &id)?.filter(|r| r.key != row.key))
    }

    /// `continues_from` as a line above the conversation, which starts at the fork.
    pub fn continues_text(&self, row: &SessionRow, hide: bool) -> Option<String> {
        let from = self.continues_from(row).ok()??;
        let title = crate::redact::for_output(&from.meta.title, hide);
        Some(crate::t!("接着「{title}」往下聊（{}）", "Continues from “{title}” ({})", from.session_id))
    }

    // --------------------------------------------------------------- archive

    /// 收起 or 移走: back up (if needed), verify, then remove the original files.
    /// Works in batches, so it never needs much free disk space at once.
    /// Archives exactly `keys`; `select_archive` tells which those should be.
    /// A session or batch that fails is in the report, next to what was done.
    pub fn archive(&mut self, keys: &[String], mode: ArchiveMode, dry_run: bool, progress: Progress) -> Result<ArchiveReport> {
        // Decide from what's on disk right now, not a stale index.
        self.scan(progress)?;
        self.archive_scanned(keys, mode, dry_run, progress)
    }

    pub(crate) fn archive_scanned(&mut self, keys: &[String], mode: ArchiveMode, dry_run: bool, progress: Progress) -> Result<ArchiveReport> {
        let mut rep = ArchiveReport { mode, dry_run, ..Default::default() };
        if mode == ArchiveMode::Move {
            anyhow::ensure!(
                !self.cfg.destinations.is_empty(),
                "{}",
                crate::t!("移走前要先添加备份位置（移动硬盘、NAS 或网盘）", "Add a backup location first (drive, NAS, or cloud storage) before moving sessions out")
            );
        }
        let started = now_ms();
        let in_use_cutoff = started - self.cfg.in_use_minutes as i64 * 60_000;
        let mut ok: Vec<(String, u64)> = vec![];
        // Already put away: only where the compressed copy lives changes.
        let mut shift: Vec<(String, u64)> = vec![];
        let open = self.open_in_tool();
        for key in keys {
            let Some(row) = self.index.session(key)? else {
                rep.add(self.archive_item(key, archive::NOT_FOUND, crate::t!("找不到", "Not found")));
                continue;
            };
            let mine = row.device == self.cfg.device_id;
            if mine && ((row.state == State::Archived && mode == ArchiveMode::Move) || (row.state == State::Moved && mode == ArchiveMode::Keep)) {
                shift.push((key.clone(), row.size));
            } else if mine && row.state == if mode == ArchiveMode::Keep { State::Archived } else { State::Moved } {
                rep.add(self.archive_item(key, archive::ALREADY, archive::already_text(row.state)));
            } else if row.state != State::Local || !mine {
                rep.add(self.archive_item(key, archive::NOT_HERE, crate::t!("不在本机", "Not on this computer")));
            } else if row.mtime >= in_use_cutoff {
                rep.add(self.archive_item(key, archive::IN_USE, crate::t!("正在使用", "In use")));
            } else if open.contains(key) {
                rep.add(self.archive_item(key, archive::IN_USE, archive::open_text()));
            } else {
                ok.push((key.clone(), row.size));
            }
        }
        let held = self.still_needed(&ok.iter().map(|k| k.0.clone()).collect::<Vec<_>>())?;
        ok.retain(|(key, _)| !held.contains(key));
        for key in keys.iter().filter(|k| held.contains(*k)) {
            rep.add(self.archive_item(key, archive::NEEDED, archive::needed_text()));
        }
        if dry_run {
            let raw: u64 = ok.iter().map(|k| k.1).sum();
            let ratio = self.ratio_or_estimate().max(1.0);
            rep.originals_removed_bytes = raw;
            rep.freed = match mode {
                ArchiveMode::Move => raw,
                ArchiveMode::Keep => (raw as f64 * (1.0 - 1.0 / ratio)) as u64,
            };
            rep.store_growth_bytes = raw - rep.freed;
            // A hibernated session moving out gives back the packs no other
            // hibernated session still needs.
            if mode == ArchiveMode::Move && !shift.is_empty() {
                let keys: Vec<String> = shift.iter().map(|k| k.0.clone()).collect();
                rep.freed += self.freed_if_moved(&keys)?;
            }
            if mode == ArchiveMode::Keep && !shift.is_empty() {
                let mut need: HashSet<String> = HashSet::new();
                for (k, _) in &shift {
                    if let Some(row) = self.index.session(k)? {
                        if let Some(s) = self.put_away_snapshot(&row)? {
                            need.extend(self.packs_of(&self.manifest(&s.id)?)?);
                        }
                    }
                }
                let sizes: HashMap<String, u64> = self.index.packs()?.into_iter().map(|p| (p.0, p.1)).collect();
                for p in need {
                    if !self.store.local.exists(&pack_key(&p))? {
                        rep.fetched += sizes.get(&p).copied().unwrap_or(0);
                    }
                }
            }
            rep.archived = ok.into_iter().chain(shift).map(|k| k.0).collect();
            return Ok(rep);
        }
        if mode == ArchiveMode::Move && self.store.remotes.is_empty() {
            // Not one could be opened. Don't pack anything here for nothing.
            let why = backend::unreachable_text(&self.archive_place(mode), self.cfg.destinations.iter().any(|d| d.kind.is_cloud()));
            for (k, _) in ok.iter().chain(&shift) {
                rep.add(self.archive_item(k, archive::UNREACHABLE, why.clone()));
            }
            return Ok(rep);
        }
        self.check_recovery_key(keys)?;
        // A fork goes first: if it can't, what it needs stays as well.
        let order = forks_first(&self.forks()?);
        ok.sort_by_key(|k| order.get(&k.0).copied().unwrap_or(0));
        // Count their tokens while the files (or the copies here) still exist.
        let chosen: Vec<String> = ok.iter().chain(&shift).map(|k| k.0.clone()).collect();
        let counted = self.count_sessions(&chosen).unwrap_or_default();
        if !shift.is_empty() {
            let keys: Vec<String> = shift.into_iter().map(|k| k.0).collect();
            if let Err(e) = self.shift(&keys, mode, &mut rep, progress) {
                for k in &keys {
                    if !rep.archived.contains(k) && rep.not_archived().all(|i| i.key != *k) {
                        rep.add(self.archive_item(k, code_of(&e), format!("{e:#}")));
                    }
                }
            }
        }
        let before = self.store.local.usage().unwrap_or(0);
        let total = ok.len();
        let mut done = 0;
        let mut i = 0;
        while i < ok.len() {
            let free = crate::util::free_space(&self.paths.data_dir);
            let budget = free.map(|f| (f / 2).min(BATCH_MAX)).unwrap_or(BATCH_MAX);
            // 收起 keeps a compressed copy here; 移走 needs room while uploading.
            if free.map(|f| f < ok[i].1.min(BATCH_MAX) + (64 << 20)).unwrap_or(false) {
                for (k, _) in &ok[i..] {
                    rep.add(self.archive_item(k, archive::DISK_FULL, crate::t!("磁盘空间不足，请清理后再试", "Not enough disk space — free up space and retry")));
                }
                break;
            }
            let mut batch = vec![];
            let mut sum = 0;
            while i < ok.len() && (batch.is_empty() || sum + ok[i].1 <= budget) {
                sum += ok[i].1;
                batch.push(ok[i].0.clone());
                i += 1;
            }
            let (batch, present, _lock) = match self.ready_to_archive(batch.clone(), mode, &mut rep, progress) {
                Ok(r) => r,
                Err(e) => {
                    let code = code_of(&e);
                    // A full disk or a missing destination won't be better for the rest.
                    let stop = code == archive::DISK_FULL || mode == ArchiveMode::Move;
                    let rest = if stop { &ok[i..] } else { &[] };
                    for k in batch.iter().chain(rest.iter().map(|k| &k.0)) {
                        if rep.not_archived().all(|it| it.key != *k) {
                            rep.add(self.archive_item(k, code, format!("{e:#}")));
                        }
                    }
                    if stop {
                        break;
                    }
                    continue;
                }
            };
            for key in &batch {
                let at = done;
                done += 1;
                match self.archive_one(key, mode, present.as_deref(), started, &|stage| progress(stage, at, total, key)) {
                    Ok(n) => {
                        // Only saves reading it again later; never a reason to stop here.
                        if let (true, Ok(Some(r))) = (counted.contains(key), self.index.session(key)) {
                            let _ = self.index.set_usage_file(&r.root, &usage_mark(&r), 0, 0);
                        }
                        rep.originals_removed_bytes += n;
                        rep.archived.push(key.clone());
                    }
                    Err(e) => rep.add(self.archive_item(key, code_of(&e), format!("{e:#}"))),
                }
            }
        }
        progress("archive", total, total, "");
        if mode == ArchiveMode::Move && !rep.archived.is_empty() {
            let _ = self.offload_local();
        }
        let after = self.store.local.usage().unwrap_or(0);
        rep.store_growth_bytes = after.saturating_sub(before);
        rep.freed += rep.originals_removed_bytes.saturating_sub(rep.store_growth_bytes);
        Ok(rep)
    }

    /// Back up a batch and, to move it out, get it to every destination. Hands
    /// back those that made it, what the destinations hold, and the lock to
    /// remove the originals under. An error is one for the whole batch.
    fn ready_to_archive(&mut self, batch: Vec<String>, mode: ArchiveMode, rep: &mut ArchiveReport, progress: Progress) -> Result<(Vec<String>, Option<Vec<HashSet<String>>>, FileLock)> {
        let backed = self.backup(Some(&batch), if mode == ArchiveMode::Keep { "archive" } else { "move" }, progress)?;
        for ((key, why), code) in backed.failed.iter().zip(&backed.failed_codes) {
            rep.add(self.archive_item(key, code, why.clone()));
        }
        let mut good = vec![];
        {
            let _lock = self.lock()?;
            for key in batch.into_iter().filter(|k| backed.failed.iter().all(|f| f.0 != *k)) {
                match self.pin(&key) {
                    Ok(()) => good.push(key),
                    Err(e) => rep.add(self.archive_item(&key, code_of(&e), format!("{e:#}"))),
                }
            }
        }
        let _ = crate::recall::index_keys_incremental(self, &good);
        let present = if mode == ArchiveMode::Move && !good.is_empty() {
            all_synced(&self.sync(progress)?)?;
            Some(self.remote_pack_sets()?)
        } else {
            None
        };
        Ok((good, present, self.lock()?))
    }

    /// 收起 ↔ 移走 for sessions already put away: move the compressed copy
    /// between this computer and the backup locations. Nothing in the tool's
    /// folder changes.
    fn shift(&mut self, keys: &[String], mode: ArchiveMode, rep: &mut ArchiveReport, progress: Progress) -> Result<()> {
        let before = self.store.local.usage().unwrap_or(0);
        let (from, to) = if mode == ArchiveMode::Move { (State::Archived, State::Moved) } else { (State::Moved, State::Archived) };
        if mode == ArchiveMode::Move {
            let _ = crate::recall::index_keys_incremental(self, keys);
        }
        let present = if mode == ArchiveMode::Move {
            all_synced(&self.sync(progress)?)?;
            self.remote_pack_sets()?
        } else {
            vec![]
        };
        {
            let _lock = self.lock()?;
            for (i, key) in keys.iter().enumerate() {
                progress("archive", i, keys.len(), key);
                let r = (|| -> Result<()> {
                    let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
                    let snap = self.put_away_snapshot(&row)?.with_context(|| crate::t!("这个会话没有备份", "This session has no backup"))?;
                    let m = self.manifest(&snap.id)?;
                    self.find_packs_of(&m)?;
                    self.check_complete(&m).map_err(unverified)?;
                    let packs = self.packs_of(&m)?;
                    if mode == ArchiveMode::Move {
                        self.check_present(&packs, &present).map_err(unverified)?;
                    } else {
                        for p in &packs {
                            rep.fetched += self.store.ensure_local(p)?;
                        }
                    }
                    // It may have been woken while this was syncing or fetching.
                    if !self.index.change_state(key, from, to)? {
                        return Err(why(archive::CHANGED, crate::t!("状态刚刚变了，先跳过", "It changed in the meantime; skipped")));
                    }
                    Ok(())
                })();
                match r {
                    Ok(()) => rep.archived.push(key.clone()),
                    Err(e) => rep.add(self.archive_item(key, code_of(&e), format!("{e:#}"))),
                }
            }
        }
        if mode == ArchiveMode::Move {
            self.offload_local()?;
        }
        let after = self.store.local.usage().unwrap_or(0);
        rep.freed += before.saturating_sub(after);
        Ok(())
    }

    /// Bytes given back here if these hibernated sessions moved out. Packs
    /// hold several sessions, so a pack goes only once none of the rest of
    /// the hibernated sessions need it.
    fn freed_if_moved(&self, keys: &[String]) -> Result<u64> {
        let packs_of_key = |k: &str| -> Result<HashSet<String>> {
            let Some(row) = self.index.session(k)? else { return Ok(HashSet::new()) };
            let Some(s) = self.put_away_snapshot(&row)? else { return Ok(HashSet::new()) };
            self.packs_of(&self.manifest(&s.id)?)
        };
        let moving: HashSet<&String> = keys.iter().collect();
        let mut keep: HashSet<String> = HashSet::new();
        for k in self.hibernated_keys()? {
            if !moving.contains(&k) {
                keep.extend(packs_of_key(&k)?);
            }
        }
        let mut gone: HashSet<String> = HashSet::new();
        for k in keys {
            gone.extend(packs_of_key(k)?.into_iter().filter(|p| !keep.contains(p)));
        }
        let sizes: HashMap<String, u64> = self.index.packs()?.into_iter().map(|p| (p.0, p.1)).collect();
        let mut n = 0;
        for p in gone {
            if self.store.local.exists(&pack_key(&p))? {
                n += sizes.get(&p).copied().unwrap_or(0);
            }
        }
        Ok(n)
    }

    /// Every session hibernating on this computer.
    pub fn hibernated_keys(&self) -> Result<Vec<String>> {
        let f = Filter { states: vec![State::Archived], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        Ok(self.index.list_sessions(&f)?.0.into_iter().map(|r| r.key).collect())
    }

    /// `started`: when archiving was asked for.
    /// `stage`: tells that checking ("verify") and removing ("archive") start.
    fn archive_one(&mut self, key: &str, mode: ArchiveMode, present: Option<&[HashSet<String>]>, started: i64, stage: &dyn Fn(&str)) -> Result<u64> {
        stage("verify");
        // Restored files keep their old time, so only this tells that the user
        // wants it back since: a long run or an upload may take hours.
        let woken = self.index.kv_get(&format!("woken:{key}"))?.and_then(|v| v.parse::<i64>().ok());
        if woken.is_some_and(|t| t > started) {
            return Err(why(archive::GRACE, archive::grace_text()));
        }
        let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
        if matches!(row.state, State::Archived | State::Moved) {
            // By another process, since this one looked.
            return Err(why(archive::ALREADY, archive::already_text(row.state)));
        }
        // Or its files would look as if the tool had removed them.
        self.check_finished(key)?;
        let root = self.root(&row.root).with_context(|| crate::t!("未知的会话位置", "Unknown session location"))?;
        let found = self.find_whole(&root, &row.session_id)?.ok_or_else(|| why(archive::CHANGED, crate::t!("原文件已经不在了", "The original files are already gone")))?;
        if let Some(u) = self.forks_unknown(&row)? {
            bail!("{}", u.text());
        }
        // Last check right before deleting: still idle, and no open SQLite write-ahead log.
        let in_use_cutoff = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        if found.mtime() >= in_use_cutoff {
            return Err(crate::archive::in_use_error().into());
        }
        if found.files.iter().any(|f| f.rel.ends_with("-wal") && f.size > 0) {
            return Err(why(archive::IN_USE, crate::t!("数据库正在使用（存在 -wal 文件），请关闭工具后再试", "Database is still open (-wal file) — close the tool first")));
        }
        let snap = self.current_snapshot(&row.root, &row.session_id)?.filter(|s| s.device == self.cfg.device_id);
        let snap = snap.with_context(|| crate::t!("还没有备份，请先备份再归档", "Not backed up yet. Back it up before archiving"))?;
        let m = self.manifest(&snap.id)?;
        self.check_complete(&m).map_err(unverified)?;
        let packs = self.packs_of(&m)?;
        match mode {
            // Its compressed copy must live on this computer.
            ArchiveMode::Keep => {
                for p in &packs {
                    self.store.ensure_local(p)?;
                }
            }
            // Every destination must hold every piece before the original goes.
            ArchiveMode::Move => self.check_present(&packs, present.unwrap_or(&[])).map_err(unverified)?,
        }
        // Every file on disk must be in the snapshot, byte for byte, and restorable.
        for stat in &found.files {
            let e = m.files.iter().find(|e| e.stat.rel == stat.rel).ok_or_else(|| why(archive::CHANGED, crate::t!("备份缺少 {}", "The backup is missing {}", stat.rel)))?;
            if stat.link != e.stat.link {
                return Err(why(archive::CHANGED, crate::t!("{} 和备份不一致", "{} doesn't match the backup", stat.rel)));
            }
            if stat.link.is_some() {
                continue;
            }
            let disk = hash_file(&root.path.join(&stat.rel))?;
            if disk != e.hash {
                return Err(why(archive::CHANGED, crate::t!("{} 和备份不一致", "{} doesn't match the backup", stat.rel)));
            }
            // Read the whole file back out of the backup; every chunk and the whole file are checked.
            let failed = || crate::t!("{} 还原校验失败", "{} failed the restore check", stat.rel);
            let n = std::io::copy(&mut self.file_reader(e), &mut std::io::sink()).with_context(failed).map_err(unverified)?;
            if n != e.stat.size {
                return Err(why(archive::VERIFY_FAILED, failed()));
            }
        }
        // What was just read back may only be in memory yet: a power cut would
        // take the backup, and the original would be gone as well.
        let places: Vec<&dyn Backend> = match mode {
            ArchiveMode::Keep => vec![self.store.local.as_ref()],
            ArchiveMode::Move => self.store.remotes.iter().map(|r| r.as_ref()).collect(),
        };
        let lists = packs.iter().map(|p| format!("index/{p}"));
        let needed: Vec<String> = packs.iter().map(|p| pack_key(p)).chain(lists).chain([format!("snapshots/{}/{}", snap.device, snap.id)]).collect();
        for place in places {
            for k in &needed {
                // A list that is missing there isn't needed: this computer knows it.
                if k.starts_with("packs/") || place.exists(k)? {
                    place.persist(k).map_err(unverified)?;
                }
            }
        }
        // It may have been opened or forked while this was running.
        if self.open_in_tool().contains(key) {
            return Err(why(archive::IN_USE, archive::open_text()));
        }
        if self.needed_on_disk(&root, &found)? {
            return Err(why(archive::NEEDED, archive::needed_text()));
        }
        stage("archive");
        self.index.durable(true)?;
        let removed = self.remove_originals(&root, &row, &found, || {
            self.index.set_backed_up(key, &snap.id, row.backed_up.max(snap.created))?;
            self.index.set_state(key, if mode == ArchiveMode::Keep { State::Archived } else { State::Moved })?;
            self.forget_forks(std::slice::from_ref(&row.key))
        });
        let _ = self.index.durable(false);
        removed
    }

    fn unfinished(&self, key: &str) -> Result<bool> {
        Ok(self.index.kv_get(&format!("{UNFINISHED}{key}"))?.is_some())
    }

    fn check_finished(&self, key: &str) -> Result<()> {
        if !self.unfinished(key)? {
            return Ok(());
        }
        // See `recover_unfinished`.
        let away = key.split(':').next().and_then(|label| self.root(label)).filter(|r| !r.path.exists());
        let text = match away {
            Some(r) => crate::t!(
                "上次恢复或归档没有完成，而 {} 现在不在。如果它在移动硬盘上，请先连接；否则请先打开一次该工具，再试一次。",
                "Restoring or archiving it was interrupted, and {} isn't there now. If it's on an external drive, connect that. Otherwise open the tool once, then try again.",
                r.path.display()
            ),
            None => crate::t!("上次恢复或归档没有完成。请关闭正在使用它的工具后再试。", "Restoring or archiving it was interrupted. Close the tool that uses it and try again."),
        };
        Err(why(archive::UNFINISHED, text))
    }

    fn note_unfinished(&self, key: &str, swap: &Swap) -> Result<()> {
        self.index.kv_set(&format!("{UNFINISHED}{key}"), &serde_json::to_string(swap)?)
    }

    fn note_finished(&self, key: &str) -> Result<()> {
        self.index.kv_remove(&format!("{UNFINISHED}{key}"))
    }

    /// Complete or undo what hibernut was doing with a session's files when it
    /// was stopped. Scans and backups leave such a session alone until then.
    fn finish_interrupted(&self) -> Result<()> {
        if self.index.kv_with(UNFINISHED)?.is_empty() {
            return Ok(());
        }
        match FileLock::alone(&self.paths.lock_file())? {
            Some(_lock) => self.recover_unfinished(),
            // Whoever has it may be at work on them.
            None => Ok(()),
        }
    }

    /// Only with a fresh lock: then whoever wrote the notes is gone.
    fn recover_unfinished(&self) -> Result<()> {
        for (k, v) in self.index.kv_with(UNFINISHED)? {
            // On a drive that isn't there now: nothing can be told yet.
            let label = k[UNFINISHED.len()..].split(':').next().unwrap_or_default();
            if self.root(label).is_some_and(|r| !r.path.exists()) {
                continue;
            }
            // One that doesn't work now (a file is open) is tried again next time.
            if let Ok(mut swap) = serde_json::from_str::<Swap>(&v) {
                if swap.settle().is_err() {
                    continue;
                }
                self.index.kv_set(&k, &serde_json::to_string(&swap)?)?;
                if swap.clean().is_err() {
                    continue;
                }
            }
            self.index.kv_remove(&k)?;
        }
        Ok(())
    }

    /// Delete a session's files from the agent's folder: all of them, together
    /// with `commit`, or none.
    fn remove_originals(&self, root: &Root, row: &SessionRow, found: &Found, commit: impl FnOnce() -> Result<()>) -> Result<u64> {
        self.check_finished(&row.key)?;
        ensure_all_own(root, found)?;
        let own_dirs = agents::own_dirs(root, found);
        let freed = found.files.iter().filter(|s| !agents::is_link(&root.path.join(&s.rel))).map(|s| s.size).sum();
        let files = found.files.iter().map(|s| {
            let p = root.path.join(&s.rel);
            let was = match size_and_time(&p) {
                // Only the link goes, whatever became of the file it leads to.
                Some(st) if agents::is_link(&p) => Some(st),
                Some(st) if s.link.is_none() && stamp_matches_stat(st, s.size, s.mtime) => Some(st),
                _ => Some(Stamp::stale(s.size)),
            };
            (p, false, was)
        });
        let mut swap = Swap::new(files);
        swap.stage = Stage::Renaming;
        self.note_unfinished(&row.key, &swap)?;
        let done = swap.run().and_then(|()| {
            let tx = self.index.begin()?;
            commit()?;
            swap.stage = Stage::Done;
            self.note_unfinished(&row.key, &swap)?;
            Ok(tx.commit()?)
        });
        if let Err(e) = done {
            // If this fails too, the note stays for `finish_interrupted`.
            if let Err(u) = swap.undo() {
                let text = crate::t!("它的文件没有全部放回原处：{u:#}。请关闭正在使用它的工具后再试。", "Not all of its files are back in place: {u:#}. Close the tool that uses it and try again.");
                return Err(why(archive::UNFINISHED, text));
            }
            self.note_finished(&row.key)?;
            return Err(e);
        }
        if swap.clean().is_ok() {
            self.note_finished(&row.key)?;
        }
        let mut dirs: HashSet<PathBuf> = HashSet::new();
        for stat in &found.files {
            let p = root.path.join(&stat.rel);
            let mut d = p.parent().map(Path::to_path_buf);
            while let Some(dir) = d {
                if dir == root.path || !dir.starts_with(&root.path) {
                    break;
                }
                dirs.insert(dir.clone());
                d = dir.parent().map(Path::to_path_buf);
            }
        }
        // Those that were empty before, too: they'd look like a session.
        dirs.extend(own_dirs.iter().filter(|d| !agents::is_link(d)).flat_map(walkdir::WalkDir::new).flatten().filter(|e| e.file_type().is_dir()).map(|e| e.into_path()));
        // Remove now-empty session folders, deepest first; never the agent's top folders.
        let keep: HashSet<PathBuf> = ["conversations", "brain", "annotations", "sessions", "archived_sessions"]
            .iter()
            .map(|d| root.path.join(d))
            .collect();
        let mut dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| !keep.contains(d)).collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for d in dirs {
            if own_dirs.iter().any(|own| d.starts_with(own)) {
                let _ = std::fs::remove_dir(&d);
            }
        }
        Ok(freed)
    }

    /// 删除: remove sessions for good — the original files and every backed-up
    /// version. Destinations drop them at the next sync.
    pub fn delete(&mut self, keys: &[String], progress: Progress) -> Result<DeleteReport> {
        let mut rep = DeleteReport::default();
        let lock = self.lock()?;
        self.scan_found(progress)?;
        self.note_own_versions()?;
        // What a deleted session used was still used: keep its counts (numbers only).
        let _ = self.count_sessions(keys);
        let me = self.cfg.device_id.clone();
        let in_use_cutoff = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        let before = self.store.local.usage().unwrap_or(0);
        let mut freed = HashSet::new();
        // Codex can't open a fork without what it goes on from, ever again.
        let forks = self.all_forks()?;
        let order = forks_first(&forks);
        let mut keys = keys.to_vec();
        keys.sort_by_key(|k| order.get(k).copied().unwrap_or(0));
        {
            let _lock = lock;
            let total = keys.len();
            for (i, key) in keys.iter().enumerate() {
                progress("delete", i, total, key);
                if let Err(e) = self.check_finished(key) {
                    rep.skipped_other.push((key.clone(), format!("{e:#}")));
                    continue;
                }
                let Some(row) = self.index.session(key)? else {
                    rep.skipped_other.push((key.clone(), crate::t!("找不到", "Not found")));
                    continue;
                };
                if forks.iter().any(|(fork, from)| from.contains(key) && !rep.deleted.contains(fork)) {
                    rep.skipped_other.push((key.clone(), archive::needed_text()));
                    continue;
                }
                if row.device != me {
                    rep.skipped_other.push((key.clone(), crate::t!("原文件在另一台电脑上，请到那台电脑删除", "On another computer — delete it there")));
                    continue;
                }
                if let Some(u) = self.forks_unknown(&row)? {
                    rep.skipped_other.push((key.clone(), u.text()));
                    continue;
                }
                if row.state == State::Local {
                    let root = self.root(&row.root).with_context(|| crate::t!("未知的会话位置", "Unknown session location"))?;
                    let found = match self.find_whole(&root, &row.session_id) {
                        Ok(f) => f,
                        Err(e) => {
                            rep.skipped_other.push((key.clone(), format!("{e:#}")));
                            continue;
                        }
                    };
                    if let Some(found) = found {
                        if found.mtime() >= in_use_cutoff || self.open_in_tool().contains(key) {
                            rep.skipped_in_use.push(key.clone());
                            continue;
                        }
                        if self.needed_on_disk(&root, &found)? {
                            rep.skipped_other.push((key.clone(), archive::needed_text()));
                            continue;
                        }
                        match self.remove_originals(&root, &row, &found, || Ok(())) {
                            Ok(n) => rep.freed += n,
                            Err(e) => {
                                rep.skipped_other.push((key.clone(), format!("{e:#}")));
                                continue;
                            }
                        }
                    }
                }
                let mine: Vec<SnapshotRow> = self.index.snapshots_of(&row.root, &row.session_id)?.into_iter().filter(|s| s.device == me).collect();
                self.record_deleted(&mine.iter().map(|s| s.id.clone()).collect::<Vec<_>>())?;
                // All of it or nothing, if hibernut is stopped here.
                let tx = self.index.begin()?;
                for s in mine {
                    freed.extend(self.packs_of(&self.manifest(&s.id)?)?);
                    self.store.delete_manifest(&s.device, &s.id)?;
                    let _ = self.store.delete_recall_packs(&s.device, &s.id);
                    self.index.remove_snapshot(&s.id)?;
                }
                self.index.remove_session(key)?;
                tx.commit()?;
                rep.deleted.push(key.clone());
            }
            progress("delete", total, total, "");
            self.forget_forks(&rep.deleted)?;
        }
        if !rep.deleted.is_empty() {
            // If it can't be done now, the next scan does it.
            let _ = self.index.purge();
            // It has the names of their files. The next scan makes it again.
            let _ = std::fs::remove_file(self.paths.folders_file());
            // Reclaim the backup space now; sync then removes it from destinations.
            self.reclaim(freed, false, progress)?;
            if !self.cfg.destinations.is_empty() {
                rep.not_synced = match self.sync(progress) {
                    Ok(done) => done.into_iter().filter(|r| r.error.is_some()).map(|r| r.destination).collect(),
                    Err(_) => self.cfg.destinations.iter().map(|d| d.name.clone()).collect(),
                };
            }
        }
        let after = self.store.local.usage().unwrap_or(0);
        rep.freed += before.saturating_sub(after);
        Ok(rep)
    }

    /// Stop using a destination. Refused while 移走 sessions depend on it alone.
    pub fn remove_destination(&mut self, name: &str) -> Result<()> {
        anyhow::ensure!(self.cfg.destinations.iter().any(|d| d.name == name), "{}", crate::t!("找不到叫 {name} 的备份位置，请检查名称", "No backup location named {name}. Check the name."));
        let f = Filter { states: vec![State::Moved], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        let moved = self.index.list_sessions(&f)?.1;
        let others = self.cfg.destinations.iter().filter(|d| d.name != name).count();
        anyhow::ensure!(
            moved == 0 || others > 0,
            "{}",
            crate::t!(
                "还有 {moved} 个已归档的会话只存在「{name}」里。先把它们恢复到本机或删除，再移除。",
                "Archived sessions that exist only in “{name}”: {moved}. Restore or delete them first, then remove it."
            )
        );
        self.fetch_for_hibernated()?;
        let at_hand = self.store.remotes.iter().position(|r| r.label() == name).is_some_and(|i| self.known_place(i).unwrap_or(false));
        let kept = self.store.remotes.iter().filter(|r| r.label() != name);
        let all_open = kept.clone().count() == others;
        // Other locations that may have it all, but aren't connected.
        let mut away = self.not_connected()?;
        let connected = !away.iter().any(|d| d == name);
        away.retain(|d| d != name);
        let away = away.join(", ");
        let new = self.index.kv_get(&format!("sync:{name}"))?.is_none();
        let mut holds = None;
        let mut present = None;
        let mut only_here = vec![];
        let ids = self.short_ids()?;
        let f = Filter { states: vec![State::Moved, State::Archived, State::Gone], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for row in self.index.list_sessions(&f)?.0 {
            // Those a tool deleted don't stand in the way of removing the only
            // location, or a lost one.
            if row.state == State::Gone && (others == 0 || !at_hand) {
                continue;
            }
            let Some(s) = self.put_away_snapshot(&row)? else { continue };
            // Syncing copies only this computer's versions to the others.
            if row.state == State::Gone && s.device != self.cfg.device_id {
                continue;
            }
            let m = self.manifest(&s.id)?;
            let packs = self.packs_of(&m)?;
            let whole = self.check_complete(&m).is_ok();
            // Nor do those that can't be woken from here either.
            if row.state == State::Gone && !whole || row.state == State::Archived && whole && packs.iter().all(|p| self.store.pack_is_local(p)) {
                continue;
            }
            if present.is_none() {
                let it = self.store.remotes.iter().find(|r| r.label() == name && (at_hand || new && r.exists("hibernut.json").unwrap_or(false)));
                holds = it.and_then(|r| pack_set(r.as_ref()).ok());
                present = Some(kept.clone().map(|r| pack_set(r.as_ref())).collect::<Result<Vec<_>>>()?);
            }
            // It has nothing of this one: nothing is lost with it.
            if holds.as_ref().is_some_and(|h| whole && packs.iter().all(|p| !h.contains(&pack_key(p)))) {
                continue;
            }
            let there = present.as_deref().unwrap_or_default();
            if !all_open || there.is_empty() || !whole || self.check_present(&packs, there).is_err() {
                only_here.push(short_name(&ids, &row));
            }
        }
        let n = only_here.len();
        let list = some_of(only_here);
        anyhow::ensure!(
            n == 0 || away.is_empty() || connected,
            "{}",
            crate::t!(
                "{name} 和 {away} 都没有连接，有 {n} 个会话可能只在其中一处。请先连接 {away}，再移除 {name}。如果它们都已经彻底丢失，请先删除这些会话：{list}",
                "Neither {name} nor {away} is connected, and {n} session(s) may exist in only one of them. Connect {away} first, then remove {name}. If all of them are lost for good, delete these sessions first: {list}"
            )
        );
        anyhow::ensure!(
            n == 0 || away.is_empty(),
            "{}",
            crate::t!(
                "{away} 没有连接，无法确认其中有没有这 {n} 个会话的完整备份。请先连接 {away}，再移除 {name}：{list}",
                "{away} isn't connected, so hibernut can't tell whether it has a full backup of {n} session(s). Connect {away} first, then remove {name}: {list}"
            )
        );
        anyhow::ensure!(
            n == 0,
            "{}",
            crate::t!(
                "有 {n} 个会话还没有完整复制到其他备份位置。请先同步，再移除。如果 {name} 已经彻底丢失，请先删除这些会话：{list}",
                "Not yet fully copied to your other backup locations: {n} session(s). Sync first, then remove this one. If {name} is lost for good, delete them first: {list}"
            )
        );
        self.cfg.destinations.retain(|d| d.name != name);
        self.save_config()?;
        self.forget_destination(name)
    }

    /// Another destination may get the same name later.
    pub fn forget_destination(&self, name: &str) -> Result<()> {
        ["added", "sync", "sync-error", "holds", "synced", "relied-on", "looked-for", "damaged"].iter().try_for_each(|k| self.index.kv_remove(&format!("{k}:{name}")))
    }

    /// Every piece of this version is in some pack.
    fn check_complete(&self, m: &Manifest) -> Result<()> {
        for h in m.files.iter().flat_map(|f| &f.chunks) {
            anyhow::ensure!(self.index.chunk(h)?.is_some(), "{}", missing_chunk(h));
        }
        Ok(())
    }

    /// An index that was made again while a backup location was away doesn't
    /// know the packs that are only there. Look for them before reading this.
    fn find_packs_of(&self, m: &Manifest) -> Result<()> {
        if self.check_complete(m).is_err() {
            self.add_listed_packs()?;
        }
        Ok(())
    }

    /// Every destination has these packs, for good.
    fn check_present(&self, packs: &HashSet<String>, present: &[HashSet<String>]) -> Result<()> {
        for p in packs {
            let ok = present.iter().all(|set| set.contains(&pack_key(p))) && !self.index.is_deleted(p)?;
            anyhow::ensure!(ok, "{}", crate::t!("备份位置还没有完整副本，请先完成备份", "Backup copy isn't complete yet — run a backup first"));
        }
        Ok(())
    }

    /// Packs holding any chunk of this manifest.
    fn packs_of(&self, m: &Manifest) -> Result<HashSet<String>> {
        let mut out = HashSet::new();
        for f in &m.files {
            for h in &f.chunks {
                if let Some((p, _, _)) = self.index.chunk(h)? {
                    out.insert(p);
                }
            }
        }
        Ok(out)
    }

    /// Pack keys each destination holds.
    fn remote_pack_sets(&self) -> Result<Vec<HashSet<String>>> {
        self.store.remotes.iter().map(|r| pack_set(r.as_ref())).collect()
    }

    /// Drop local copies of packs every destination holds, except those that
    /// 收起 sessions need. Returns bytes given back.
    pub fn offload_local(&self) -> Result<u64> {
        if self.store.remotes.is_empty() {
            return Ok(0);
        }
        let sets = self.remote_pack_sets()?;
        if self.evictable(&sets)?.is_empty() {
            return Ok(0);
        }
        // Not while another process is fetching packs for a session it is about
        // to call hibernated. If that one stays busy, the next sync makes room.
        let Ok(_lock) = FileLock::acquire_within(&self.paths.lock_file(), 20) else { return Ok(0) };
        let mut freed = 0;
        for (id, size) in self.evictable(&sets)? {
            // Unless it's only on its way to the disk there. Then the next sync makes room.
            if self.store.remotes.iter().all(|r| r.persist(&pack_key(&id)).is_ok()) {
                self.store.evict(&id)?;
                freed += size;
            }
        }
        Ok(freed)
    }

    /// Packs that the sessions hibernating here wake from.
    fn hibernated_packs(&self) -> Result<HashSet<String>> {
        let mut need: HashSet<String> = HashSet::new();
        let f = Filter { states: vec![State::Archived], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for r in self.index.list_sessions(&f)?.0 {
            if let Some(s) = self.put_away_snapshot(&r)? {
                need.extend(self.packs_of(&self.manifest(&s.id)?)?);
            }
        }
        Ok(need)
    }

    /// Another computer may have put what a hibernated session needs into a
    /// new pack and deleted the one that's here: get the new one.
    fn fetch_for_hibernated(&self) -> Result<()> {
        let need = self.hibernated_packs()?;
        for p in need.iter().filter(|p| self.store.pack_is_local(p)) {
            // Up to 0.1.5 they were kept without their list.
            let _ = self.store.ensure_list(p);
        }
        if need.iter().all(|p| self.store.pack_is_local(p)) {
            return Ok(());
        }
        let Ok(_lock) = FileLock::acquire_within(&self.paths.lock_file(), 20) else { return Ok(()) };
        for p in self.hibernated_packs()? {
            // Where it is may not be at hand. Next time, then.
            let _ = self.store.ensure_local(&p);
        }
        Ok(())
    }

    /// Packs here that every destination has and no hibernated session needs.
    fn evictable(&self, sets: &[HashSet<String>]) -> Result<Vec<(String, u64)>> {
        let need = self.hibernated_packs()?;
        let sizes: HashMap<String, u64> = self.index.packs()?.into_iter().map(|p| (p.0, p.1)).collect();
        let mut out = vec![];
        for k in self.store.local.list("packs")? {
            let id = k.rsplit('/').next().unwrap_or("").to_string();
            let Some(size) = sizes.get(&id) else { continue };
            // One that's about to go there may be needed to save what's in it.
            if !need.contains(&id) && sets.iter().all(|s| s.contains(&k)) && !self.index.is_deleted(&id)? {
                out.push((id, *size));
            }
        }
        Ok(out)
    }

    /// Rough zstd ratio of this computer's sessions, from a sample of the
    /// biggest files. Used to say how much 收起 would save before doing it.
    pub fn ratio_estimate(&self) -> f64 {
        self.index.kv_get("ratio_estimate").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0.0)
    }

    /// The stored estimate, or a fresh one if there isn't one yet.
    pub fn ratio_or_estimate(&self) -> f64 {
        match self.ratio_estimate() {
            r if r > 0.0 => r,
            _ => self.estimate_ratio().unwrap_or(0.0),
        }
    }

    pub fn estimate_ratio(&self) -> Result<f64> {
        let mut found = vec![];
        for root in self.roots() {
            for f in agents::discover(&root).unwrap_or_default() {
                found.push((root.clone(), f));
            }
        }
        self.estimate_ratio_from(&found)
    }

    /// `estimate_ratio` over sessions already found on disk.
    fn estimate_ratio_from(&self, found: &[(Root, Found)]) -> Result<f64> {
        let mut files: Vec<(u64, PathBuf)> = vec![];
        for (root, f) in found {
            for st in &f.files {
                files.push((st.size, root.path.join(&st.rel)));
            }
        }
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        let (mut raw, mut comp) = (0u64, 0u64);
        // A sample spread over the size range, 2 MB from each; quick enough
        // to run before the first scan finishes.
        let step = (files.len() / 24).max(1);
        for (_, p) in files.iter().step_by(step).take(24) {
            let mut buf = Vec::new();
            let Ok(f) = std::fs::File::open(p) else { continue };
            if std::io::Read::read_to_end(&mut std::io::Read::take(f, 2 << 20), &mut buf).is_err() || buf.is_empty() {
                continue;
            }
            raw += buf.len() as u64;
            comp += zstd::bulk::compress(&buf, self.cfg.compression_level)?.len() as u64;
        }
        let r = if comp > 0 { raw as f64 / comp as f64 } else { 0.0 };
        self.index.kv_set("ratio_estimate", &format!("{r:.2}"))?;
        Ok(r)
    }

    // --------------------------------------------------------------- restore

    /// 1-step wake: if already on hand with local files intact, return the resume
    /// command immediately; otherwise restore from local compressed store or backup.
    pub fn wake(&mut self, key_or_id: &str, project_dir: Option<&str>, force: bool) -> Result<RestoreReport> {
        let row = match self.index.session(key_or_id)? {
            Some(r) => r,
            None => self.resolve(key_or_id)?,
        };
        let clean_dir = project_dir.map(str::trim).filter(|d| !d.is_empty());
        if let Some(mut rep) = self.already_here(&row, clean_dir)? {
            self.index.kv_set(&format!("woken:{}", row.key), &now_ms().to_string())?;
            rep.protected_until = self.protected_until(&row.key);
            if let Some(found) = self.root(&row.root).filter(|r| r.agent == AgentKind::Codex).and_then(|r| Some((self.find_on_disk(&r, &row.session_id)?, r))) {
                rep.also_restored = self.restore_needed(&row, agents::codex::needs(&found.1, &found.0), false)?;
            }
            return Ok(rep);
        }
        self.restore(&row.key, &RestoreOpts { project_dir: clean_dir.map(str::to_string), force, ..Default::default() })
    }

    /// Command to continue a session here, if its tool has one.
    pub fn resume_command(&self, root: &str, id: &str, project: &str) -> Option<String> {
        let root = self.root(root)?;
        // Antigravity finds a session from anywhere; Claude only from its project.
        let project = if root.agent == AgentKind::Agy && !Path::new(project).is_dir() { "" } else { project };
        agents::resume_command(agents::Shell::HERE, &root, id, project)
    }

    /// The receipt for a session that is on this computer, wherever its tool
    /// keeps it: there is nothing to write. None if it isn't here.
    pub fn already_here(&self, row: &SessionRow, project_dir: Option<&str>) -> Result<Option<RestoreReport>> {
        let here = Some(row).filter(|r| r.state == State::Local && r.device == self.cfg.device_id).and_then(|r| self.root(&r.root));
        let here = here.and_then(|rt| self.find_on_disk(&rt, &row.session_id).map(|f| (rt, f)));
        if let Some((root, found)) = here.filter(|(rt, f)| !f.files.is_empty() && f.files.iter().all(|s| rt.path.join(&s.rel).symlink_metadata().is_ok())) {
            let project = project_dir.map(project_folder).transpose()?.unwrap_or_else(|| row.meta.project.clone());
            let resume_proj = if row.agent == AgentKind::Claude && !project.is_empty() && !Path::new(&project).exists() {
                ""
            } else {
                project.as_str()
            };
            let resume = self.resume_command(&row.root, &row.session_id, resume_proj);
            let main: PathBuf = root.path.join(main_file(row.agent, &row.session_id, &found.rels())).components().collect();
            let hash = hash_file(&main).ok();
            // Nothing was written; it's as good as its backup if that has the same.
            let snap = self.current_snapshot(&row.root, &row.session_id)?.filter(|s| s.fingerprint == found.fingerprint());
            let same = |m: Manifest| m.files.iter().any(|e| root.path.join(&e.stat.rel) == main && Some(&e.hash) == hash.as_ref());
            return Ok(Some(RestoreReport {
                protected_until: self.protected_until(&row.key),
                verified: snap.and_then(|s| self.manifest(&s.id).ok()).is_some_and(same),
                key: row.key.clone(),
                session_id: row.session_id.clone(),
                agent: row.agent,
                title: row.meta.title.clone(),
                project,
                resume,
                dir: folder_of(&main),
                path: main.to_string_lossy().into(),
                files: 0,
                bytes: 0,
                skipped_same: found.files.len(),
                hash,
                cleanup_days: None,
                already_local: true,
                woken: false,
                dry_run: false,
                also_restored: vec![],
            }));
        }
        Ok(None)
    }

    /// Where the project of a session lives from now on, and what to replace
    /// in its files, if anything.
    fn new_place(&self, old: &str, opts: &RestoreOpts) -> Result<(String, Option<(String, String)>)> {
        let clean = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(dir) = opts.project_dir.as_deref().and_then(clean) {
            let dir = project_folder(&dir)?;
            let map = (!old.is_empty() && old != dir).then(|| (old.to_string(), dir.clone()));
            return Ok((dir, map));
        }
        let Some((from, to)) = &opts.map else { return Ok((old.to_string(), None)) };
        // If it isn't there, the project in it isn't either: that is said below.
        let to = project_folder(to).unwrap_or_else(|_| to.clone());
        let Some(project) = crate::repoint::map_path(old, from, &to) else {
            bail!(
                "{}",
                crate::t!(
                    "--map 的旧路径 {from} 对不上这个会话的项目目录：{}",
                    "--map: {from} isn't this session's project folder or a folder above it: {}",
                    if old.is_empty() { crate::i18n::s("（没有记录）", "(none recorded)") } else { old }
                )
            );
        };
        project_folder(&project)?;
        Ok((project, Some((from.clone(), to))))
    }

    pub fn restore(&mut self, key: &str, opts: &RestoreOpts) -> Result<RestoreReport> {
        let row = self.index.session(key)?;
        let snap = match (&opts.snapshot, &row) {
            (Some(s), _) => Some(s.clone()),
            (None, Some(r)) => self.put_away_snapshot(r)?.map(|s| s.id),
            _ => None,
        };
        // What it goes on from comes first: it's no use without.
        let also = match (row, snap.map(|s| self.manifest(&s)).transpose()?) {
            (Some(r), Some(m)) => self.restore_needed(&r, m.needs, opts.dry_run)?,
            _ => vec![],
        };
        let mut rep = self.restore_files(key, opts).map_err(|e| self.out_of_reach(key, opts.snapshot.as_deref(), e))?;
        rep.also_restored = also;
        Ok(rep)
    }

    /// Put back the archived sessions that the Codex session `row` goes on from,
    /// and those these go on from. `needs`: the rollouts, as in `Manifest::needs`.
    fn restore_needed(&mut self, row: &SessionRow, needs: Vec<String>, dry_run: bool) -> Result<Vec<AlsoRestored>> {
        let mut also: Vec<AlsoRestored> = vec![];
        let Some(root) = self.root(&row.root).filter(|_| !needs.is_empty()) else { return Ok(also) };
        let agents::Listing { found: here, unread } = agents::look(&root);
        let mut seen: HashSet<String> = HashSet::from([row.key.clone()]);
        let mut todo = needs;
        while let Some(id) = todo.pop() {
            let holds = |f: &&Found| agents::codex::rollout_ids(f.files.iter().map(|s| s.rel.as_str())).contains(&id);
            if let Some(f) = here.iter().find(holds) {
                if seen.insert(session_key(&f.root, &f.id)) {
                    todo.extend(agents::codex::needs(&root, f));
                }
                continue;
            }
            // Without a backup of it there is nothing to put back.
            let Some(r) = self.session_with(&row.root, &id)? else { continue };
            // It is here, only in a folder that can't be read right now.
            if !unread.is_empty() && r.state == State::Local && r.device == self.cfg.device_id {
                continue;
            }
            let Some(s) = self.put_away_snapshot(&r)?.filter(|_| here.iter().all(|f| f.id != r.session_id)) else { continue };
            if seen.insert(r.key.clone()) {
                todo.extend(self.manifest(&s.id)?.needs);
                also.push(AlsoRestored { key: r.key, title: r.meta.title });
            }
        }
        // The oldest first, so that whatever is here can be opened.
        also.reverse();
        for a in &also {
            let done = self.restore_files(&a.key, &RestoreOpts { dry_run, ..Default::default() }).map_err(|e| self.out_of_reach(&a.key, None, e));
            done.with_context(|| crate::t!("它接着「{}」往下聊，而那个会话没能恢复", "It continues from “{}”, which couldn't be restored", crate::util::short(&a.title, 60)))?;
        }
        Ok(also)
    }

    /// Why a backed-up session couldn't be read, if it is because the only copy is
    /// in a place that isn't connected: plug it in, not the name of a missing pack.
    fn out_of_reach(&self, key: &str, snapshot: Option<&str>, e: anyhow::Error) -> anyhow::Error {
        if code_of(&e) != archive::OTHER || e.is::<PathGone>() {
            return e;
        }
        let reach = || -> Result<()> {
            let snap = match snapshot {
                Some(s) => s.to_string(),
                None => self.index.session(key)?.map(|r| r.snapshot).unwrap_or_default(),
            };
            self.at_hand(self.manifest(&snap)?.files.iter())
        };
        match reach() {
            Err(w) if code_of(&w) == archive::UNREACHABLE => w,
            _ => e,
        }
    }

    fn restore_files(&mut self, key: &str, opts: &RestoreOpts) -> Result<RestoreReport> {
        let _lock = self.lock()?;
        let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
        let snap_id = match &opts.snapshot {
            Some(s) => s.clone(),
            None if !row.snapshot.is_empty() => row.snapshot.clone(),
            None => self.index.latest_snapshot(&row.root, &row.session_id)?.with_context(|| crate::t!("这个会话没有备份", "This session has no backup"))?.id,
        };
        let m = self.manifest(&snap_id)?;
        self.find_packs_of(&m)?;
        let root = self.root(&m.root).with_context(|| crate::t!("找不到该工具的目录，请先安装并打开一次", "Tool folder not found here. Open the tool once first."))?;
        let agent = m_agent(&m);
        if opts.as_new && agent == AgentKind::Agy {
            bail!(
                "{}",
                crate::t!(
                    "Antigravity 的会话暂不支持另存为新会话。可以先导出 Markdown，或直接恢复原会话。",
                    "Antigravity sessions can't be saved as a new session yet. Export it as Markdown, or restore the original session instead."
                )
            );
        }
        let new_id = if opts.as_new {
            match agent {
                AgentKind::Codex => uuid::Uuid::now_v7().to_string(),
                _ => uuid::Uuid::new_v4().to_string(),
            }
        } else {
            m.session_id.clone()
        };
        // Where does the project live on this computer?
        let (project, map) = self.new_place(&m.meta.project, opts)?;
        let given = opts.map.is_some() || opts.project_dir.as_deref().is_some_and(|d| !d.trim().is_empty());
        if agent == AgentKind::Claude && !project.is_empty() && !given && !Path::new(&project).exists() {
            return Err(PathGone { project }.into());
        }
        // Claude keeps a session in a folder named after its project.
        let moved = map.is_some() || (given && project != m.meta.project);
        let mut rep = RestoreReport {
            key: session_key(&m.root, &new_id),
            session_id: new_id.clone(),
            agent,
            title: Some(&m.meta.title).filter(|t| !t.is_empty()).unwrap_or(&row.meta.title).clone(),
            project: project.clone(),
            resume: None,
            path: String::new(),
            dir: String::new(),
            files: 0,
            bytes: 0,
            skipped_same: 0,
            verified: false,
            hash: None,
            protected_until: None,
            cleanup_days: None,
            already_local: false,
            woken: false,
            dry_run: opts.dry_run,
            also_restored: vec![],
        };
        let mut new_ids = vec![(m.session_id.clone(), new_id.clone())];
        if opts.as_new && agent == AgentKind::Codex {
            // The threads it started are files with ids of their own.
            for e in &m.files {
                let id = agents::codex::id_from_name(e.stat.rel.rsplit('/').next().unwrap_or_default());
                for id in id.into_iter().chain(agents::codex::rollout_id(&e.stat.rel)) {
                    if new_ids.iter().all(|(old, _)| *old != id) {
                        new_ids.push((id, uuid::Uuid::now_v7().to_string()));
                    }
                }
            }
        }
        let renamed = |s: &str| new_ids.iter().fold(s.to_string(), |s, (old, new)| s.replace(old, new));
        let f = |line: &str| -> String {
            let s = if opts.as_new { renamed(line) } else { line.to_string() };
            match &map {
                Some((from, to)) => crate::repoint::rewrite_cwd(&s, from, to),
                None => s,
            }
        };
        // Produce one restored file into any writer (streamed, verified).
        let produce = |eng: &Engine, e: &FileEntry, transform: bool, w: &mut dyn std::io::Write| -> Result<()> {
            if transform {
                transform_stream(eng.file_reader(e), w, &f)
            } else {
                std::io::copy(&mut eng.file_reader(e), w).map_err(|err| anyhow::anyhow!("{err}"))?;
                Ok(())
            }
        };
        let mut writes: Vec<(PathBuf, &FileEntry, bool, Option<Stamp>)> = vec![];
        let mut same_logs = vec![];
        // Where each file goes, and what it has there once that was checked.
        let mut rels: Vec<String> = vec![];
        let mut hashes: HashMap<PathBuf, String> = HashMap::new();
        let plain = m.files.iter().any(|e| e.stat.link.is_some()) && !opts.dry_run && !links_work(&root.path);
        let files = if plain { without_links(&m.files) } else { m.files.clone() };
        for e in &files {
            let mut rel = e.stat.rel.clone();
            if opts.as_new {
                rel = renamed(&rel);
            }
            if agent == AgentKind::Claude && moved {
                // First path component is the project folder name.
                if let Some(pos) = rel.find('/') {
                    rel = format!("{}{}", agents::claude::project_dir_name(&project), &rel[pos..]);
                }
            }
            let text_like = e.stat.link.is_none() && (rel.ends_with(".jsonl") || rel.ends_with(".json") || rel.ends_with(".jsonl.zst"));
            let transform = text_like && (opts.as_new || map.is_some());
            rels.push(rel.clone());
            let target = root.path.join(&rel);
            let was = size_and_time(&target);
            if was.is_some() {
                let want = if transform {
                    let mut h = blake3::Hasher::new();
                    produce(self, e, true, &mut h)?;
                    h.finalize().to_hex().to_string()
                } else {
                    e.hash.clone()
                };
                let same = match &e.stat.link {
                    Some(to) => same_link(&target, to),
                    // One that leads to a folder, or nowhere, has no content.
                    None if agents::is_link(&target) => hash_file(&target).is_ok_and(|h| h == want),
                    None => hash_file(&target)? == want,
                };
                if same {
                    rep.skipped_same += 1;
                    hashes.insert(target.clone(), want);
                    if rel.ends_with(".db-wal") || rel.ends_with(".db-shm") {
                        same_logs.push((target, e, transform, was));
                    }
                    continue;
                }
                if !opts.force {
                    return Err(differs(&rel));
                }
            }
            if let Some(link) = agents::link_on_the_way(&root, &new_id, &rel) {
                bail!(
                    "{}",
                    crate::t!(
                        "{} 现在是一个指向别处的文件夹链接，恢复会写到那个文件夹里，所以没有恢复。请先把这个链接移走或改名，再试一次。",
                        "{} is a link to another folder now, and restoring would write into that one, so nothing was restored. Move or rename the link, then try again.",
                        link.display()
                    )
                );
            }
            rep.bytes += e.stat.size;
            writes.push((target, e, transform, was));
        }
        // A log goes with its database, also if it's the same.
        for l in same_logs {
            let db = l.0.with_extension("db");
            if writes.iter().any(|w| w.0 == db) {
                writes.push(l);
            }
        }
        // In two project folders at once, it would be one session with two contents.
        if agent == AgentKind::Claude && (moved || !writes.is_empty()) && !opts.as_new {
            let folder = |rel: &str| rel.split('/').next().unwrap_or_default().to_string();
            let there: HashSet<String> = rels.iter().map(|r| folder(r)).collect();
            let elsewhere = agents::discover(&root)?.into_iter().filter(|f| f.id == new_id).flat_map(|f| f.files).find(|f| !there.contains(&folder(&f.rel)));
            if let Some(f) = elsewhere {
                // It was restored into another folder and nothing else was asked for now: it's here.
                let plain = !given && opts.snapshot.is_none() && !opts.force;
                if let Some(here) = plain.then(|| self.already_here(&row, None)).transpose()?.flatten() {
                    return Ok(if opts.dry_run { here.planned() } else { here });
                }
                bail!(
                    "{}",
                    crate::t!(
                        "这个会话还在本机的另一个位置（{}）。请先归档它再恢复，或加 --as-new 另存为新会话。",
                        "This session is still here in another place ({}). Archive it first, or add --as-new to save it as a new session.",
                        f.rel
                    )
                );
            }
        }
        // Its database would take in a newer log that is still lying there.
        let mut logs: Vec<(PathBuf, Option<Stamp>)> = vec![];
        for db in m.files.iter().map(|e| &e.stat.rel).filter(|r| agent == AgentKind::Agy && r.starts_with("conversations/") && r.ends_with(".db")) {
            let mut goes = writes.iter().any(|w| w.0 == root.path.join(db));
            for end in ["-wal", "-shm"] {
                let rel = format!("{db}{end}");
                let path = root.path.join(&rel);
                let was = size_and_time(&path);
                // An empty one says nothing.
                let log = end == "-wal" && was.is_some_and(|w| w.0 > 0);
                if was.is_some() && (log || goes) && m.files.iter().all(|e| e.stat.rel != rel) {
                    if log && !opts.force {
                        return Err(differs(&rel));
                    }
                    goes = true;
                    logs.push((path, was));
                }
            }
        }
        self.at_hand(writes.iter().map(|w| w.1))?;
        rep.files = writes.len() + logs.len();
        rep.resume = self.resume_command(&m.root, &new_id, &project);
        // Nothing to write: it is all here as it should be.
        rep.already_local = rep.files == 0;
        rep.woken = !rep.already_local && !opts.dry_run;
        let texts: Vec<String> = files.iter().zip(&rels).filter(|(e, _)| e.stat.link.is_none()).map(|(_, r)| r.clone()).collect();
        let main: PathBuf = root.path.join(main_file(agent, &new_id, &texts)).components().collect();
        rep.path = main.to_string_lossy().into();
        rep.dir = folder_of(&main);
        if opts.dry_run {
            return Ok(rep);
        }
        let replaced: Vec<&PathBuf> = writes.iter().filter(|w| w.3.is_some()).map(|w| &w.0).chain(logs.iter().map(|l| &l.0)).collect();
        // Not in the backup, but kept beside.
        let mut keep: Vec<PathBuf> = vec![];
        if !replaced.is_empty() {
            let rep = self.backup(Some(&[key.to_string()]), "before-restore", &no_progress)?;
            if let Some((_, why)) = rep.failed.first() {
                bail!("{why}");
            }
            // It only looks at tools that are switched on.
            let own = self.current_snapshot(&m.root, &m.session_id)?.filter(|s| s.device == self.cfg.device_id);
            let own = own.map(|s| self.manifest(&s.id)).transpose()?.map(|m| m.files).unwrap_or_default();
            let kept: HashSet<&String> = own.iter().map(|e| &e.hash).collect();
            // Backups don't see what is left of a session without its main file.
            let rest = self.find_on_disk(&root, &m.session_id).is_none();
            for p in replaced.into_iter().filter(|p| !p.to_string_lossy().ends_with(".db-shm")) {
                let saved = match agents::is_link(p) {
                    true => own.iter().any(|e| root.path.join(&e.stat.rel) == *p),
                    false => kept.contains(&hash_file(p)?),
                };
                if saved || size_and_time(p).is_some_and(|s| s.0 == 0) {
                    continue;
                }
                if !rest {
                    bail!(
                        "{}",
                        crate::t!(
                            "本机的 {} 还没能备份，所以没有覆盖。如果在设置里关闭了这个工具，请先打开。",
                            "{} here couldn't be backed up, so nothing was replaced. If its tool is switched off in Settings, switch it on first.",
                            p.display()
                        )
                    );
                }
                keep.push(p.clone());
            }
        }
        // Read everything first: until it's all here, nothing changes.
        let k = session_key(&root.label, &new_id);
        self.check_finished(&k)?;
        // The logs go first: an older database never lies beside a newer log.
        let mut swap = Swap::new(logs.into_iter().map(|(path, was)| (path, false, was)).chain(writes.iter().map(|w| (w.0.clone(), true, w.3))));
        for s in swap.steps.iter_mut().filter(|s| keep.contains(&s.path)) {
            s.keep = Some(crate::swap::beside(&s.path));
        }
        self.note_unfinished(&k, &swap)?;
        let done = (|| -> Result<()> {
            for (step, (target, e, transform, _)) in swap.steps.iter().filter(|s| s.new.is_some()).zip(&writes) {
                let Some(new) = &step.new else { continue };
                let write = || -> Result<String> {
                    if let Some(p) = target.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    if let Some(to) = &e.stat.link {
                        agents::make_link(to, new, leads_to_folder(&files, e, target))?;
                        return Ok(e.hash.clone());
                    }
                    // Private until it gets its own mode below, not the other way round.
                    let file = crate::util::private_file().write(true).create(true).truncate(true).open(new)?;
                    let mut out = Hashing { file, hash: blake3::Hasher::new(), failed: None };
                    produce(self, e, *transform, &mut out)?;
                    let (file, sent) = out.finish()?;
                    file.sync_all()?;
                    // Keep the session's own time: tools (and hibernut) sort and
                    // age sessions by it, so a woken session must not look new.
                    if e.stat.mtime > 0 {
                        let t = std::time::UNIX_EPOCH + std::time::Duration::from_millis(e.stat.mtime as u64);
                        let _ = file.set_modified(t);
                    }
                    drop(file);
                    set_mode(new, e.mode);
                    // What was sent came out of the backup checked. Look at
                    // what arrived, before anything here is replaced.
                    let same = hash_file(new)? == sent && (*transform || sent == e.hash);
                    anyhow::ensure!(same, "{}", crate::t!("写入后校验不一致，磁盘可能有问题", "The written file doesn't match the backup; the disk may have a problem"));
                    Ok(sent)
                };
                let hash = write().with_context(|| crate::t!("写入失败：{}", "Couldn't write {}", target.display()))?;
                hashes.insert(target.clone(), hash);
            }
            swap.ready();
            self.note_unfinished(&k, &swap)?;
            swap.run()
        })();
        if let Err(e) = done {
            // If this fails too, the note stays for `finish_interrupted`.
            if swap.stage == Stage::Renaming {
                swap.undo()?;
            }
            swap.drop_new();
            swap.clean()?;
            self.note_finished(&k)?;
            return Err(e);
        }
        swap.stage = Stage::Done;
        self.note_unfinished(&k, &swap)?;
        let cleaned = swap.clean().is_ok();
        // Refresh this session's row.
        if let Some(found) = self.find_on_disk(&root, &new_id) {
            let (mut meta, text) = agents::describe(&root, &found);
            self.settle_title(&k, &mut meta, Some(&m.meta.title))?;
            rep.title = meta.title.clone();
            let dev = self.cfg.device_id.clone();
            self.index.upsert_local(&root.label, agent, &new_id, &dev, Some(&meta), found.size(), found.mtime(), found.files.len() as u32, &found.fingerprint())?;
            self.index.set_text(&k, &meta.title, &text)?;
            self.remember_fork(&k, &root.label, &m.needs)?;
            if !opts.as_new {
                // An older version, or another computer's: the next backup
                // makes it this computer's newest one.
                let newest = self.index.snapshots_of(&m.root, &m.session_id)?.into_iter().find(|s| s.device == self.cfg.device_id);
                match newest {
                    Some(s) if s.id != m.id => self.index.set_backed_up(&k, "", 0)?,
                    _ => self.index.set_backed_up(&k, &m.id, m.created)?,
                }
            }
        }
        if cleaned {
            self.note_finished(&k)?;
        }
        self.index.kv_set(&format!("woken:{k}"), &now_ms().to_string())?;
        rep.protected_until = self.protected_until(&k);
        rep.verified = rels.iter().all(|r| hashes.contains_key(&root.path.join(r)));
        rep.hash = hashes.remove(&main);
        if agent == AgentKind::Claude {
            let days = agents::claude::cleanup(&root.path).0;
            let age = std::fs::metadata(&main).ok().map(|m| now_ms() - crate::util::mtime_ms(&m));
            rep.cleanup_days = Some(days).filter(|d| age.is_some_and(|a| a > crate::util::days_ms(*d as i64)));
        }
        Ok(rep)
    }

    // ------------------------------------------------------------------ sync

    /// Push new objects to every destination and pull other devices' backups.
    /// `sync`, and if that finds content of sessions here to be gone, e.g. with
    /// a drive that was removed, back those up again right away.
    pub fn sync_fully(&mut self, progress: Progress) -> Result<Vec<SyncReport>> {
        let rep = self.sync(progress)?;
        if self.index.kv_get(READ_AGAIN)?.is_none() || rep.iter().any(|r| r.error.is_some()) {
            return Ok(rep);
        }
        self.backup(None, "auto", progress)?;
        let mut again = self.sync(progress)?;
        for (a, r) in again.iter_mut().zip(&rep) {
            a.uploaded += r.uploaded;
            a.uploaded_bytes += r.uploaded_bytes;
            a.deleted += r.deleted;
            a.imported_packs += r.imported_packs;
            a.imported_snapshots += r.imported_snapshots;
        }
        Ok(again)
    }

    pub fn sync(&mut self, progress: Progress) -> Result<Vec<SyncReport>> {
        let mut out = vec![];
        let mut seen = vec![];
        for i in 0..self.store.remotes.len() {
            let name = self.store.remotes[i].label();
            let rep = match self.sync_one(i, progress) {
                Ok((rep, keys)) => {
                    self.index.kv_set(&format!("sync:{name}"), &now_ms().to_string())?;
                    self.index.kv_set(&format!("sync-error:{name}"), "")?;
                    seen.extend(keys);
                    rep
                }
                Err(e) => {
                    self.index.kv_set(&format!("sync-error:{name}"), &archive::plain(&e))?;
                    let code = match code_of(&e) {
                        archive::OTHER if !self.reachable(i) => archive::UNREACHABLE,
                        c => c,
                    };
                    SyncReport { destination: name, error: Some(archive::plain(&e)), code: Some(code), ..Default::default() }
                }
            };
            out.push(rep);
        }
        self.fetch_for_hibernated()?;
        // One that couldn't even be opened has nothing new either.
        for d in &self.cfg.destinations {
            if !self.store.remotes.iter().any(|r| r.label() == d.name) {
                let why = backend::unreachable_text(&d.name, d.kind.is_cloud());
                self.index.kv_set(&format!("sync-error:{}", d.name), &why)?;
                out.push(SyncReport { destination: d.name.clone(), error: Some(why), code: Some(archive::UNREACHABLE), ..Default::default() });
            }
        }
        if !out.is_empty() && out.iter().all(|r| r.error.is_none()) {
            // Only with every destination at hand can something be called gone.
            if seen.len() == self.cfg.destinations.len() {
                self.forget_what_is_gone(&seen)?;
            }
            self.index.forget_empty_sessions(&self.cfg.device_id)?;
            // Everything is safely in every destination: this computer can let go.
            self.offload_local()?;
        }
        Ok(out)
    }

    /// One destination. Also hands back what it holds, unless this is the
    /// first sync with it.
    ///
    /// Other computers use the same destination, some maybe under this
    /// computer's name (a copied data folder), and nothing there can be locked.
    /// What keeps a pack from going while someone starts to rely on it is the
    /// order: whoever deletes writes the record first and then reads the
    /// snapshots, and whoever backs up writes the snapshot first and then
    /// reads the records. So at least one of them sees the other.
    fn sync_one(&mut self, i: usize, progress: Progress) -> Result<(SyncReport, Option<HashSet<String>>)> {
        let remote = &self.store.remotes[i];
        let mut rep = SyncReport { destination: remote.label(), ..Default::default() };
        progress("sync", 0, 1, &rep.destination);
        // Same key on both sides?
        self.check_place(remote.as_ref())?;
        self.share_key(remote.as_ref())?;
        // Not just its name: an unplugged drive's empty folder, or another
        // folder added under the same name, is a different place.
        let place = place_of(remote.as_ref())?;
        let mut known_place = self.known_place(i)?;
        let new_place = self.never_synced(remote.as_ref())?;
        // Only what is deleted by now: its record is there before what's there
        // is listed. Another process may delete more meanwhile.
        let deleted = self.index.deleted_ids()?;
        let mut applied = self.exchange_records(remote.as_ref(), 20)?;

        // Packs first: others write the versions that need them later.
        let list = |b: &dyn Backend, mut out: HashSet<String>| -> Result<HashSet<String>> {
            for p in ["index", "snapshots", "devices", "memory"] {
                out.extend(b.list(p)?.into_iter().filter(|k| !hidden(k)));
            }
            Ok(out)
        };
        let sizes: HashMap<String, Option<u64>> = remote.sizes("packs")?.into_iter().filter(|(k, _)| !hidden(k)).collect();
        let mut there = list(remote.as_ref(), sizes.keys().cloned().collect())?;
        // At once: what isn't there any more may be why this fails later.
        self.note_holds(&rep.destination, &there, &sizes)?;
        // Up to 0.1.5 the note was a hash of hibernut.json, which an unplugged
        // drive's folder may have too. The drive has most of the packs.
        let mut not_there = vec![];
        let ids = self.short_ids()?;
        let noted = format!("synced:{}", rep.destination);
        let last = self.index.kv_get(&noted)?.filter(|_| !known_place);
        if last.is_some() && last == Some(blake3::hash(&remote.get("hibernut.json")?).to_hex().to_string()) {
            // Those that are here too prove nothing: they may have been put into
            // that folder since. What moved-out sessions need must be there.
            let mut packs = self.index.packs()?;
            packs.retain(|p| !self.store.pack_is_local(&p.0));
            if packs.iter().any(|p| p.3 == self.cfg.device_id) {
                packs.retain(|p| p.3 == self.cfg.device_id);
            }
            let most = packs.iter().filter(|p| there.contains(&pack_key(&p.0))).count() * 2 >= packs.len().max(1);
            let f = Filter { states: vec![State::Moved], device: Some(self.cfg.device_id.clone()), ..Default::default() };
            for row in self.index.list_sessions(&f)?.0 {
                let Some(s) = self.put_away_snapshot(&row)? else { continue };
                if self.packs_of(&self.manifest(&s.id)?)?.iter().any(|p| !there.contains(&pack_key(p))) {
                    not_there.push(short_name(&ids, &row));
                }
            }
            if most && not_there.is_empty() {
                self.index.kv_set(&noted, &place)?;
                known_place = true;
            }
        }
        let packs_here = self.store.local.list("packs")?.into_iter().filter(|k| !hidden(k)).collect();
        let here = list(self.store.local.as_ref(), packs_here)?;
        let me = self.cfg.device_id.clone();
        let mine = |k: &str| -> bool {
            k == format!("devices/{me}")
                || k.starts_with(&format!("snapshots/{me}/"))
                || k.starts_with(&format!("memory/{me}/"))
                || id_of(k).starts_with(&format!("{me}-"))
        };
        // Upload what's missing (manifests and recall packs last, so they never point at missing packs).
        let mut uploads: Vec<&String> = here.iter().filter(|k| !there.contains(*k)).collect();
        uploads.sort_by_key(|k| (k.starts_with("memory/"), k.starts_with("snapshots/"), k.starts_with("index/"), (*k).clone()));
        let total = uploads.len();
        let mut new_snapshots = false;
        let mut done = vec![];
        for (n, k) in uploads.into_iter().enumerate() {
            let del_id = if k.starts_with("memory/") { crate::recall::pack_snapshot_id(k) } else { id_of(k) };
            if self.index.is_deleted(del_id)? {
                continue;
            }
            progress("upload", n, total, k);
            let data = match self.store.local.get(k) {
                // Deleted since it was listed.
                Err(_) if !self.store.local.exists(k)? => continue,
                r => r?,
            };
            // The same for the list of a pack. A sync there would stop at it.
            if k.starts_with("index/") && !self.index.has_pack(id_of(k))? && self.store.open_pack_index(&data).is_err() {
                continue;
            }
            // Damaged here: other computers couldn't read it either.
            let data = if k.starts_with("snapshots/") && self.read_version(&data).is_none() {
                if !self.index.has_snapshot(id_of(k))? {
                    continue;
                }
                self.store.write_manifest(&self.manifest(id_of(k))?)?;
                self.store.local.get(k)?
            } else {
                data
            };
            remote.put(k, &data)?;
            rep.uploaded_bytes += data.len() as u64;
            rep.uploaded += 1;
            new_snapshots |= k.starts_with("snapshots/");
            done.push(k.clone());
        }
        there.extend(done);
        // Packs that live only in other destinations (offloaded earlier): copy
        // them here too, so every destination holds a complete backup. Another
        // computer's too, if this one's versions rely on them.
        let mut lacking = vec![];
        for (id, _, _, dev) in self.index.packs()? {
            let whole = there.contains(&pack_key(&id)) && there.contains(&format!("index/{id}"));
            if !whole && !self.index.is_deleted(&id)? {
                lacking.push((id, dev));
            }
        }
        let (own, others): (Vec<_>, Vec<_>) = lacking.into_iter().partition(|(_, dev)| *dev == me);
        let mut lacking: Vec<String> = own.into_iter().map(|p| p.0).collect();
        let others: Vec<String> = others.into_iter().map(|p| p.0).collect();
        let relied_on = format!("relied-on:{}", rep.destination);
        let checked = if others.is_empty() { None } else { Some(self.with_own_versions(&others)?) };
        if let Some(checked) = checked.filter(|c| self.index.kv_get(&relied_on).ok().flatten().as_ref() != Some(c)) {
            let mut packs = HashSet::new();
            for h in self.needed_chunks(|d| d == me)? {
                packs.extend(self.index.chunk(&h)?.map(|c| c.0));
            }
            let before = lacking.len();
            lacking.extend(others.into_iter().filter(|id| packs.contains(id)));
            if lacking.len() == before {
                self.index.kv_set(&relied_on, &checked)?;
            }
        }
        let mut unlisted = vec![];
        for id in lacking {
            // Another computer's pack that is here without its list. One made
            // from index.db will do, but only if it has everything: its owner
            // wouldn't replace it.
            let list = format!("index/{id}");
            if !there.contains(&list) && self.nowhere(&list)? && !self.nowhere(&pack_key(&id))? {
                let raw = self.index.packs()?.into_iter().find(|p| p.0 == id).map_or(0, |p| p.2);
                let chunks = self.index.chunks_in_pack(&id)?;
                if chunks.iter().map(|c| c.2).sum::<u64>() != raw {
                    unlisted.push(id);
                    continue;
                }
                self.store.local.put(&list, &self.store.seal_pack_index(&id, raw, chunks)?)?;
            }
            // Without its list, nobody else can read a pack.
            for k in [pack_key(&id), format!("index/{id}")] {
                if there.contains(&k) {
                    continue;
                }
                progress("upload", 0, 0, &k);
                let data = match self.store.fetch_raw(&k) {
                    Ok(d) => d,
                    // Nowhere any more, e.g. deleted by another copy of this data
                    // folder. See `forget_what_is_gone`.
                    Err(_) if self.nowhere(&k)? => break,
                    Err(e) => {
                        let away = self.not_connected()?.join(", ");
                        return Err(if !away.is_empty() {
                            e.context(crate::t!(
                                "有一部分备份只存在 {away} 里。请先连接 {away}，再同步。如果 {away} 已经彻底丢失，请移除这个备份位置",
                                "Some backups are only in {away}. Connect {away} first, then sync again. If {away} is lost for good, remove that backup location"
                            ))
                        } else if !known_place && !not_there.is_empty() {
                            e.context(crate::t!(
                                "{} 里缺少一部分备份，其中有已移走的会话：{}。请检查连接的磁盘或文件夹是否正确。如果就是原来的那个，这些会话的内容已经丢失，请删除它们，再同步",
                                "Some backups are missing in {}, also of moved-out sessions: {}. Check that the right drive or folder is connected. If it is, the content of these sessions is lost: delete them, then sync again",
                                rep.destination,
                                some_of(not_there)
                            ))
                        } else if !known_place {
                            e.context(crate::t!(
                                "{} 里缺少一部分备份。如果换了新的磁盘或文件夹，请移除这个备份位置再重新添加",
                                "Some backups are missing in {}. If this is a new drive or folder, remove this backup location and add it again",
                                rep.destination
                            ))
                        } else {
                            e
                        });
                    }
                };
                remote.put(&k, &data)?;
                rep.uploaded_bytes += data.len() as u64;
                rep.uploaded += 1;
                there.insert(k);
            }
        }
        for id in self.take_over(&unlisted)? {
            for k in [pack_key(&id), format!("index/{id}")] {
                let data = self.store.fetch_raw(&k)?;
                remote.put(&k, &data)?;
                rep.uploaded_bytes += data.len() as u64;
                rep.uploaded += 1;
                there.insert(k);
            }
        }
        // Remove the versions this device deleted, never other devices' data.
        for k in there.clone() {
            if k.starts_with("snapshots/") && mine(&k) && deleted.contains(id_of(&k)) && !self.index.has_snapshot(id_of(&k))? {
                remote.delete(&k)?;
                there.remove(&k);
                rep.deleted += 1;
            } else if k.starts_with("memory/") && mine(&k) {
                let sid = crate::recall::pack_snapshot_id(&k);
                if deleted.contains(sid) && !self.index.has_snapshot(sid)? {
                    remote.delete(&k)?;
                    there.remove(&k);
                    rep.deleted += 1;
                }
            }
        }
        // Pull: pack indexes, manifests and devices we don't know yet. This
        // device's own too: it may have lost them, or another copy of its data
        // folder made them. Those are kept like the ones made here.
        for k in there.iter().filter(|k| k.starts_with("index/")) {
            let id = id_of(k);
            // Without its pack (a deletion was cut short) it would only promise
            // chunks that don't exist.
            if self.index.has_pack(id)? || self.index.is_deleted(id)? || !there.contains(&pack_key(id)) {
                continue;
            }
            let sealed = remote.get(k)?;
            let (raw, entries) = self.store.open_pack_index(&sealed)?;
            // Another process may have deleted it, or finished writing it.
            if self.index.is_deleted(id)? || self.index.has_pack(id)? {
                continue;
            }
            if mine(k) {
                self.store.local.put(k, &sealed)?;
            }
            self.index.add_pack(id, 0, raw, id.split('-').next().unwrap_or(""), &entries)?;
            rep.imported_packs += 1;
        }
        self.mend_versions(remote.as_ref())?;
        let snapshots: Vec<&String> = there.iter().filter(|k| k.starts_with("snapshots/")).collect();
        let total = snapshots.len();
        let all_found = self.index.kv_get("chunks-found")?.is_some();
        let mut needed = HashSet::new();
        for (n, k) in snapshots.into_iter().enumerate() {
            let id = id_of(k);
            if self.index.has_snapshot(id)? || self.index.is_deleted(id)? {
                continue;
            }
            progress("download", n, total, k);
            let sealed = remote.get(k)?;
            // One that is damaged there must not stop everything else.
            let Some(m) = self.read_version(&sealed) else {
                if self.store.keys().decrypt(&sealed).is_ok() {
                    rep.newer += 1;
                    continue;
                }
                rep.damaged += 1;
                // For a computer that knows it. See `mend_versions`.
                remote.put(&format!("damaged/{id}"), b"damaged")?;
                continue;
            };
            self.index.kv_remove("chunks-found")?;
            if self.index.is_deleted(id)? {
                continue;
            }
            if mine(k) {
                self.store.local.put(k, &sealed)?;
            }
            self.import_manifest(&m)?;
            rep.imported_snapshots += 1;
            needed.extend(m.files.into_iter().flat_map(|f| f.chunks));
        }
        if !all_found {
            needed = self.needed_chunks(|_| true)?;
        }
        if !all_found || rep.imported_snapshots > 0 {
            self.find_chunks(needed, remote.as_ref(), &there, &mine)?;
        }
        self.index.kv_set(&format!("damaged:{}", rep.destination), &rep.damaged.to_string())?;
        // With every snapshot known, deleted packs can go.
        rep.deleted += self.remove_deleted_packs(remote.as_ref(), &mut there, &mine, &deleted)?;
        // Did anyone start deleting packs the new snapshots rely on?
        if new_snapshots {
            applied = self.exchange_records(remote.as_ref(), if applied { 20 } else { 1 })?;
        } else if !applied {
            applied = self.apply_records(1)?;
        }
        // Without them, a session could be moved out relying on such a pack.
        anyhow::ensure!(applied, "{}", crate::t!("另一个 hibernut 进程正在运行，请稍后再试", "Another hibernut process is running. Try again in a moment."));
        for id in self.save_from_deleted_packs()? {
            for k in [pack_key(&id), format!("index/{id}")] {
                let data = self.store.fetch_raw(&k)?;
                remote.put(&k, &data)?;
                rep.uploaded_bytes += data.len() as u64;
                rep.uploaded += 1;
                there.insert(k);
            }
        }
        for k in there.iter().filter(|k| k.starts_with("devices/")) {
            if let Ok(plain) = self.store.keys().decrypt(&remote.get(k)?) {
                if let Ok(d) = serde_json::from_slice::<DeviceInfo>(&plain) {
                    self.index.upsert_device(&d.id, &d.name, &d.os, d.updated)?;
                }
            }
        }
        let mut packs_there: Vec<&String> = there.iter().filter(|k| k.starts_with("memory/")).collect();
        packs_there.sort();
        for k in packs_there {
            let sid = crate::recall::pack_snapshot_id(k);
            if self.index.is_deleted(sid)? {
                continue;
            }
            if self.index.kv_get(&format!("mem-imported:{k}"))?.is_some() {
                continue;
            }
            if let Ok(sealed) = remote.get(k) {
                if mine(k) && !self.store.has_recall_pack(&me, sid) {
                    let _ = self.store.local.put(k, &sealed);
                }
                let _ = crate::recall::import_encrypted_pack(self, k, &sealed);
            }
        }
        // Unless the drive was plugged in, or out, halfway.
        let same = place_of(remote.as_ref())? == place;
        if same {
            self.index.kv_set(&format!("synced:{}", rep.destination), &place)?;
            self.note_holds(&rep.destination, &there, &sizes)?;
        }
        progress("sync", 1, 1, &rep.destination);
        Ok((rep, (same && (known_place || new_place)).then_some(there)))
    }

    /// Same key there? And if there were backups before, are there still? An
    /// empty folder is most likely where an unplugged drive belongs: starting
    /// over in it would fill this disk, and look like a backup.
    fn check_place(&self, remote: &dyn Backend) -> Result<()> {
        let name = remote.label();
        anyhow::ensure!(
            !self.set_up(remote)? || remote.exists("hibernut.json")?,
            "{}",
            crate::t!(
                "{name} 里没有备份了。请检查它是否已连接；如果换了新的磁盘或文件夹，请移除这个备份位置再重新添加。",
                "The backups in {name} are gone. Check that it's connected. If this is a new drive or folder, remove this backup location and add it again."
            )
        );
        self.store.check_remote(remote)
    }

    fn never_synced(&self, remote: &dyn Backend) -> Result<bool> {
        Ok(self.index.kv_get(&format!("sync:{}", remote.label()))?.is_none())
    }

    /// Whether hibernut has been at a destination before, if only to add it.
    fn set_up(&self, remote: &dyn Backend) -> Result<bool> {
        Ok(!self.never_synced(remote)? || self.index.kv_get(&format!("added:{}", remote.label()))?.is_some())
    }

    /// Whether a destination answers, and still has the backups it had.
    fn reachable(&self, i: usize) -> bool {
        let r = self.store.remotes[i].as_ref();
        r.exists("hibernut.json").is_ok_and(|there| there || !self.set_up(r).unwrap_or(true))
    }

    /// Whether a destination is there, and the same one as at the last sync.
    fn known_place(&self, i: usize) -> Result<bool> {
        let r = &self.store.remotes[i];
        let last = self.index.kv_get(&format!("synced:{}", r.label()))?;
        Ok(last.is_some() && place_of(r.as_ref()).ok() == last)
    }

    /// Say which backup location is missing if these files can only be read
    /// from there, or was removed: what to plug in, not the name of some pack.
    fn at_hand<'a>(&self, files: impl Iterator<Item = &'a FileEntry>) -> Result<()> {
        let mut packs = HashSet::new();
        let mut known = true;
        for h in files.flat_map(|e| &e.chunks) {
            match self.index.chunk(h)? {
                Some(c) => _ = packs.insert(c.0),
                None => known = false,
            }
        }
        packs.retain(|p| !self.store.pack_is_local(p));
        let there = |p: &String| self.store.remotes.iter().any(|r| r.exists(&crate::store::pack_key(p)).unwrap_or(false));
        if known && packs.iter().all(there) {
            return Ok(());
        }
        if self.cfg.destinations.is_empty() {
            return Err(why(
                archive::UNREACHABLE,
                crate::t!(
                    "这台电脑上没有这个会话的备份。如果它存在一个已经移除的备份位置里，请在设置里重新添加那个位置，再试一次。",
                    "The backup of this session isn't on this computer. If it is in a backup location you removed, add that location again in Settings, then try again."
                ),
            ));
        }
        let names = self.not_connected()?;
        if names.is_empty() {
            return Ok(());
        }
        let names = names.join(crate::i18n::s("、", ", "));
        Err(why(
            archive::UNREACHABLE,
            crate::t!(
                "这个会话只存在备份位置「{names}」，现在连不上它。接好硬盘或检查网络，再试一次。",
                "This session is stored only in the backup location “{names}”, which can't be reached. Connect the drive or check the network, then try again."
            ),
        ))
    }

    /// Destinations with backups that can't be read now, e.g. an unplugged drive.
    pub fn not_connected(&self) -> Result<Vec<String>> {
        let mut out = vec![];
        for d in &self.cfg.destinations {
            let there = match self.store.remotes.iter().find(|r| r.label() == d.name) {
                Some(r) => !self.set_up(r.as_ref())? || r.exists("hibernut.json").unwrap_or(false),
                None => false,
            };
            if !there {
                out.push(d.name.clone());
            }
        }
        Ok(out)
    }

    fn all_at_hand(&self) -> bool {
        self.store.remotes.iter().filter(|r| r.exists("hibernut.json").unwrap_or(false)).count() == self.cfg.destinations.len()
    }

    /// Every destination is at hand, and none has this.
    fn nowhere(&self, k: &str) -> Result<bool> {
        if self.store.remotes.len() != self.cfg.destinations.len() || self.store.local.exists(k)? {
            return Ok(false);
        }
        for (i, r) in self.store.remotes.iter().enumerate() {
            if !(self.known_place(i)? || self.never_synced(r.as_ref())?) || r.exists(k)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Write down that these snapshots or packs are deleted, before deleting
    /// them. Without that, the next sync brings them back.
    fn record_deleted(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let record = format!("deleted/{}-{}", self.cfg.device_id, uuid::Uuid::now_v7().simple());
        self.store.put_object(&record, &serde_json::to_vec(ids)?)?;
        self.index.add_deleted(&record, ids)
    }

    /// Give a destination the deletion records it lacks, take the ones it has,
    /// and act on them. False if that has to wait for another process.
    fn exchange_records(&self, remote: &dyn Backend, tries: u32) -> Result<bool> {
        let here: HashSet<String> = self.store.local.list("deleted")?.into_iter().collect();
        let mut there: HashSet<String> = remote.list("deleted")?.into_iter().collect();
        let mut gave = false;
        for k in here.difference(&there) {
            let sealed = self.store.local.get(k)?;
            if self.read_record(k, &sealed).is_some() {
                remote.put(k, &sealed)?;
                gave = true;
            }
        }
        if gave {
            // Of two computers that delete at once, one sees the other's.
            there = remote.list("deleted")?.into_iter().collect();
        }
        for k in there.difference(&here) {
            let sealed = remote.get(k)?;
            if self.read_record(k, &sealed).is_some() {
                self.store.local.put(k, &sealed)?;
            }
        }
        self.apply_records(tries)
    }

    /// Versions whose list another computer couldn't read in a destination: put
    /// it there again, if it's known here. The damaged one isn't removed until
    /// then: a version that is in no destination counts as deleted.
    fn mend_versions(&self, remote: &dyn Backend) -> Result<()> {
        for k in remote.list("damaged")? {
            let id = id_of(&k);
            if self.index.is_deleted(id)? {
                remote.delete(&k)?;
            } else if self.index.has_snapshot(id)? {
                let m = self.manifest(id)?;
                self.mend_version(remote, &format!("snapshots/{}/{id}", m.device), &m)?;
                remote.delete(&k)?;
            }
        }
        Ok(())
    }

    fn mend_version(&self, remote: &dyn Backend, k: &str, m: &Manifest) -> Result<()> {
        if remote.get(k).is_ok_and(|sealed| self.store.keys().decrypt(&sealed).is_ok()) {
            return Ok(());
        }
        remote.put(k, &self.store.keys().encrypt(&serde_json::to_vec(m)?)?)
    }

    /// The same without a hint, for each version that is known here.
    fn check_versions(&self, remote: &dyn Backend) -> Result<()> {
        for k in remote.list("snapshots")? {
            if !hidden(&k) && self.index.has_snapshot(id_of(&k))? {
                self.mend_version(remote, &k, &self.manifest(id_of(&k))?)?;
            }
        }
        Ok(())
    }

    /// None if it's damaged, e.g. because the power went while it was written.
    fn read_version(&self, sealed: &[u8]) -> Option<Manifest> {
        serde_json::from_slice(&self.store.keys().decrypt(sealed).ok()?).ok()
    }

    /// What a deletion record lists, unless it's some other file (.DS_Store).
    fn read_record(&self, k: &str, sealed: &[u8]) -> Option<Vec<String>> {
        if hidden(k) {
            return None;
        }
        serde_json::from_slice(&self.store.keys().decrypt(sealed).ok()?).ok()
    }

    /// Drop the versions here that a record from elsewhere lists.
    fn apply_records(&self, tries: u32) -> Result<bool> {
        let mut new = vec![];
        for k in self.store.local.list("deleted")? {
            if !self.index.is_deleted(&k)? {
                new.extend(self.read_record(&k, &self.store.local.get(&k)?).map(|ids| (k, ids)));
            }
        }
        if new.is_empty() && self.index.deleted_snapshots_here()?.is_empty() {
            return Ok(true);
        }
        // Not while another process is about to remove a session's files
        // because one of these versions has them.
        let Ok(_lock) = FileLock::acquire_within(&self.paths.lock_file(), tries) else { return Ok(false) };
        for (k, ids) in new {
            self.index.add_deleted(&k, &ids)?;
        }
        for s in self.index.deleted_snapshots_here()? {
            self.forget_snapshot(&s)?;
        }
        Ok(true)
    }

    /// Drop a version that was deleted elsewhere, and show its session as what
    /// it is without it.
    fn forget_snapshot(&self, s: &SnapshotRow) -> Result<()> {
        let key = session_key(&s.root, &s.session_id);
        let row = self.index.session(&key)?;
        let away = |r: &SessionRow| r.device == self.cfg.device_id && matches!(r.state, State::Archived | State::Moved);
        if let Some(r) = &row {
            // Put away here: it wakes as it was, whoever deleted this.
            if r.snapshot == s.id && away(r) {
                self.copy_version(&key, s, true)?;
            }
        }
        self.store.delete_manifest(&s.device, &s.id)?;
        let _ = self.store.delete_recall_packs(&s.device, &s.id);
        self.index.remove_snapshot(&s.id)?;
        let Some(row) = self.index.session(&key)?.filter(|r| r.snapshot == s.id) else { return Ok(()) };
        let rest = self.index.snapshots_of(&s.root, &s.session_id)?;
        if row.state == State::Local {
            return self.index.set_backed_up(&key, "", 0);
        }
        self.index.remove_session(&key)?;
        if let Some(r) = rest.first() {
            self.import_manifest(&self.manifest(&r.id)?)?;
        }
        Ok(())
    }

    /// Look for chunks that some version needs and that aren't in a known pack:
    /// in every pack there, also deleted ones that stayed for that version.
    fn find_chunks(&self, needed: HashSet<String>, remote: &dyn Backend, there: &HashSet<String>, mine: &dyn Fn(&str) -> bool) -> Result<()> {
        let mut missing = std::collections::BTreeSet::new();
        for h in needed {
            if self.index.chunk(&h)?.is_none() {
                missing.insert(h);
            }
        }
        if missing.is_empty() {
            return self.index.kv_set("chunks-found", "1");
        }
        let mut lists: Vec<&String> = there.iter().filter(|k| k.starts_with("index/")).collect();
        lists.sort();
        // Not again if nothing changed.
        let looked_for = format!("looked-for:{}", remote.label());
        let checked = blake3::hash(format!("{missing:?}{lists:?}").as_bytes()).to_hex().to_string();
        if self.index.kv_get(&looked_for)?.as_ref() == Some(&checked) {
            return Ok(());
        }
        for k in lists {
            let id = id_of(k);
            let known = self.index.has_pack(id)?;
            // `remove_deleted_packs` decides about this device's.
            if !there.contains(&pack_key(id)) || (!known && mine(k)) {
                continue;
            }
            let (raw, entries) = self.store.open_pack_index(&remote.get(k)?)?;
            if !entries.iter().any(|e| missing.contains(&e.0)) {
                continue;
            }
            if !known {
                self.index.add_pack(id, 0, raw, id.split('-').next().unwrap_or(""), &[])?;
            }
            for (h, off, len) in entries.iter().filter(|e| missing.contains(&e.0)) {
                self.index.add_chunk(h, id, *off, *len)?;
            }
        }
        self.read_incomplete_again()?;
        self.index.kv_set(&looked_for, &checked)
    }

    /// A session that is still here isn't backed up by a version that lacks
    /// something, though its files haven't changed since.
    fn read_incomplete_again(&self) -> Result<()> {
        let f = Filter { states: vec![State::Local], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for r in self.index.list_sessions(&f)?.0 {
            let Some(s) = self.current_snapshot(&r.root, &r.session_id)?.filter(|s| !s.fingerprint.is_empty()) else { continue };
            if self.check_complete(&self.manifest(&s.id)?).is_err() {
                self.index.set_snapshot_fingerprint(&s.id, "")?;
                self.index.kv_set(READ_AGAIN, "1")?;
            }
        }
        Ok(())
    }

    /// Take deleted packs out of a destination, except those that hold
    /// something a version there still needs. (Its owner then saves that; see
    /// `save_from_deleted_packs`.) `deleted`: listed in records that are there.
    fn remove_deleted_packs(&self, remote: &dyn Backend, there: &mut HashSet<String>, mine: &dyn Fn(&str) -> bool, deleted: &HashSet<String>) -> Result<usize> {
        let mut going: Vec<String> = vec![];
        for k in there.iter().filter(|k| k.starts_with("packs/") || k.starts_with("index/")) {
            let id = id_of(k);
            if !deleted.contains(id) {
                continue;
            }
            // Each device removes its own, but one that doesn't use this
            // destination can't: another put its pack here.
            let owner = id.split('-').next().unwrap_or("");
            if if mine(k) { !self.index.has_pack(id)? } else { !there.contains(&format!("devices/{owner}")) } {
                going.push(id.to_string());
            }
        }
        going.sort();
        going.dedup();
        if going.is_empty() {
            return Ok(0);
        }
        let mut needed = HashSet::new();
        for j in self.index.all_manifests()? {
            let m: Manifest = serde_json::from_str(&j)?;
            if m.device == self.cfg.device_id || there.contains(&format!("snapshots/{}/{}", m.device, m.id)) {
                needed.extend(m.files.into_iter().flat_map(|f| f.chunks));
            }
        }
        let mut n = 0;
        for id in going {
            let (pk, ik) = (pack_key(&id), format!("index/{id}"));
            if there.contains(&pk) && there.contains(&ik) {
                let (raw, entries) = self.store.open_pack_index(&remote.get(&ik)?)?;
                let mut keep = false;
                for (h, ..) in entries.iter().filter(|e| needed.contains(&e.0)) {
                    // Unless another pack there has it too, and stays.
                    keep |= match self.index.chunk(h)? {
                        Some((p, ..)) => !there.contains(&pack_key(&p)) || self.index.is_deleted(&p)?,
                        None => true,
                    };
                }
                if keep {
                    if mine(&ik) {
                        self.index.add_pack(&id, 0, raw, self.device(), &entries)?;
                    }
                    continue;
                }
            }
            for k in [pk, ik] {
                if there.remove(&k) {
                    remote.delete(&k)?;
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    /// Stands for these packs and this device's versions, to notice changes.
    fn with_own_versions(&self, packs: &[String]) -> Result<String> {
        let mine: Vec<String> = self.index.all_snapshots()?.into_iter().filter(|s| s.device == self.cfg.device_id).map(|s| s.id).collect();
        Ok(blake3::hash(format!("{packs:?}{mine:?}").as_bytes()).to_hex().to_string())
    }

    /// Chunks that versions made by some devices consist of.
    fn needed_chunks(&self, by: impl Fn(&str) -> bool) -> Result<HashSet<String>> {
        let mut out = HashSet::new();
        for j in self.index.all_manifests()? {
            let m: Manifest = serde_json::from_str(&j)?;
            if by(&m.device) {
                out.extend(m.files.into_iter().flat_map(|f| f.chunks));
            }
        }
        Ok(out)
    }

    /// Put what this computer's versions need from these packs into packs of
    /// its own, for destinations where nobody could read the others.
    fn take_over(&self, packs: &[String]) -> Result<Vec<String>> {
        let mut out = vec![];
        if packs.is_empty() {
            return Ok(out);
        }
        let _lock = FileLock::acquire_within(&self.paths.lock_file(), 20)?;
        let needed = self.needed_chunks(|d| d == self.cfg.device_id)?;
        // The new ones stay here until every destination has them.
        let offload = self.store.offload.swap(false, std::sync::atomic::Ordering::Relaxed);
        let mut packer = Packer::new(self.device());
        let mut damaged = vec![];
        let mut flush = |packer: &mut Packer| -> Result<()> {
            let Some(p) = packer.flush(&self.store)? else { return Ok(()) };
            self.index.add_pack(&p.id, p.stored, p.raw, self.device(), &p.entries)?;
            let tx = self.index.begin()?;
            for (h, off, len) in &p.entries {
                self.index.move_chunk(h, &p.id, *off, *len)?;
            }
            tx.commit()?;
            out.push(p.id);
            Ok(())
        };
        let done = (|| -> Result<()> {
            for id in packs {
                let data = match self.store.read_pack(id) {
                    Ok(d) => d,
                    // Damaged here. Maybe not in a destination.
                    Err(e) if self.store.local.exists(&pack_key(id))? => match self.store.mend_pack(id)? {
                        Some(d) => d,
                        None if self.all_at_hand() => {
                            damaged.push(id.clone());
                            continue;
                        }
                        None => return Err(e),
                    },
                    Err(e) => return Err(e),
                };
                for (h, off, len) in self.index.chunks_in_pack(id)?.into_iter().filter(|c| needed.contains(&c.0)) {
                    match data.get(off as usize..(off + len) as usize).filter(|d| blake3::hash(d).to_hex().as_str() == h) {
                        Some(d) => packer.add(h, d),
                        None => damaged.push(id.clone()),
                    }
                }
                if packer.is_full() {
                    flush(&mut packer)?;
                }
            }
            flush(&mut packer)
        })();
        self.store.offload.store(offload, std::sync::atomic::Ordering::Relaxed);
        done?;
        self.drop_packs(&damaged)?;
        Ok(out)
    }

    /// Some of this device's versions may rely on packs that are deleted, or
    /// about to be: put what they need into new packs. Hands back their ids.
    fn save_from_deleted_packs(&self) -> Result<Vec<String>> {
        let packs = self.index.deleted_packs_here()?;
        if packs.is_empty() {
            return Ok(vec![]);
        }
        // They may stay for long, if another computer that needs them is off.
        let checked = self.with_own_versions(&packs)?;
        if self.index.kv_get("deleted-packs-checked")?.as_deref() == Some(&checked) {
            return Ok(vec![]);
        }
        let _lock = FileLock::acquire_within(&self.paths.lock_file(), 20)?;
        let needed = self.needed_chunks(|d| d == self.cfg.device_id)?;
        self.use_other_copies(&packs, &needed)?;
        let mut packer = Packer::new(self.device());
        let mut out = vec![];
        let mut lost = vec![];
        let mut unsure = false;
        // The new pack stays here until every destination has it.
        let offload = self.store.offload.swap(false, std::sync::atomic::Ordering::Relaxed);
        let mut flush = |packer: &mut Packer| -> Result<()> {
            if let Some(p) = packer.flush(&self.store)? {
                self.index.add_pack(&p.id, p.stored, p.raw, self.device(), &p.entries)?;
                out.push(p.id);
            }
            Ok(())
        };
        let saved = (|| -> Result<()> {
            for id in &packs {
                let chunks: Vec<_> = self.index.chunks_in_pack(id)?.into_iter().filter(|c| needed.contains(&c.0)).collect();
                if chunks.is_empty() {
                    continue;
                }
                match self.store.read_pack(id) {
                    Ok(data) => {
                        for (h, off, len) in chunks {
                            let piece = data.get(off as usize..(off + len) as usize).filter(|d| blake3::hash(d).to_hex().as_str() == h);
                            match piece {
                                Some(d) => packer.add(h, d),
                                None => lost.push(id.clone()),
                            }
                        }
                        if packer.is_full() {
                            flush(&mut packer)?;
                        }
                    }
                    Err(_) if self.nowhere(&pack_key(id))? => lost.push(id.clone()),
                    // Maybe where it is isn't at hand. Next time, then.
                    Err(_) => unsure = true,
                }
            }
            flush(&mut packer)
        })();
        self.store.offload.store(offload, std::sync::atomic::Ordering::Relaxed);
        saved?;
        if !lost.is_empty() {
            self.drop_packs(&lost)?;
        } else if !unsure {
            self.index.kv_set("deleted-packs-checked", &checked)?;
        }
        Ok(out)
    }

    /// Read what's needed from these packs from others of this device instead,
    /// where they have it too.
    fn use_other_copies(&self, going: &[String], needed: &HashSet<String>) -> Result<()> {
        let mut wanted = HashSet::new();
        for id in going {
            wanted.extend(self.index.chunks_in_pack(id)?.into_iter().map(|c| c.0).filter(|h| needed.contains(h)));
        }
        let mut packs = self.index.packs()?;
        packs.retain(|p| p.3 == self.cfg.device_id && !going.contains(&p.0));
        packs.sort();
        for (id, ..) in packs {
            if wanted.is_empty() {
                break;
            }
            let Ok((_, entries)) = self.store.read_pack_index(&id) else { continue };
            // Here first: a hibernated session may need it.
            if !entries.iter().any(|e| wanted.contains(&e.0)) || self.store.ensure_local(&id).is_err() {
                continue;
            }
            for (h, off, len) in &entries {
                if wanted.remove(h) {
                    self.index.move_chunk(h, &id, *off, *len)?;
                }
            }
        }
        Ok(())
    }

    /// Other devices' versions, and packs, that no destination has any more.
    /// `seen`: what each of them holds.
    fn forget_what_is_gone(&self, seen: &[HashSet<String>]) -> Result<()> {
        let gone = |k: &str| !seen.iter().any(|s| s.contains(k));
        let snapshots: Vec<SnapshotRow> =
            self.index.all_snapshots()?.into_iter().filter(|s| s.device != self.cfg.device_id && gone(&format!("snapshots/{}/{}", s.device, s.id))).collect();
        let packs: Vec<String> = self.index.packs()?.into_iter().map(|p| p.0).filter(|id| gone(&pack_key(id))).collect();
        if snapshots.is_empty() && packs.is_empty() {
            return Ok(());
        }
        let Ok(_lock) = FileLock::acquire_within(&self.paths.lock_file(), 20) else { return Ok(()) };
        for s in &snapshots {
            self.forget_snapshot(s)?;
        }
        let mut lost = vec![];
        let mut left = vec![];
        for id in packs {
            // It may have been made after the destinations were listed.
            if self.nowhere(&pack_key(&id))? {
                lost.push(id);
            } else if self.index.is_deleted(&id)? {
                left.push(id);
            }
        }
        // A copy that is only here of a pack deleted by another computer: once
        // nothing is read from it any more, it can go too.
        if !left.is_empty() && self.hibernated_packs()?.iter().all(|p| self.store.pack_is_local(p)) {
            let needed = self.needed_chunks(|_| true)?;
            for id in left {
                if !self.index.chunks_in_pack(&id)?.iter().any(|c| needed.contains(&c.0)) {
                    self.store.delete_pack(&id)?;
                    lost.push(id);
                }
            }
        }
        self.drop_packs(&lost)
    }

    /// These packs don't exist any more. What they held may be in others too;
    /// what isn't has to be backed up again.
    fn drop_packs(&self, ids: &[String]) -> Result<()> {
        let mut held: HashSet<String> = HashSet::new();
        for id in ids {
            held.extend(self.index.chunks_in_pack(id)?.into_iter().map(|c| c.0));
            self.index.remove_pack(id)?;
        }
        if held.is_empty() {
            return Ok(());
        }
        let needed = self.needed_chunks(|_| true)?;
        held.retain(|h| needed.contains(h));
        if held.is_empty() {
            return Ok(());
        }
        // Those that stay first; one that's about to go is better than none.
        let going: HashSet<String> = self.index.deleted_packs_here()?.into_iter().collect();
        let mut packs: Vec<String> = self.index.packs()?.into_iter().map(|p| p.0).collect();
        packs.sort_by_key(|id| going.contains(id));
        for id in packs {
            let Ok((_, entries)) = self.store.read_pack_index(&id) else { continue };
            for (h, off, len) in entries.iter().filter(|e| held.contains(&e.0)) {
                self.index.add_chunk(h, &id, *off, *len)?;
            }
        }
        let mut missing: HashSet<String> = HashSet::new();
        for h in held {
            if self.index.chunk(&h)?.is_none() {
                missing.insert(h);
            }
        }
        if !missing.is_empty() {
            self.index.kv_set(READ_AGAIN, "1")?;
        }
        // The next backup reads the sessions that are still here once more.
        for j in self.index.all_manifests()? {
            let m: Manifest = serde_json::from_str(&j)?;
            if m.files.iter().flat_map(|f| &f.chunks).any(|h| missing.contains(h)) {
                self.index.set_snapshot_fingerprint(&m.id, "")?;
            }
        }
        Ok(())
    }

    /// Record a manifest from elsewhere (another device, or this device before a reinstall).
    pub fn import_manifest(&self, m: &Manifest) -> Result<()> {
        let json = serde_json::to_string(m)?;
        // One step, so a session woken meanwhile isn't called gone.
        let tx = self.index.begin()?;
        self.index.add_snapshot(&snapshot_row(m), &json)?;
        let key = session_key(&m.root, &m.session_id);
        let existing = self.index.session(&key)?;
        // The same version under two devices: this one's own first.
        let first = |e: &SessionRow| m.device == e.device || m.device == self.cfg.device_id;
        let newer = existing.as_ref().is_none_or(|e| e.backed_up < m.created || (e.backed_up == m.created && first(e)));
        if let Some(e) = &existing {
            // Put away here: it wakes as it was, whatever another computer did
            // with it since.
            let away = matches!(e.state, State::Archived | State::Moved) && self.index.has_snapshot(&e.snapshot)?;
            if e.state == State::Local || (away && e.snapshot != m.id) {
                return Ok(tx.commit()?);
            }
        }
        if newer {
            let state = match &existing {
                // Known to be put away (`reindex` gets here): it still is.
                Some(e) if e.device == m.device && matches!(e.state, State::Archived | State::Moved) => e.state,
                _ if m.device == self.cfg.device_id => State::Gone,
                _ => State::Remote,
            };
            self.index.upsert_from_snapshot(
                &m.root, &m.agent, &m.session_id, &m.device, state, &m.meta, m.size(), m.mtime(), m.files.len() as u32, &m.fingerprint, &m.id, m.created,
            )?;
            if !self.index.has_text(&key)? {
                self.index.set_text(&key, &m.meta.title, &format!("{}\n{}", m.meta.first_user, m.meta.last_reply))?;
            }
        }
        Ok(tx.commit()?)
    }

    /// Rebuild the local index from the local store (e.g. after deleting index.db).
    /// Hands back how many versions were read, and how many can't be.
    pub fn reindex(&mut self, progress: Progress) -> Result<(usize, usize)> {
        // Deleted ones may have files left here, if that was cut short.
        self.apply_records(20)?;
        // Whether index.db doesn't know any more what was synced. A new one still
        // doesn't, if it was only filled halfway before.
        let mut lost = self.index.is_new()? || self.index.packs()?.is_empty();
        lost |= !self.add_listed_packs()?;
        let snaps = self.store.local.list("snapshots")?;
        let total = snaps.len();
        let (mut loaded, mut unreadable) = (0, 0);
        for (i, k) in snaps.iter().enumerate() {
            progress("reindex", i, total, k);
            if hidden(k) || self.index.is_deleted(id_of(k))? {
                continue;
            }
            // A damaged one comes back from a destination.
            let Some(m) = self.store.local.get(k).ok().and_then(|sealed| self.read_version(&sealed)) else {
                unreadable += 1;
                continue;
            };
            self.import_manifest(&m)?;
            loaded += 1;
        }
        self.scan_found(progress)?;
        if let Ok(packs) = self.store.local.list("memory") {
            for k in packs {
                if let Ok(sealed) = self.store.local.get(&k) {
                    let _ = crate::recall::import_encrypted_pack(self, &k, &sealed);
                }
            }
        }
        // Unless what is missing is only in a destination that's away.
        for r in self.store.remotes.iter().filter(|r| !r.exists("hibernut.json").unwrap_or(false)) {
            // It probably isn't new: don't start over in an unplugged drive's folder.
            if lost && total > 0 && self.never_synced(r.as_ref())? {
                self.index.kv_set(&format!("sync:{}", r.label()), "0")?;
            }
        }
        if self.all_at_hand() {
            self.read_incomplete_again()?;
        }
        Ok((loaded, unreadable))
    }

    /// Take in the packs that have a list here and that index.db doesn't know.
    /// False if one can't be found or read now.
    fn add_listed_packs(&self) -> Result<bool> {
        let mut new = vec![];
        for k in self.store.local.list("index")? {
            if !self.index.has_pack(id_of(&k))? && !self.index.is_deleted(id_of(&k))? {
                new.push(k);
            }
        }
        if new.is_empty() {
            return Ok(true);
        }
        // A list is written before its pack, so one may be left without it. The
        // pack may also be only in a destination that's away.
        let mut packs = pack_set(self.store.local.as_ref())?;
        for r in &self.store.remotes {
            packs.extend(pack_set(r.as_ref()).unwrap_or_default());
        }
        let mut all = true;
        for k in &new {
            let id = id_of(k);
            // Without it, what is in that pack can't be read, but the rest can.
            match packs.contains(&pack_key(id)).then(|| self.pack_list(k)).flatten() {
                Some((raw, entries)) => self.index.add_pack(id, 0, raw, id.split('-').next().unwrap_or(""), &entries)?,
                None => all = false,
            }
        }
        Ok(all)
    }

    /// The list of a pack that is here. One that is damaged is replaced by a
    /// whole one, if a destination has that.
    fn pack_list(&self, k: &str) -> Option<(u64, Vec<(String, u64, u64)>)> {
        if let Some(list) = self.store.local.get(k).ok().and_then(|sealed| self.store.open_pack_index(&sealed).ok()) {
            return Some(list);
        }
        self.store.remotes.iter().find_map(|r| {
            let sealed = r.get(k).ok()?;
            let list = self.store.open_pack_index(&sealed).ok()?;
            let _ = self.store.local.put(k, &sealed);
            Some(list)
        })
    }

    // ----------------------------------------------------------------- prune

    /// Thin out old versions per the retention policy, then reclaim space.
    pub fn prune(&mut self, dry_run: bool, progress: Progress) -> Result<PruneReport> {
        // A damaged index was kept in case something is missing in the new one.
        let old = std::fs::metadata(index::aside(&self.paths.index_db())).ok().map(|m| now_ms() - crate::util::mtime_ms(&m));
        if !dry_run && old.is_some_and(|age| age > 30 * 86_400_000) && !self.index.is_new()? {
            let _ = index::drop_aside(&self.paths.index_db());
        }
        self.reclaim(HashSet::new(), dry_run, progress)
    }

    /// Take in versions written here that index.db doesn't know, because
    /// hibernut was stopped in between. Otherwise their packs would look unused.
    /// Only with the lock, so that nobody is writing one now.
    ///
    /// False if one is damaged here, but may be whole in a destination that
    /// isn't at hand. Until then its packs have to stay.
    fn note_own_versions(&self) -> Result<bool> {
        let mut all = true;
        for k in self.store.local.list("snapshots")? {
            if hidden(&k) || self.index.has_snapshot(id_of(&k))? || self.index.is_deleted(id_of(&k))? {
                continue;
            }
            let m = match self.read_version(&self.store.local.get(&k)?) {
                Some(m) => m,
                None => match self.version_from_destination(&k) {
                    Ok(Some(m)) => m,
                    // Nobody has it.
                    Ok(None) => {
                        self.store.local.delete(&k)?;
                        continue;
                    }
                    Err(_) => {
                        all = false;
                        continue;
                    }
                },
            };
            self.index.kv_remove("chunks-found")?;
            self.import_manifest(&m)?;
        }
        Ok(all)
    }

    /// Put a whole copy of a damaged version list here. An error if that can't
    /// be told now, because a destination isn't at hand.
    fn version_from_destination(&self, k: &str) -> Result<Option<Manifest>> {
        let mut all = self.store.remotes.len() == self.cfg.destinations.len();
        for (i, r) in self.store.remotes.iter().enumerate() {
            if !r.exists("hibernut.json").unwrap_or(false) || !(self.known_place(i)? || self.never_synced(r.as_ref())?) {
                all = false;
            } else if r.exists(k)? {
                let sealed = r.get(k)?;
                if let Some(m) = self.read_version(&sealed) {
                    self.store.local.put(k, &sealed)?;
                    return Ok(Some(m));
                }
            }
        }
        anyhow::ensure!(all);
        Ok(None)
    }

    /// `freed`: packs that versions deleted just before were in.
    fn reclaim(&mut self, mut freed: HashSet<String>, dry_run: bool, progress: Progress) -> Result<PruneReport> {
        let _lock = self.lock()?;
        // A backup just before may have left this on. Rewritten packs stay here
        // first: hibernated sessions may need them (see `offload_local`).
        self.store.offload.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut rep = PruneReport { dry_run, ..Default::default() };
        let me = self.cfg.device_id.clone();
        if !dry_run && !self.note_own_versions()? {
            return Ok(rep);
        }
        let mut by_session: HashMap<(String, String), Vec<SnapshotRow>> = HashMap::new();
        for s in self.index.all_snapshots()? {
            if s.device == me {
                by_session.entry((s.root.clone(), s.session_id.clone())).or_default().push(s);
            }
        }
        let protected: HashSet<String> = {
            let (rows, _) = self.index.list_sessions(&Filter::default())?;
            rows.into_iter().map(|r| r.snapshot).collect()
        };
        let mut doomed = vec![];
        for (_, mut snaps) in by_session {
            snaps.sort_by_key(|s| std::cmp::Reverse(s.created));
            let keep = retention_keep(&snaps, &self.cfg.retention);
            for s in snaps {
                if !keep.contains(&s.id) && !s.pinned && !protected.contains(&s.id) {
                    doomed.push(s);
                }
            }
        }
        rep.snapshots_removed = doomed.len();
        let going: HashSet<&str> = doomed.iter().map(|s| s.id.as_str()).collect();
        for s in &doomed {
            let stays = self.index.snapshots_of(&s.root, &s.session_id)?.iter().any(|c| c.created == s.created && !going.contains(c.id.as_str()));
            rep.versions_removed += usize::from(!stays);
        }
        if !dry_run {
            self.record_deleted(&doomed.iter().map(|s| s.id.clone()).collect::<Vec<_>>())?;
            for s in &doomed {
                freed.extend(self.packs_of(&self.manifest(&s.id)?)?);
                self.store.delete_manifest(&s.device, &s.id)?;
                let _ = self.store.delete_recall_packs(&s.device, &s.id);
                self.index.remove_snapshot(&s.id)?;
            }
        }
        // Which chunks are still used by any snapshot (any device)?
        let mut live: HashSet<String> = HashSet::new();
        let doomed_ids: HashSet<&str> = doomed.iter().map(|s| s.id.as_str()).collect();
        for s in self.index.all_snapshots()? {
            if dry_run && doomed_ids.contains(s.id.as_str()) {
                continue;
            }
            if let Some(j) = self.index.snapshot_manifest(&s.id)? {
                let m: Manifest = serde_json::from_str(&j)?;
                for f in m.files {
                    live.extend(f.chunks);
                }
            }
        }
        let packs: Vec<_> = self.index.packs()?.into_iter().filter(|p| p.3 == me).collect();
        let total = packs.len();
        // A copy of this data folder uploads packs first and the versions that
        // are in them later. Until then they look like nobody needs them.
        let new = self.index.packs_found_since(now_ms() - 30 * 86_400_000)?;
        let mut packer = Packer::new(&me);
        let mut retired: Vec<String> = vec![];
        let mut dead: Vec<String> = vec![];
        for (n, (id, bytes, raw, _)) in packs.iter().enumerate() {
            progress("prune", n, total, id);
            if new.contains(id) && !freed.contains(id) && !self.index.is_deleted(id)? {
                continue;
            }
            let chunks = self.index.chunks_in_pack(id)?;
            let live_bytes: u64 = chunks.iter().filter(|c| live.contains(&c.0)).map(|c| c.2).sum();
            if live_bytes == 0 {
                if !self.is_spare(id, &live)? {
                    // Keep what a copy of this data folder may read from it,
                    // but not the rest.
                    let Ok((_, entries)) = self.store.read_pack_index(id) else { continue };
                    let kept: Vec<_> = entries.into_iter().filter(|e| live.contains(&e.0)).collect();
                    let kept_bytes: u64 = kept.iter().map(|e| e.2).sum();
                    if (kept_bytes as f64) < 0.3 * (*raw as f64) && *raw > 1_000_000 {
                        if !dry_run {
                            // Where it is may not be at hand. Next time, then.
                            let Ok(data) = self.store.read_pack(id) else { continue };
                            for (h, off, len) in kept {
                                if !packer.has(&h) {
                                    packer.add(h, &data[off as usize..(off + len) as usize]);
                                }
                            }
                            retired.push(id.clone());
                            if packer.is_full() {
                                self.repack_flush(&mut packer, &mut retired, &mut rep)?;
                            }
                        }
                        rep.packs_rewritten += 1;
                    }
                    continue;
                }
                rep.packs_removed += 1;
                rep.bytes_freed += bytes;
                dead.push(id.clone());
            } else if (live_bytes as f64) < 0.3 * (*raw as f64) && *raw > 1_000_000 {
                if !dry_run {
                    let Ok(data) = self.store.read_pack(id) else { continue };
                    for (h, off, len) in chunks.iter().filter(|c| live.contains(&c.0)) {
                        if !packer.has(h) {
                            packer.add(h.clone(), &data[*off as usize..(*off + *len) as usize]);
                        }
                    }
                    retired.push(id.clone());
                    if packer.is_full() {
                        self.repack_flush(&mut packer, &mut retired, &mut rep)?;
                    }
                }
                rep.packs_rewritten += 1;
            }
        }
        if !dry_run {
            self.repack_flush(&mut packer, &mut retired, &mut rep)?;
            let mut new = vec![];
            for id in &dead {
                // One may have come back because someone needed it.
                if !self.index.is_deleted(id)? {
                    new.push(id.clone());
                }
            }
            self.record_deleted(&new)?;
            for id in &dead {
                self.index.remove_pack(id)?;
            }
            // Those, and any left when an earlier run was cut short.
            for k in self.store.local.list("index")?.into_iter().chain(self.store.local.list("packs")?) {
                let id = id_of(&k);
                if self.index.is_deleted(id)? && !self.index.has_pack(id)? {
                    self.store.delete_pack(id)?;
                }
            }
        }
        Ok(rep)
    }

    /// Whether a pack that this computer doesn't read from can go. What it
    /// holds may be in another pack too. If a copy of this data folder reads
    /// from this one, both must agree on which to keep: the first by name.
    fn is_spare(&self, id: &str, live: &HashSet<String>) -> Result<bool> {
        if self.index.is_deleted(id)? {
            return Ok(true);
        }
        let Ok((_, entries)) = self.store.read_pack_index(id) else { return Ok(true) };
        for (h, ..) in entries.iter().filter(|e| live.contains(&e.0)) {
            let Some((other, ..)) = self.index.chunk(h)? else { return Ok(false) };
            if !other.starts_with(&format!("{}-", self.device())) || other.as_str() > id || self.index.is_deleted(&other)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn repack_flush(&mut self, packer: &mut Packer, retired: &mut Vec<String>, rep: &mut PruneReport) -> Result<()> {
        if let Some(p) = packer.flush(&self.store)? {
            [pack_key(&p.id), format!("index/{}", p.id)].iter().try_for_each(|k| self.store.local.persist(k))?;
            // Once the old packs are recorded as deleted, adding the new one
            // moves their chunks to it.
            self.record_deleted(retired)?;
            let sizes: HashMap<String, u64> = self.index.packs()?.into_iter().map(|p| (p.0, p.1)).collect();
            self.index.add_pack(&p.id, p.stored, p.raw, &self.cfg.device_id, &p.entries)?;
            for old in retired.drain(..) {
                rep.bytes_freed += sizes.get(&old).copied().unwrap_or(0);
                self.index.remove_pack(&old)?;
                self.store.delete_pack(&old)?;
            }
            rep.bytes_freed = rep.bytes_freed.saturating_sub(p.stored);
        }
        Ok(())
    }

    // ---------------------------------------------------------------- verify

    /// Look for damaged backups. Without `deep` that only takes a moment: the
    /// lists of the versions are read, and packs looked for but not opened.
    pub fn verify(&self, deep: bool, progress: Progress) -> Result<VerifyReport> {
        let mut rep = VerifyReport { deep, ..Default::default() };
        self.check_own_versions(&mut rep)?;
        let bad = self.check_packs(&mut rep)?;
        let snaps = self.index.all_snapshots()?;
        rep.snapshots = snaps.len();
        let ids = self.short_ids()?;
        let mut checked: HashSet<String> = HashSet::new();
        let total = snaps.len();
        for (i, s) in snaps.iter().enumerate() {
            progress("verify", i, total, &s.id);
            let m = self.manifest(&s.id)?;
            for f in &m.files {
                for h in &f.chunks {
                    if !checked.insert(h.clone()) {
                        continue;
                    }
                    rep.chunks_checked += 1;
                    match self.index.chunk(h)? {
                        None => {
                            rep.missing_chunks += 1;
                            rep.problems.push(crate::t!("{} / {} 缺少数据块", "{} / {} is missing data chunks", ids.of(&s.session_id), f.stat.rel));
                        }
                        // Already said.
                        Some((pack, ..)) if bad.contains(&pack) => rep.missing_chunks += 1,
                        Some((pack, off, len)) if deep => match self.store.read_pack(&pack) {
                            Ok(raw) => {
                                let ok = raw
                                    .get(off as usize..(off + len) as usize)
                                    .map(|d| blake3::hash(d).to_hex().as_str() == h)
                                    .unwrap_or(false);
                                if !ok {
                                    rep.corrupt_chunks += 1;
                                    rep.problems.push(crate::t!("备份包 {pack} 校验失败", "Backup pack {pack} failed verification"));
                                }
                            }
                            Err(e) => {
                                rep.corrupt_chunks += 1;
                                rep.problems.push(crate::t!("备份包 {pack}：{e:#}", "Backup pack {pack}: {e:#}"));
                            }
                        },
                        Some(_) => {}
                    }
                }
            }
        }
        rep.problems.dedup();
        if deep {
            for (i, r) in self.store.remotes.iter().enumerate() {
                if self.known_place(i)? {
                    if let Err(e) = self.check_versions(r.as_ref()) {
                        rep.problems.push(format!("{}: {e:#}", r.label()));
                    }
                }
            }
        }
        let damaged = self.index.kv_with("damaged:")?.into_iter().filter_map(|(_, n)| n.parse().ok()).max().unwrap_or(0);
        if damaged > 0 {
            rep.problems.push(damaged_text(damaged));
        }
        Ok(rep)
    }

    /// The lists of this computer's versions: one that is damaged or gone is
    /// written again if index.db has it, or a backup location.
    fn check_own_versions(&self, rep: &mut VerifyReport) -> Result<()> {
        let whole = |k: &str| self.store.local.get(k).is_ok_and(|sealed| self.read_version(&sealed).is_some());
        let mut all: std::collections::BTreeSet<String> = self.store.local.list("snapshots")?.into_iter().filter(|k| !hidden(k)).collect();
        all.extend(self.index.all_snapshots()?.iter().filter(|s| s.device == self.cfg.device_id).map(|s| format!("snapshots/{}/{}", s.device, s.id)));
        all.retain(|k| !whole(k));
        if all.is_empty() {
            return Ok(());
        }
        // One may have been deleted or replaced just now.
        let _lock = self.lock()?;
        let mut lost = 0;
        for k in all {
            let id = id_of(&k);
            if self.index.is_deleted(id)? || whole(&k) {
                continue;
            }
            if self.index.has_snapshot(id)? {
                self.store.write_manifest(&self.manifest(id)?)?;
            } else if !self.store.local.exists(&k)? {
                continue;
            } else if let Ok(Some(m)) = self.version_from_destination(&k) {
                self.index.kv_remove("chunks-found")?;
                self.import_manifest(&m)?;
            } else {
                lost += 1;
                continue;
            }
            rep.mended += 1;
        }
        if lost > 0 {
            rep.problems.push(crate::t!(
                "本机有 {lost} 个版本的记录已损坏，也没有找到完好的副本，所以恢复不了这些版本",
                "{lost} saved version(s) can't be restored: their record on this computer is damaged, and no good copy of it was found"
            ));
        }
        Ok(())
    }

    /// Whether every pack that a version needs is there in full, by its size.
    /// Hands back those that can't be read now. A backup location that isn't
    /// connected is a problem as well: nobody can say that it's all there.
    fn check_packs(&self, rep: &mut VerifyReport) -> Result<HashSet<String>> {
        let away = self.not_connected()?;
        for d in self.cfg.destinations.iter().filter(|d| away.contains(&d.name)) {
            rep.problems.push(backend::unreachable_text(&d.name, d.kind.is_cloud()));
        }
        let mut places: Vec<(String, HashMap<String, Option<u64>>)> = vec![];
        let remotes = self.store.remotes.iter().filter(|r| !away.contains(&r.label()));
        for r in std::iter::once(&self.store.local).chain(remotes) {
            match r.sizes("packs") {
                Ok(packs) => places.push((r.label(), packs.into_iter().map(|(k, n)| (id_of(&k).to_string(), n)).collect())),
                Err(e) => rep.problems.push(format!("{}: {e:#}", r.label())),
            }
        }
        let mut needed = HashSet::new();
        for h in self.needed_chunks(|_| true)? {
            needed.extend(self.index.chunk(&h)?.map(|c| c.0));
        }
        let mut packs = self.index.packs()?;
        packs.retain(|p| needed.contains(&p.0));
        let mut bad = HashSet::new();
        let mut unseen = 0;
        for (id, stored, ..) in packs {
            let (mut whole, mut cut) = (false, false);
            for (place, packs) in &places {
                match packs.get(&id) {
                    None => {}
                    Some(n) if cut_short(*n, stored) => {
                        cut = true;
                        rep.problems.push(crate::t!("{place}：备份包 {id} 不完整", "{place}: backup pack {id} is incomplete"));
                    }
                    Some(_) => whole = true,
                }
            }
            if whole {
                continue;
            }
            if !cut && away.is_empty() {
                rep.problems.push(crate::t!("找不到备份包 {id}", "Backup pack {id} is missing"));
            }
            unseen += (!cut && !away.is_empty()) as usize;
            bad.insert(id);
        }
        if unseen > 0 {
            let names = away.join(crate::i18n::s("、", ", "));
            rep.problems.push(crate::t!("有 {unseen} 个备份包不在本机，要等「{names}」连上才能检查", "{unseen} backup pack(s) aren't on this computer and can only be checked once “{names}” is connected"));
        }
        Ok(bad)
    }

    // -------------------------------------------------------------- overview

    /// Local pack bytes on this computer attributable to `State::Archived` sessions.
    fn archived_local_pack_bytes(&self) -> Result<u64> {
        let f = Filter { states: vec![State::Archived], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        let rows = self.index.list_sessions(&f)?.0;
        if rows.is_empty() {
            return Ok(0);
        }
        let mut archived_chunks: HashSet<String> = HashSet::new();
        for r in &rows {
            if let Some(s) = self.put_away_snapshot(r)? {
                if let Ok(m) = self.manifest(&s.id) {
                    for fe in m.files {
                        archived_chunks.extend(fe.chunks);
                    }
                }
            }
        }
        if archived_chunks.is_empty() {
            return Ok(0);
        }
        let mut used_raw_by_pack: HashMap<String, u64> = HashMap::new();
        for h in archived_chunks {
            if let Some((pack_id, _, len)) = self.index.chunk(&h)? {
                *used_raw_by_pack.entry(pack_id).or_insert(0) += len;
            }
        }
        let pack_meta: HashMap<String, (u64, u64)> = self.index.packs()?.into_iter().map(|(id, b, raw, _)| (id, (b, raw))).collect();
        let mut total = 0u64;
        for (pack_id, used_raw) in used_raw_by_pack {
            if !self.store.pack_is_local(&pack_id) {
                continue;
            }
            let (mut stored, pack_raw) = pack_meta.get(&pack_id).copied().unwrap_or((0, 0));
            if stored == 0 {
                stored = std::fs::metadata(self.paths.store_dir().join(pack_key(&pack_id))).map(|m| m.len()).unwrap_or(0);
            }
            let share = if pack_raw > 0 && used_raw < pack_raw {
                ((stored as u128 * used_raw as u128) / (pack_raw as u128)) as u64
            } else {
                stored
            };
            total = total.saturating_add(share);
        }
        Ok(total)
    }

    pub fn overview(&self) -> Result<Overview> {
        let rows = self.index.session_stats()?;
        let (stored, stored_raw) = self.index.store_totals()?;
        let days = self.cfg.old_after_days.max(1);
        let cutoff = now_ms() - days as i64 * 86_400_000;
        let in_use = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        let eff_mode = self.effective_put_away_mode();
        let mut o = Overview {
            sessions: rows.len() as u64,
            devices: self.index.devices()?.len() as u64,
            stored_bytes: stored,
            stored_raw,
            ratio: if stored > 0 { stored_raw as f64 / stored as f64 } else { 0.0 },
            archive_days: days,
            last_backup: self.index.kv_get("last_backup")?.and_then(|v| v.parse().ok()).unwrap_or(0),
            recovery_key_saved: self.cfg.recovery_key_saved,
            pending_requests: self.index.requests(true)?.len(),
            device_name: self.cfg.device_name.clone(),
            paused: self.cfg.paused,
            store_local_bytes: dir_size(&self.paths.store_dir().join("packs")),
            ratio_estimate: self.ratio_estimate(),
            free_bytes: crate::util::free_space(&self.paths.data_dir).unwrap_or(0),
            onboarding_done: self.cfg.onboarding_done,
            onboarding_needed: self.cfg.onboarding_pending(),
            auto_backup: self.cfg.auto_backup,
            auto_put_away_enabled: self.cfg.auto_archive_days.is_some(),
            auto_put_away_days: self.cfg.auto_archive_days.unwrap_or(days),
            put_away_mode: self.cfg.put_away_mode,
            effective_put_away_mode: eff_mode,
            claude_cleanup: self.claude_cleanup(),
            unread: self.unread(),
            index_rebuilt: self.index.kv_get(REBUILT)?.and_then(|v| serde_json::from_str(&v).ok()),
            ..Default::default()
        };
        let protected = self.protected()?;
        let open = self.open_in_tool();
        let left_alone = |key: &str| protected.contains_key(key) || open.contains(key);
        let is_old = |r: &crate::index::SessionStat| r.state == State::Local && r.device == self.cfg.device_id && r.mtime < cutoff && r.mtime < in_use;
        let old: Vec<String> = rows.iter().filter(|r| is_old(r) && !left_alone(&r.key)).map(|r| r.key.clone()).collect();
        let held = self.still_needed(&old)?;
        let mut per: HashMap<AgentKind, AgentStat> = HashMap::new();
        for r in &rows {
            let a = per.entry(r.agent).or_insert_with(|| AgentStat { agent: r.agent, name: r.agent.name(), sessions: 0, raw: 0, archivable: 0, archivable_bytes: 0, archived: 0, here: 0, here_bytes: 0 });
            a.sessions += 1;
            a.raw += r.size;
            o.raw_bytes += r.size;
            match r.state {
                State::Local if r.device == self.cfg.device_id => {
                    o.local_bytes += r.size;
                    o.here += 1;
                    a.here += 1;
                    a.here_bytes += r.size;
                    if is_old(r) && (held.contains(&r.key) || left_alone(&r.key)) {
                        o.archivable_held += 1;
                    } else if is_old(r) {
                        a.archivable += 1;
                        a.archivable_bytes += r.size;
                        o.archivable += 1;
                        o.archivable_bytes += r.size;
                    }
                }
                State::Archived if r.device == self.cfg.device_id => {
                    a.archived += 1;
                    o.archived += 1;
                    o.archived_bytes += r.size;
                }
                State::Moved if r.device == self.cfg.device_id => {
                    a.archived += 1;
                    o.moved += 1;
                    o.moved_bytes += r.size;
                }
                _ => {}
            }
        }
        for k in AgentKind::all() {
            if let Some(a) = per.remove(&k) {
                o.agents.push(a);
            }
        }
        for d in &self.cfg.destinations {
            o.destinations.push(DestStatus {
                name: d.name.clone(),
                kind: backend::kind_label(&d.kind).into(),
                last_sync: self.index.kv_get(&format!("sync:{}", d.name))?.and_then(|v| v.parse().ok()).unwrap_or(0),
                error: self.index.kv_get(&format!("sync-error:{}", d.name))?.unwrap_or_default(),
            });
        }
        o.put_away_sessions = o.archived + o.moved;
        o.put_away_ready_sessions = o.archivable;
        let archived_local = if o.archived > 0 { self.archived_local_pack_bytes().unwrap_or(0) } else { 0 };
        o.freed_bytes = o.moved_bytes.saturating_add(o.archived_bytes.saturating_sub(archived_local));
        if o.archivable_bytes > 0 {
            let r = {
                let est = self.ratio_or_estimate();
                if est > 1.0 {
                    est
                } else if o.ratio > 1.0 {
                    o.ratio
                } else {
                    1.0
                }
            };
            if o.ratio_estimate == 0.0 && r > 1.0 {
                o.ratio_estimate = r;
            }
            let keep_freed = if r > 1.0 { ((o.archivable_bytes as f64) * (1.0 - 1.0 / r)) as u64 } else { 0 };
            o.put_away_ready_freed = match eff_mode {
                ArchiveMode::Move => o.archivable_bytes,
                ArchiveMode::Keep => keep_freed,
            };
        }
        if let Ok(rep) = usage::report(&self.index, usage::Range::Days(30), None, None, now_ms()) {
            o.month_usage = MonthUsage { period: rep.period, tokens: rep.total.tokens(), hit_rate: rep.total.hit_rate(), sum: rep.total, ready: self.usage_ready() };
        }
        Ok(o)
    }

    /// Friendly account label ("Claude 订阅账号 3fa1", "DeepSeek API key").
    pub fn account_label(&self, agent: AgentKind, meta: &Meta) -> String {
        let id = format!("{}:{}", agent.slug(), meta.account);
        if let Some(l) = self.cfg.account_labels.get(&id) {
            return l.clone();
        }
        let short = &meta.account[..meta.account.len().min(4)];
        match agent {
            AgentKind::Claude => match meta.provider.as_str() {
                "api_key" => "Claude API key".into(),
                "" | "login" if !short.is_empty() => crate::t!("Claude 账号 {short}", "Claude account {short}"),
                "" | "login" => crate::t!("Claude 账号", "Claude account"),
                p => crate::t!("{p}（经代理）", "{p} (via proxy)"),
            },
            AgentKind::Codex => match meta.provider.as_str() {
                "openai" | "" if !short.is_empty() => crate::t!("ChatGPT 账号 {short}", "ChatGPT account {short}"),
                "openai" | "" => crate::t!("ChatGPT 账号", "ChatGPT account"),
                p => format!("{p} API key"),
            },
            AgentKind::Agy => crate::t!("Google 账号", "Google account"),
        }
    }

    pub fn device_label(&self, device: &str) -> String {
        if device == self.cfg.device_id {
            return crate::t!("这台 {}", "This {}", self.cfg.device_name);
        }
        self.index.device_name(device).ok().flatten().unwrap_or_else(|| crate::t!("电脑 {}", "Computer {}", &device[..device.len().min(6)]))
    }

    // ---------------------------------------------------------------- semantic search

    pub fn semantic_status(&self) -> Result<crate::recall::SemanticStatus> {
        crate::recall::status(self)
    }

    pub fn semantic_download_model(&mut self, progress: Progress) -> Result<crate::recall::ModelDownloadReport> {
        crate::recall::download_model(&self.paths, progress)
    }

    pub fn semantic_backfill(&mut self, max_sessions: Option<usize>, progress: Progress) -> Result<crate::recall::BackfillReport> {
        crate::recall::backfill(self, max_sessions, progress)
    }

    pub fn semantic_rebuild(&mut self, progress: Progress) -> Result<crate::recall::BackfillReport> {
        crate::recall::rebuild(self, true, progress)
    }

    pub fn recall(&self, query: &crate::recall::RecallQuery) -> Result<crate::recall::RecallResult> {
        crate::recall::recall(self, query)
    }

    // ------------------------------------------------------------------ misc

    /// Serialize mutating work across processes (CLI, daemon, desktop app).
    pub fn lock(&self) -> Result<FileLock> {
        let lock = FileLock::acquire_then(&self.paths.lock_file(), || {
            self.ensure_current_index()?;
            self.recover_unfinished()
        })?;
        self.ensure_current_index()?;
        // Nothing may be written with a key that isn't this computer's any more.
        self.ensure_current_key()?;
        Ok(lock)
    }

    fn ensure_current_key(&self) -> Result<()> {
        anyhow::ensure!(self.has_current_key(), "{}", crate::i18n::s("这台电脑刚刚换了密钥，请重试", "This computer has just switched to another key. Try again."));
        Ok(())
    }

    /// The user has saved the recovery key of this engine, maybe after looking
    /// at it for a while: keep what was changed elsewhere meanwhile.
    pub fn confirm_recovery_key(&mut self) -> Result<()> {
        self.ensure_current_key()?;
        self.cfg = Config::load_or_init(&self.paths)?;
        self.cfg.recovery_key_saved = true;
        self.save_config()
    }

    /// Another process or window hasn't replaced the key since this one started.
    fn has_current_key(&self) -> bool {
        !matches!(Keys::load(&self.paths.identity_file()), Ok(Some(k)) if k.public_key() != self.store.keys().public_key())
    }
}

/// What to say instead of `e` if hibernut may not write to its own folder. Else
/// it reads as if the index was damaged.
pub(crate) fn no_access(paths: &Paths, e: &anyhow::Error) -> Option<anyhow::Error> {
    use rusqlite::ErrorCode::{CannotOpen, PermissionDenied, ReadOnly};
    use std::io::ErrorKind;
    let refused = |e: &std::io::Error| matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem);
    let about_files = e.chain().any(|c| {
        c.downcast_ref().is_some_and(refused)
            || matches!(c.downcast_ref(), Some(rusqlite::Error::SqliteFailure(f, _)) if matches!(f.code, CannotOpen | PermissionDenied | ReadOnly))
    });
    // The first folder there is: the others would be made in it.
    let dir = paths.data_dir.as_path();
    let there = dir.ancestors().find(|d| d.is_dir())?;
    if !about_files || !tempfile_in(there).is_err_and(|e| refused(&e)) {
        return None;
    }
    let dir = crate::util::tilde(dir);
    Some(crate::archive::why(
        "no_access",
        crate::t!(
            "hibernut 不能写入自己的文件夹 {dir}，所以什么也没做。数据没有损坏。如果是 AI 工具运行的，是它的沙箱拦住了：请让用户允许这条命令在沙箱外运行，或者改用 hibernut 的 MCP 工具。",
            "hibernut may not write to its own folder {dir}, so nothing was done. Nothing is damaged. If an AI tool ran this, its sandbox is in the way: ask the user to let this command run outside the sandbox, or use hibernut's MCP tools instead."
        ),
    ))
}

/// Make a file in this folder and remove it again.
fn tempfile_in(dir: &Path) -> std::io::Result<()> {
    let file = dir.join(format!(".hibernut-{}", uuid::Uuid::new_v4().simple()));
    std::fs::File::options().write(true).create_new(true).open(&file)?;
    std::fs::remove_file(&file)
}

/// Wait until nobody is changing anything, this process included, to replace the key.
fn alone(paths: &Paths) -> Result<FileLock> {
    alone_within(paths, 20)
}

/// Try every half second, `tries` times.
fn alone_within(paths: &Paths, tries: u32) -> Result<FileLock> {
    for n in 0..tries {
        if n > 0 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if let Some(l) = FileLock::alone(&paths.lock_file())? {
            return Ok(l);
        }
    }
    bail!("{}", crate::i18n::s("hibernut 正在处理其他任务，请稍后再试", "hibernut is busy with something else. Try again in a moment."))
}

/// Sessions can't move out while a destination doesn't have them.
fn all_synced(reps: &[SyncReport]) -> Result<()> {
    let Some(r) = reps.iter().find(|r| r.error.is_some()) else { return Ok(()) };
    Err(why(r.code.unwrap_or(archive::OTHER), archive::sync_problems(std::slice::from_ref(r)).remove(0)))
}

/// The backup of a session isn't good enough to remove the original.
fn unverified(e: anyhow::Error) -> anyhow::Error {
    match code_of(&e) {
        archive::OTHER => why(archive::VERIFY_FAILED, format!("{e:#}")),
        _ => e,
    }
}

/// Drop what an empty store has that only the key it was made with opens.
fn leave_old_key(store: &Path) {
    let _ = std::fs::remove_file(store.join("hibernut.json"));
    for dir in ["deleted", "devices", "memory"] {
        let _ = std::fs::remove_dir_all(store.join(dir));
    }
}

pub fn newer_text(n: usize) -> String {
    crate::t!("有 {n} 个版本来自更新的 hibernut，请更新这台电脑上的 hibernut", "{n} version(s) were made by a newer hibernut. Update hibernut on this computer")
}

/// What to do about versions that can't be read in a destination.
pub fn damaged_text(n: usize) -> String {
    crate::t!(
        "备份位置里有 {n} 个版本的记录已损坏，暂时无法读取。请在你的其他电脑上各同步一次，还保留着这些记录的电脑会自动修复",
        "{n} version(s) can't be read, because their record in the backup location is damaged. Sync once on each of your other computers: one that still knows them repairs it"
    )
}

/// A session as messages list it.
fn short_name(ids: &ShortIds, r: &SessionRow) -> String {
    format!("{} {}", ids.of(&r.session_id), crate::util::one_line(&r.meta.title, 30))
}

/// The first few of them.
fn some_of(names: Vec<String>) -> String {
    let more = if names.len() > 5 { "…" } else { "" };
    names.into_iter().take(5).collect::<Vec<_>>().join(crate::i18n::s("、", ", ")) + more
}

/// Whether a pack of this size somewhere isn't all of it. `stored` is its size
/// in index.db, which is 0 for one that another computer made.
fn cut_short(size: Option<u64>, stored: u64) -> bool {
    size.is_some_and(|n| n == 0 || stored > 0 && n != stored)
}

/// The packs a destination has together with their lists.
fn pack_set(r: &dyn Backend) -> Result<HashSet<String>> {
    let lists: HashSet<String> = r.list("index")?.into_iter().collect();
    Ok(r.list("packs")?.into_iter().filter(|k| lists.contains(&format!("index/{}", id_of(k)))).collect())
}

fn m_agent(m: &Manifest) -> AgentKind {
    AgentKind::parse(&m.agent).or_else(|| agents::agent_of_label(&m.root)).unwrap_or(AgentKind::Claude)
}

fn snapshot_row(m: &Manifest) -> SnapshotRow {
    SnapshotRow {
        id: m.id.clone(),
        device: m.device.clone(),
        root: m.root.clone(),
        agent: m.agent.clone(),
        session_id: m.session_id.clone(),
        created: m.created,
        size: m.size(),
        fingerprint: m.fingerprint.clone(),
        reason: m.reason.clone(),
        pinned: m.pinned,
        turns: m.meta.turns,
    }
}

/// Fails for a session that is in another place through a link to a folder. What
/// is there may be more than the session, or needed by something else.
fn ensure_all_own(root: &Root, found: &Found) -> Result<()> {
    let link = found.files.iter().find_map(|f| agents::link_on_the_way(root, &found.id, &f.rel));
    anyhow::ensure!(
        link.is_none(),
        "{}",
        crate::t!(
            "{} 是一个指向别处的文件夹链接。hibernut 不会移除链接另一头的文件，所以这个会话只能留在原处。如果要归档或删除它，请先用文件夹本身换下这个链接。",
            "{} is a link to a folder somewhere else. hibernut doesn't remove files at the other end of a link, so this session stays. To archive or delete it, put the folder itself in place of the link first.",
            link.unwrap_or_default().display()
        )
    );
    Ok(())
}

/// Where in its session a link leads to, as `rel`. None if that is elsewhere.
fn link_target(e: &FileEntry) -> Option<String> {
    let to = e.stat.link.as_ref().filter(|to| !to.starts_with('/'))?;
    let mut parts: Vec<&str> = e.stat.rel.split('/').collect();
    parts.pop();
    for part in to.split('/') {
        match part {
            "." => {}
            ".." => _ = parts.pop()?,
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Windows has two kinds of links. `at`: where this one goes.
fn leads_to_folder(files: &[FileEntry], e: &FileEntry, at: &Path) -> bool {
    let inside = link_target(e).map(|to| to + "/");
    inside.is_some_and(|dir| files.iter().any(|f| f.stat.rel.starts_with(&dir)))
        || at.parent().zip(e.stat.link.as_ref()).is_some_and(|(p, to)| p.join(to).is_dir())
}

/// Whether what is there is the link that was saved.
fn same_link(at: &Path, to: &str) -> bool {
    let there = || at.parent().is_some_and(|p| same_file::is_same_file(at, p.join(to)).unwrap_or(false));
    agents::is_link(at) && (std::fs::read_link(at).is_ok_and(|l| l == Path::new(to)) || there())
}

/// Whether links can be made where a session goes. Some drives have none, and
/// Windows only lets those make one who may.
fn links_work(dir: &Path) -> bool {
    let Some(dir) = dir.ancestors().find(|d| d.is_dir()) else { return false };
    let probe = dir.join(format!("{}{}", agents::ASIDE, uuid::Uuid::new_v4().simple()));
    let works = agents::make_link(".", &probe, true).is_ok();
    let _ = agents::remove_file(&probe);
    works
}

/// The files of a session with those its links lead to in their place. One that
/// leads out of it, or to a folder it is in, is left out.
fn without_links(files: &[FileEntry]) -> Vec<FileEntry> {
    let (links, mut out): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|e| e.stat.link.is_some());
    let real = out.len();
    for l in &links {
        let Some(to) = link_target(l).filter(|to| !l.stat.rel.starts_with(&format!("{to}/"))) else { continue };
        for i in 0..real {
            if let Some(rest) = out[i].stat.rel.strip_prefix(&to).filter(|r| r.is_empty() || r.starts_with('/')) {
                let mut copy = out[i].clone();
                copy.stat.rel = format!("{}{rest}", l.stat.rel);
                out.push(copy);
            }
        }
    }
    out
}

/// The id in `packs/<xx>/<id>`, `index/<id>` or `snapshots/<device>/<id>`.
fn id_of(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

/// Not one of ours: .DS_Store and the like.
fn hidden(key: &str) -> bool {
    id_of(key).starts_with('.')
}

fn differs(rel: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        crate::t!(
            "本机已有这个会话的另一个版本（{}）。可以另存为新会话，或加 --force 覆盖（覆盖前会自动备份）。",
            "A different version of this session already exists locally ({}). Save as a new session, or pass --force to replace it (backed up first).",
            rel
        )
    )
}

/// Write the packer's buffered chunks out as one pack and record it.
fn flush_pack(store: &Store, index: &Index, packer: &mut Packer, rep: &mut BackupReport) -> Result<()> {
    if let Some(p) = packer.flush(store)? {
        index.add_pack(&p.id, p.stored, p.raw, &packer.device, &p.entries)?;
        rep.stored_bytes += p.stored;
    }
    Ok(())
}

/// Remembers that reading failed, for a reader of it that doesn't say.
struct Watched<R> {
    inner: R,
    error: Option<String>,
}

impl<R: std::io::Read> std::io::Read for Watched<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let r = self.inner.read(out);
        if let Err(e) = &r {
            self.error.get_or_insert_with(|| e.to_string());
        }
        r
    }
}

fn missing_chunk(hash: &str) -> String {
    crate::t!(
        "备份缺少数据块 {}，请先同步，再试一次。如果还是不行，请检查备份位置",
        "Missing chunk {} — sync, then try again. If that doesn't help, check your backup location",
        &hash[..12]
    )
}

/// Reads a backed-up file chunk by chunk, verifying each chunk and, at the end, the whole file.
pub struct ChunkStream<'a> {
    engine: &'a Engine,
    entry: &'a FileEntry,
    next: usize,
    buf: Vec<u8>,
    pos: usize,
    whole: blake3::Hasher,
    done: bool,
}

impl std::io::Read for ChunkStream<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let err = |m: String| std::io::Error::new(std::io::ErrorKind::InvalidData, m);
        while self.pos >= self.buf.len() {
            if self.next >= self.entry.chunks.len() {
                if !self.done {
                    self.done = true;
                    if self.whole.finalize().to_hex().as_str() != self.entry.hash {
                        return Err(err(crate::t!("文件 {} 校验失败，可能已损坏", "File {} failed verification (may be corrupted)", self.entry.stat.rel)));
                    }
                }
                return Ok(0);
            }
            let h = &self.entry.chunks[self.next];
            self.next += 1;
            let (pack, off, len) = self
                .engine
                .index
                .chunk(h)
                .map_err(|e| err(e.to_string()))?
                .ok_or_else(|| err(missing_chunk(h)))?;
            let raw = self.engine.store.read_pack(&pack).map_err(|e| err(format!("{e:#}")))?;
            let data = raw.get(off as usize..(off + len) as usize).ok_or_else(|| err(crate::t!("备份包 {pack} 不完整，请检查备份位置", "Backup pack {pack} is incomplete — check your backup location")))?;
            if blake3::hash(data).to_hex().as_str() != h {
                return Err(err(crate::t!("数据块 {} 校验失败，可能已损坏", "Chunk {} failed verification (may be corrupted)", &h[..12])));
            }
            self.whole.update(data);
            self.buf.clear();
            self.buf.extend_from_slice(data);
            self.pos = 0;
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Places in a queue where every fork is ahead of what it goes on from.
/// Sessions that aren't in it can go at any time.
fn forks_first(forks: &HashMap<String, Vec<String>>) -> HashMap<String, usize> {
    let mut place: HashMap<String, usize> = HashMap::new();
    // As many rounds as the longest chain can take.
    for _ in 0..forks.len() {
        for (fork, from) in forks {
            let after = place.get(fork).copied().unwrap_or(0) + 1;
            for k in from {
                let p = place.entry(k.clone()).or_default();
                *p = (*p).max(after);
            }
        }
    }
    place
}

/// Fails for a conversation that is all there but can't be shown.
fn readable_format(agent: AgentKind, id: &str, rels: &[String]) -> Result<()> {
    if agent == AgentKind::Agy && agents::agy::only_old_format(id, rels) {
        return Err(why(
            archive::OLD_FORMAT,
            crate::t!(
                "这个 Antigravity 会话是旧格式，hibernut 读不出里面的文字，所以不能在这里显示。备份、归档和恢复都不受影响，要看内容请在 Antigravity 里打开。",
                "This Antigravity conversation is in an old format. hibernut can't read its text, so it can't be shown here. Backing it up, archiving and restoring it all work; open it in Antigravity to read it."
            ),
        ));
    }
    Ok(())
}

/// The file that holds the conversation, else the session's first one.
fn main_file(agent: AgentKind, id: &str, rels: &[String]) -> String {
    agents::primary_file(agent, id, rels).or_else(|| rels.first().cloned()).unwrap_or_default()
}

fn folder_of(p: &Path) -> String {
    p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Do two backup locations write to the same place?
fn same_place(a: &crate::config::DestinationKind, b: &crate::config::DestinationKind) -> bool {
    use crate::config::DestinationKind::{Folder, Webdav, S3};
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.components().collect());
    let url = |e: &str| e.trim().trim_end_matches('/').to_lowercase();
    let root = |r: &str| Some(r.trim_matches('/')).filter(|r| !r.is_empty()).unwrap_or("hibernut-store").to_string();
    match (a, b) {
        (Folder { path: a }, Folder { path: b }) => real(a) == real(b),
        (Webdav { endpoint: a, username: ua, root: ra, .. }, Webdav { endpoint: b, username: ub, root: rb, .. }) => (url(a), ua, root(ra)) == (url(b), ub, root(rb)),
        (S3 { endpoint: a, bucket: ba, root: ra, .. }, S3 { endpoint: b, bucket: bb, root: rb, .. }) => (url(a), ba, root(ra)) == (url(b), bb, root(rb)),
        // Two accounts of Google Drive can't be told apart from here.
        _ => false,
    }
}

/// A folder a session is pointed to: it must be there. Handed back the way a
/// tool started in it sees it (no links, `..` or slash at the end), because
/// Claude looks for its sessions in a folder named after exactly that.
fn project_folder(dir: &str) -> Result<String> {
    let p = Path::new(dir);
    anyhow::ensure!(p.is_absolute() && p.is_dir(), "{}", crate::t!("指定的项目目录不存在：{dir}", "Project folder does not exist: {dir}"));
    // On Windows a tool sees the folder as it was typed, and `canonicalize` would
    // turn it into its long form, which tools don't use.
    let real = if cfg!(windows) { std::path::absolute(p)? } else { p.canonicalize()? };
    Ok(real.components().collect::<PathBuf>().to_string_lossy().into_owned())
}

/// Writes to a file and remembers what was sent there.
struct Hashing {
    file: std::fs::File,
    hash: blake3::Hasher,
    /// Compressing writers drop errors at the end.
    failed: Option<std::io::Error>,
}

impl Hashing {
    fn finish(self) -> Result<(std::fs::File, String)> {
        match self.failed {
            Some(e) => Err(e.into()),
            None => Ok((self.file, self.hash.finalize().to_hex().to_string())),
        }
    }
}

impl std::io::Write for Hashing {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.file.write(buf) {
            Ok(n) => {
                self.hash.update(&buf[..n]);
                Ok(n)
            }
            Err(e) => {
                if e.kind() != std::io::ErrorKind::Interrupted {
                    self.failed = Some(std::io::Error::new(e.kind(), e.to_string()));
                }
                Err(e)
            }
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// blake3 of a file's first bytes.
fn hash_start(path: &Path, len: u64) -> Result<String> {
    let mut h = blake3::Hasher::new();
    std::io::copy(&mut std::io::Read::take(std::fs::File::open(path)?, len), &mut h)?;
    Ok(h.finalize().to_hex().to_string())
}

/// blake3 of a file on disk, streamed.
fn hash_file(path: &Path) -> Result<String> {
    let mut h = blake3::Hasher::new();
    let mut f = std::fs::File::open(path).with_context(|| crate::t!("读取失败：{}", "Couldn't read {}", path.display()))?;
    std::io::copy(&mut f, &mut h)?;
    Ok(h.finalize().to_hex().to_string())
}

/// Rewrite a JSON-lines file line by line (zstd in, zstd out), without holding it in memory.
fn transform_stream(input: impl std::io::Read, out: impl std::io::Write, f: &dyn Fn(&str) -> String) -> Result<()> {
    use std::io::{BufRead, BufReader, Write};
    let mut input = BufReader::with_capacity(1 << 20, input);
    let is_zst = input.fill_buf()?.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]);
    let mut reader: Box<dyn BufRead> = if is_zst {
        let mut d = zstd::stream::Decoder::with_buffer(input)?;
        d.window_log_max(31)?;
        Box::new(BufReader::with_capacity(1 << 20, d))
    } else {
        Box::new(input)
    };
    let mut writer: Box<dyn Write> = if is_zst {
        Box::new(zstd::stream::Encoder::new(out, 3)?.auto_finish())
    } else {
        Box::new(std::io::BufWriter::with_capacity(1 << 20, out))
    };
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        match std::str::from_utf8(&line) {
            Ok(text) => writer.write_all(f(text).as_bytes())?,
            Err(_) => writer.write_all(&line)?,
        }
    }
    writer.flush()?;
    Ok(())
}

/// Keep the newest snapshot per day / ISO week / month, up to the configured counts.
fn retention_keep(snaps_newest_first: &[SnapshotRow], r: &crate::config::Retention) -> HashSet<String> {
    use chrono::{Datelike, TimeZone};
    let mut keep = HashSet::new();
    if let Some(first) = snaps_newest_first.first() {
        keep.insert(first.id.clone());
    }
    let mut buckets = |n: u32, key: &dyn Fn(chrono::DateTime<chrono::Local>) -> String| {
        let mut seen: Vec<String> = vec![];
        for s in snaps_newest_first {
            let Some(t) = chrono::Local.timestamp_millis_opt(s.created).single() else { continue };
            let k = key(t);
            if !seen.contains(&k) {
                if seen.len() as u32 >= n {
                    break;
                }
                seen.push(k);
                keep.insert(s.id.clone());
            }
        }
    };
    buckets(r.daily, &|t| t.format("%Y-%m-%d").to_string());
    buckets(r.weekly, &|t| format!("{}-W{}", t.iso_week().year(), t.iso_week().week()));
    buckets(r.monthly, &|t| t.format("%Y-%m").to_string());
    keep
}

fn file_mode(m: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        0
    }
}

fn set_mode(p: &Path, mode: u32) {
    #[cfg(unix)]
    if mode != 0 {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (p, mode);
}

/// Bytes under a folder (0 if it doesn't exist).
fn dir_size(p: &Path) -> u64 {
    walkdir::WalkDir::new(p).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files are listed before the scan writes. A fork archived in between must
    /// not come back into the note: its parent could never be archived while
    /// another folder can't be read.
    #[test]
    fn a_fork_archived_during_a_scan_stays_forgotten() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, f) = ("019a0000-0000-7000-8000-000000000001", "019a0000-0000-7000-8000-000000000002");
        let codex = tmp.path().join("codex");
        std::fs::create_dir_all(codex.join("sessions")).unwrap();
        for (id, base) in [(a, serde_json::Value::Null), (f, serde_json::json!({"thread_id": a, "end_ordinal_exclusive": 1}))] {
            let line = serde_json::json!({"timestamp": "2026-12-01T10:00:00Z", "type": "session_meta", "payload": {"id": id, "cwd": "/w", "history_base": base}});
            std::fs::write(codex.join(format!("sessions/rollout-2026-12-01T10-00-00-{id}.jsonl")), format!("{line}\n")).unwrap();
        }
        let e = Engine::open_at(Paths { config_file: tmp.path().join("config.toml"), data_dir: tmp.path().join("data") }).unwrap();
        let root = Root { label: "codex".into(), agent: AgentKind::Codex, path: codex };
        let found: Vec<_> = agents::discover(&root).unwrap().into_iter().map(|x| (root.clone(), x)).collect();
        let key = session_key("codex", f);
        for (state, noted) in [(State::Local, true), (State::Archived, false), (State::Moved, false)] {
            e.index.upsert_local("codex", AgentKind::Codex, f, "here", None, 1, 1, 1, "").unwrap();
            e.index.set_state(&key, state).unwrap();
            e.forget_forks(std::slice::from_ref(&key)).unwrap();
            e.note_forks(&found, true).unwrap();
            assert_eq!(e.forks().unwrap().contains_key(&key), noted);
        }
    }

    /// Where links can't be made, a session has the files they lead to instead.
    #[test]
    fn files_in_place_of_links() {
        let file = |rel: &str, link: Option<&str>| FileEntry {
            stat: FileStat { rel: rel.into(), link: link.map(str::to_string), ..Default::default() },
            hash: rel.into(),
            chunks: vec![],
            mode: 0,
        };
        let files = [
            file("brain/i/tool/index.js", None),
            file("brain/i/tool/lib/a.js", None),
            file("brain/i/toolbox", None),
            file("brain/i/.bin/tool", Some("../tool/index.js")),
            file("brain/i/copy", Some("tool")),
            file("brain/i/tool/itself", Some("..")),
            file("brain/i/away", Some("/work/tool")),
            file("brain/i/up", Some("../../../../work")),
            file("brain/i/nothing", Some("gone")),
        ];
        let got: Vec<(String, String)> = without_links(&files).into_iter().map(|e| (e.stat.rel, e.hash)).collect();
        let same = |rel: &str| (rel.to_string(), rel.to_string());
        let copy = |rel: &str, of: &str| (rel.to_string(), of.to_string());
        assert_eq!(got, [
            same("brain/i/tool/index.js"),
            same("brain/i/tool/lib/a.js"),
            same("brain/i/toolbox"),
            copy("brain/i/.bin/tool", "brain/i/tool/index.js"),
            copy("brain/i/copy/index.js", "brain/i/tool/index.js"),
            copy("brain/i/copy/lib/a.js", "brain/i/tool/lib/a.js"),
        ]);
        let dir = tempfile::tempdir().unwrap();
        assert!(cfg!(windows) || links_work(&dir.path().join("not/there/yet")));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
