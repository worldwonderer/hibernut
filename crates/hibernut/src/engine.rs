//! The core: scan → back up → archive / restore → sync → prune.
//! Every front end (CLI, web UI, MCP, TUI, tray app) calls into this.

use crate::agents::{self, AgentKind, FileStat, Found, Meta, Root};
use crate::backend::{self, Backend, LocalBackend};
use crate::config::{Config, Paths};
use crate::crypto::Keys;
use crate::index::{session_key, Filter, Index, SessionRow, SnapshotRow, State};
use crate::store::{chunk_reader, pack_key, DeviceInfo, FileEntry, Manifest, Packer, RepoInfo, Store, KEY_FILE};
use crate::usage::{self, Source};
use crate::util::now_ms;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Progress callback: (stage, done, total, detail).
pub type Progress<'a> = &'a (dyn Fn(&str, usize, usize, &str) + Sync);

/// Bump when session parsing changes, so cached titles get refreshed.
const META_VERSION: &str = "5";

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

fn usage_mark(row: &SessionRow) -> String {
    format!("{USAGE_SNAPSHOT}{}", row.snapshot)
}

pub fn no_progress(_: &str, _: usize, _: usize, _: &str) {}

pub struct Engine {
    pub paths: Paths,
    pub cfg: Config,
    pub index: Index,
    pub store: Store,
}

#[derive(Debug, Default, Serialize)]
pub struct ScanReport {
    pub found: usize,
    pub changed: usize,
    pub gone: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct BackupReport {
    pub sessions: usize,
    pub snapshots: usize,
    pub unchanged: usize,
    pub new_bytes: u64,
    pub stored_bytes: u64,
    pub failed: Vec<(String, String)>,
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
pub struct ArchiveReport {
    pub mode: ArchiveMode,
    pub archived: Vec<String>,
    /// Bytes brought back to this computer (moved-out sessions kept here again).
    pub fetched: u64,
    /// Net space given back on this computer (originals minus what we keep).
    pub freed: u64,
    pub skipped_in_use: Vec<String>,
    pub skipped_other: Vec<(String, String)>,
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct DeleteReport {
    pub deleted: Vec<String>,
    /// Space given back on this computer (originals and local backup data).
    pub freed: u64,
    pub skipped_in_use: Vec<String>,
    pub skipped_other: Vec<(String, String)>,
}

/// Largest batch of originals handled at once by 收起 / 移走, so the extra
/// space needed in between stays small.
const BATCH_MAX: u64 = 2 << 30;

#[derive(Debug, Default, Clone)]
pub struct RestoreOpts {
    pub snapshot: Option<String>,
    /// Re-point the project path: (old prefix, new prefix).
    pub map: Option<(String, String)>,
    /// Save as a new session (new id) instead of putting the original back.
    pub as_new: bool,
    /// Overwrite a different version already on disk (it is backed up first).
    pub force: bool,
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct RestoreReport {
    pub key: String,
    pub session_id: String,
    pub files: usize,
    pub bytes: u64,
    pub skipped_same: usize,
    pub resume: Option<String>,
    pub project: String,
    pub dry_run: bool,
}

/// Restore refused because the project folder is gone; the UI asks for a new one.
#[derive(Debug)]
pub struct PathGone {
    pub project: String,
}
impl std::fmt::Display for PathGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = crate::t!(
            "原来的项目目录不见了：{}。请用 --map 旧路径=新路径 指定新目录。",
            "Original project folder not found: {}. Use --map OLD=NEW to point it to a new folder.",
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
    pub error: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct PruneReport {
    pub snapshots_removed: usize,
    pub packs_removed: usize,
    pub packs_rewritten: usize,
    pub bytes_freed: u64,
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct VerifyReport {
    pub snapshots: usize,
    pub chunks_checked: usize,
    pub missing_chunks: usize,
    pub corrupt_chunks: usize,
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
    /// 收起: count, original size.
    pub archived: u64,
    pub archived_bytes: u64,
    /// 移走: count, original size.
    pub moved: u64,
    pub moved_bytes: u64,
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
        std::fs::create_dir_all(&paths.data_dir)?;
        let cfg = Config::load_or_init(&paths)?;
        crate::i18n::set(&cfg.language);
        let keys = match Keys::load(&paths.identity_file())? {
            Some(k) => k,
            None => {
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
                Err(e) => eprintln!("{}", crate::t!("连不上 {}，请检查地址和权限：{e:#}", "Couldn't connect to {} (check address and access): {e:#}", d.name)),
            }
        }
        let store = Store::new(local, remotes, keys, cfg.compression_level)?;
        let index = Index::open(&paths.index_db())?;
        index.upsert_device(&cfg.device_id, &cfg.device_name, std::env::consts::OS, now_ms())?;
        Ok(Engine { paths, cfg, index, store })
    }

    /// Set up this computer with an existing recovery key (new computer / reinstall).
    pub fn recover(paths: &Paths, recovery_key: &str) -> Result<()> {
        let keys = Keys::from_recovery_key(recovery_key)?;
        if let Some(existing) = Keys::load(&paths.identity_file())? {
            if existing.public_key() == keys.public_key() {
                return Ok(());
            }
            let store_has_data = paths.store_dir().join("hibernut.json").exists();
            anyhow::ensure!(
                !store_has_data || !paths.store_dir().join("packs").exists(),
                "{}",
                crate::t!(
                    "这台电脑已有另一把恢复密钥的备份（{}）。请先把该目录挪走或改名，再恢复。",
                    "This computer already has a backup made with a different recovery key ({}). Rename or remove that folder before recovering.",
                    paths.store_dir().display()
                )
            );
            let _ = std::fs::remove_file(paths.store_dir().join("hibernut.json"));
        }
        std::fs::create_dir_all(&paths.data_dir)?;
        keys.save(&paths.identity_file())?;
        Ok(())
    }

    /// Before adding a backup location: if it already holds backups made with
    /// another key (this is a new or reinstalled computer), switch to the key
    /// stored there so those backups open here. Returns true if it switched.
    pub fn adopt_key_from(&mut self, remote: &dyn Backend) -> Result<bool> {
        if !remote.exists("hibernut.json")? {
            return Ok(false);
        }
        let info: RepoInfo = serde_json::from_slice(&remote.get("hibernut.json")?)?;
        if info.public_key == self.store.keys().public_key() {
            return Ok(false);
        }
        let keys = match remote.get(KEY_FILE) {
            Ok(b) => Keys::parse(&String::from_utf8_lossy(&b))?,
            Err(_) => bail!(
                "{}",
                crate::t!(
                    "{} 里的备份用了另一把恢复密钥，但那里没有密钥文件。请先运行 hibernut init --recover 输入原密钥，再重新添加。",
                    "Backups in {} use a different recovery key and have no key file. Run hibernut init --recover with the original recovery key, then add this backup location again.",
                    remote.label()
                )
            ),
        };
        anyhow::ensure!(keys.public_key() == info.public_key, "{}", crate::i18n::s("备份位置里的密钥文件和备份不匹配，请确认没有混放不同备份", "Key file doesn't match the backups here. Make sure two backups weren't mixed."));
        let has_packs = std::fs::read_dir(self.paths.store_dir().join("packs"))
            .map(|d| d.flatten().any(|e| std::fs::read_dir(e.path()).map(|mut f| f.next().is_some()).unwrap_or(true)))
            .unwrap_or(false);
        anyhow::ensure!(
            !has_packs && self.index.all_snapshots()?.is_empty(),
            "{}",
            crate::t!(
                "{} 里已有另一套备份，不能和本机现有的备份或已收起会话合并。请换一个空文件夹。",
                "{} already holds a different backup set and can't be merged with local backups or hibernated sessions. Pick another folder.",
                remote.label()
            )
        );
        keys.save(&self.paths.identity_file())?;
        let _ = std::fs::remove_file(self.paths.store_dir().join("hibernut.json"));
        *self = Engine::open_at(self.paths.clone())?;
        Ok(true)
    }

    pub fn save_config(&self) -> Result<()> {
        self.cfg.save(&self.paths)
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
        Ok(self.scan_found(progress)?.0)
    }

    /// `scan`, also handing back the sessions it found on disk.
    fn scan_found(&mut self, progress: Progress) -> Result<(ScanReport, Vec<(Root, Found)>)> {
        let mut rep = ScanReport::default();
        // Re-read titles etc. when the parsers improve.
        if self.index.kv_get("meta_version")?.as_deref() != Some(META_VERSION) {
            self.index.conn.execute("UPDATE sessions SET meta_fp=''", [])?;
            self.index.kv_set("meta_version", META_VERSION)?;
        }
        let mut seen: HashSet<String> = HashSet::new();
        let device = self.device().to_string();
        let roots = self.roots();
        // Walking the folders can take a while on a big machine; say so.
        progress("scan", 0, 0, "");
        let bg = crate::util::is_background();
        let per_root: Vec<Vec<Found>> = std::thread::scope(|s| {
            let hs: Vec<_> = roots
                .iter()
                .map(|r| {
                    s.spawn(move || {
                        crate::util::inherit_background(bg);
                        agents::discover(r).unwrap_or_default()
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        let all_found: Vec<(Root, Found)> =
            roots.iter().zip(per_root).flat_map(|(r, fs)| fs.into_iter().map(move |f| (r.clone(), f))).collect();
        // How well these sessions compress, so 收起 can say what it saves.
        if self.ratio_estimate() == 0.0 {
            let _ = self.estimate_ratio_from(&all_found);
        }
        let total = all_found.len();
        progress("scan", 0, total, "");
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
        let left = |root: &Root, f: &Found, key: &str| -> Result<bool> {
            let local = self.index.session_state(key)? == Some(State::Local);
            Ok(!local && !f.files.iter().any(|s| root.path.join(&s.rel).exists()))
        };
        // Unchanged sessions only need their size and time refreshed.
        let mut todo: Vec<usize> = vec![];
        // If a key turns up twice, the last one found is the one kept.
        let last: HashMap<String, usize> = all_found.iter().enumerate().map(|(i, (_, f))| (session_key(&f.root, &f.id), i)).collect();
        for (i, (root, f)) in all_found.iter().enumerate() {
            maybe_commit!();
            let key = session_key(&f.root, &f.id);
            if last.get(&key) != Some(&i) || left(root, f, &key)? {
                continue;
            }
            let fp = f.fingerprint();
            let need_meta = self.index.session_meta_fp(&key)?.as_deref() != Some(fp.as_str()) || !self.index.has_text(&key)?;
            if need_meta {
                todo.push(i);
            } else {
                self.index.upsert_local(&f.root, f.agent, &f.id, &device, None, f.size(), f.mtime(), f.files.len() as u32, &fp)?;
            }
            seen.insert(key);
        }
        // Read the new and changed ones on a few threads; write them here.
        let mut done = total - todo.len();
        progress("scan", done, total, "");
        if !todo.is_empty() {
            let threads = crate::util::io_threads().min(todo.len());
            let ctx = agents::DescribeCtx::default();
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
                for (i, (meta, text)) in recv {
                    maybe_commit!();
                    let (root, f) = &all_found_ref[i];
                    let key = session_key(&f.root, &f.id);
                    if left(root, f, &key)? {
                        continue;
                    }
                    self.index.upsert_local(&f.root, f.agent, &f.id, &device, Some(&meta), f.size(), f.mtime(), f.files.len() as u32, &f.fingerprint())?;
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
            if roots.iter().any(|r| r.label == row.root) {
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
        let back: HashSet<String> = roots
            .iter()
            .filter(|r| missing.iter().any(|(_, row)| row.root == r.label))
            .flat_map(|r| agents::discover(r).unwrap_or_default())
            .map(|f| session_key(&f.root, &f.id))
            .collect();
        if tx.is_none() {
            tx = Some(self.index.begin()?);
        }
        for (key, row) in missing {
            if back.contains(&key) || self.index.session_state(&key)? != Some(State::Local) {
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
        if let Some(t) = tx.take() {
            t.commit()?;
        }
        progress("scan", total, total, "");
        Ok((rep, all_found))
    }

    /// Read token counts from new and changed session files. The first time
    /// this reads every transcript, so it isn't part of `scan`.
    pub fn scan_usage(&mut self, progress: Progress) -> Result<usize> {
        if self.index.kv_get("usage_version")?.as_deref() != Some(usage::USAGE_VERSION) {
            self.index.conn.execute("DELETE FROM usage_files", [])?;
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
        for (root, rel) in known.keys() {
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
        let files = m.files.iter().filter(|e| usage::is_source(row.agent, &e.stat.rel));
        let read: std::io::Result<Vec<_>> = files.map(|e| usage::read(row.agent, &mut self.file_reader(e), e.stat.mtime)).collect();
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

    /// Find one session on disk right now.
    fn find_on_disk(&self, root: &Root, id: &str) -> Option<Found> {
        agents::discover_one(root, id)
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
        let (_, found) = self.scan_found(progress)?;
        // With destinations, new packs go straight there and don't stay here,
        // except for 收起, which keeps its compressed copy on this computer.
        let offload = reason != "archive"
            && !self.store.remotes.is_empty()
            && self.store.remotes.iter().all(|r| self.store.check_remote(r.as_ref()).is_ok());
        self.store.offload.store(offload, std::sync::atomic::Ordering::Relaxed);
        let mut rep = BackupReport::default();
        let mut todo: Vec<(Root, Found)> = vec![];
        for (root, f) in found {
            let key = session_key(&f.root, &f.id);
            if let Some(only) = only {
                if !only.contains(&key) {
                    continue;
                }
            }
            let latest = self.index.latest_snapshot(&f.root, &f.id)?;
            if latest.as_ref().map(|s| s.fingerprint == f.fingerprint()).unwrap_or(false) {
                rep.unchanged += 1;
                continue;
            }
            todo.push((root, f));
        }
        rep.sessions = todo.len();
        let mut packer = Packer::new(self.device());
        let mut pending: Vec<Manifest> = vec![];
        let total = todo.len();
        for (i, (root, f)) in todo.iter().enumerate() {
            let key = session_key(&f.root, &f.id);
            progress("backup", i, total, &key);
            match self.snapshot_session(root, f, reason, &mut packer, &mut rep) {
                Ok(Some(m)) => pending.push(m),
                Ok(None) => rep.unchanged += 1,
                Err(e) => rep.failed.push((key, format!("{e:#}"))),
            }
            if packer.is_full() {
                self.flush(&mut packer, &mut pending, &mut rep)?;
            }
        }
        self.flush(&mut packer, &mut pending, &mut rep)?;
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

    /// Write the pack first, then the manifests that depend on it.
    fn flush(&mut self, packer: &mut Packer, pending: &mut Vec<Manifest>, rep: &mut BackupReport) -> Result<()> {
        flush_pack(&self.store, &self.index, packer, rep)?;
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

    fn snapshot_session(
        &mut self,
        root: &Root,
        f: &Found,
        reason: &str,
        packer: &mut Packer,
        rep: &mut BackupReport,
    ) -> Result<Option<Manifest>> {
        let key = session_key(&f.root, &f.id);
        let prev = self.index.latest_snapshot(&f.root, &f.id)?;
        let prev_manifest: Option<Manifest> = match &prev {
            Some(p) => self.index.snapshot_manifest(&p.id)?.and_then(|j| serde_json::from_str(&j).ok()),
            None => None,
        };
        let mut entries = vec![];
        for stat in &f.files {
            let path = root.path.join(&stat.rel);
            let entry = self.read_into_packer(&path, stat, packer, rep)?;
            entries.push(entry);
        }
        // Nothing actually changed (only touched)?
        if let Some(pm) = &prev_manifest {
            let same = pm.files.len() == entries.len()
                && entries.iter().all(|e| pm.files.iter().any(|p| p.stat.rel == e.stat.rel && p.hash == e.hash));
            if same {
                // Only touched: remember the new fingerprint so we don't re-read it every time.
                self.index.set_snapshot_fingerprint(&pm.id, &f.fingerprint())?;
                self.index.set_backed_up(&key, &pm.id, now_ms())?;
                return Ok(None);
            }
        }
        let meta = self.index.session(&key)?.map(|r| r.meta).unwrap_or_default();
        let mut reason = reason.to_string();
        // Was a transcript rewritten rather than appended to (e.g. another tool edited it)?
        if let Some(pm) = &prev_manifest {
            let rewritten = pm.files.iter().filter(|p| p.stat.rel.ends_with(".jsonl")).any(|p| {
                entries.iter().find(|e| e.stat.rel == p.stat.rel).map(|e| {
                    e.stat.size < p.stat.size || (p.stat.size > 0 && !p.chunks.is_empty() && e.chunks.first() != p.chunks.first())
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
            pinned: false,
        };
        Ok(Some(m))
    }

    fn read_into_packer(&self, path: &Path, stat: &FileStat, packer: &mut Packer, rep: &mut BackupReport) -> Result<FileEntry> {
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
                stat: FileStat { rel: stat.rel.clone(), size, mtime: crate::util::mtime_ms(&after) },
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
                    stat: FileStat { rel: stat.rel.clone(), size, mtime: crate::util::mtime_ms(&after) },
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
        let found = self.index.find_sessions(needle.trim())?;
        match found.len() {
            0 => bail!("{}", crate::t!("找不到匹配的会话：{needle}，请检查 ID 或关键词", "No session matches {needle}. Check the ID or search term.")),
            1 => Ok(found.into_iter().next().unwrap()),
            _ => {
                if let Some(exact) = found.iter().find(|r| r.session_id == needle || r.key == needle) {
                    return Ok(exact.clone());
                }
                let list: Vec<String> = found.iter().take(5).map(|r| format!("{} {}", agents::short_id(&r.session_id), r.meta.title)).collect();
                let list = list.join("\n  ");
                bail!("{}", crate::t!("有多个会话匹配 {needle}，请多输几位：\n  {list}", "Multiple sessions match {needle}. Enter a few more characters:\n  {list}"))
            }
        }
    }

    /// The conversation of a session, from disk if it's here, else from its backup.
    pub fn transcript(&self, key: &str, snapshot: Option<&str>) -> Result<(SessionRow, Vec<crate::transcript::Turn>)> {
        let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
        if row.state == State::Local && snapshot.is_none() {
            if let Some(root) = self.root(&row.root) {
                if let Some(found) = self.find_on_disk(&root, &row.session_id) {
                    let rels: Vec<String> = found.files.iter().map(|f| f.rel.clone()).collect();
                    if let Some(p) = agents::primary_file(row.agent, &row.session_id, &rels) {
                        let parsed = crate::transcript::parse_file(row.agent, &root.path.join(&p), crate::transcript::FULL_BUDGET)?;
                        return Ok((row.clone(), parsed.turns));
                    }
                }
            }
        }
        let snap = match snapshot {
            Some(s) => s.to_string(),
            None if !row.snapshot.is_empty() => row.snapshot.clone(),
            None => self.index.latest_snapshot(&row.root, &row.session_id)?.with_context(|| crate::t!("这个会话还没有备份", "This session has no backup yet"))?.id,
        };
        let m = self.manifest(&snap)?;
        let rels: Vec<String> = m.files.iter().map(|f| f.stat.rel.clone()).collect();
        let p = agents::primary_file(row.agent, &row.session_id, &rels).with_context(|| crate::t!("备份里没有对话内容", "The backup has no conversation in it"))?;
        let e = m.files.iter().find(|f| f.stat.rel == p).unwrap();
        let parsed = crate::transcript::parse_reader(m_agent(&m), self.file_reader(e), crate::transcript::FULL_BUDGET);
        Ok((row, parsed.turns))
    }

    // --------------------------------------------------------------- archive

    /// Sessions that could be archived: on this computer, not opened for `idle_ms`.
    pub fn archive_candidates(&self, idle_ms: i64) -> Result<Vec<SessionRow>> {
        let f = Filter { states: vec![State::Local], device: Some(self.cfg.device_id.clone()), idle_ms: Some(idle_ms), ..Default::default() };
        let in_use = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        Ok(self.index.list_sessions(&f)?.0.into_iter().filter(|r| r.mtime < in_use).collect())
    }

    /// 收起 or 移走: back up (if needed), verify, then remove the original files.
    /// Works in batches, so it never needs much free disk space at once.
    pub fn archive(&mut self, keys: &[String], mode: ArchiveMode, dry_run: bool, progress: Progress) -> Result<ArchiveReport> {
        let mut rep = ArchiveReport { mode, dry_run, ..Default::default() };
        if mode == ArchiveMode::Move {
            anyhow::ensure!(
                !self.store.remotes.is_empty(),
                "{}",
                crate::t!("移走前要先添加备份位置（移动硬盘、NAS 或网盘）", "Add a backup location first (drive, NAS, or cloud storage) before moving sessions out")
            );
        }
        // Decide from what's on disk right now, not a stale index.
        self.scan(progress)?;
        let in_use_cutoff = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        let mut ok: Vec<(String, u64)> = vec![];
        // Already put away: only where the compressed copy lives changes.
        let mut shift: Vec<(String, u64)> = vec![];
        for key in keys {
            let Some(row) = self.index.session(key)? else {
                rep.skipped_other.push((key.clone(), crate::t!("找不到", "Not found")));
                continue;
            };
            let mine = row.device == self.cfg.device_id;
            if mine && ((row.state == State::Archived && mode == ArchiveMode::Move) || (row.state == State::Moved && mode == ArchiveMode::Keep)) {
                shift.push((key.clone(), row.size));
            } else if mine && row.state == if mode == ArchiveMode::Keep { State::Archived } else { State::Moved } {
                rep.skipped_other.push((key.clone(), if mode == ArchiveMode::Keep { crate::t!("已经收起了", "Already hibernating") } else { crate::t!("已经移走了", "Already moved out") }));
            } else if row.state != State::Local || !mine {
                rep.skipped_other.push((key.clone(), crate::t!("不在本机", "Not on this computer")));
            } else if row.mtime >= in_use_cutoff {
                rep.skipped_in_use.push(key.clone());
            } else {
                ok.push((key.clone(), row.size));
            }
        }
        if dry_run {
            let raw: u64 = ok.iter().map(|k| k.1).sum();
            let ratio = self.ratio_or_estimate().max(1.0);
            rep.freed = match mode {
                ArchiveMode::Move => raw,
                ArchiveMode::Keep => (raw as f64 * (1.0 - 1.0 / ratio)) as u64,
            };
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
                        if let Some(s) = self.index.latest_snapshot(&row.root, &row.session_id)? {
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
        // Count their tokens while the files (or the copies here) still exist.
        let chosen: Vec<String> = ok.iter().chain(&shift).map(|k| k.0.clone()).collect();
        let counted = self.count_sessions(&chosen).unwrap_or_default();
        if !shift.is_empty() {
            let keys: Vec<String> = shift.into_iter().map(|k| k.0).collect();
            self.shift(&keys, mode, &mut rep, progress)?;
        }
        let before = self.store.local.usage().unwrap_or(0);
        let mut originals = 0u64;
        let total = ok.len();
        let mut done = 0;
        let mut i = 0;
        while i < ok.len() {
            let free = crate::util::free_space(&self.paths.data_dir);
            let budget = free.map(|f| (f / 2).min(BATCH_MAX)).unwrap_or(BATCH_MAX);
            // 收起 keeps a compressed copy here; 移走 needs room while uploading.
            if free.map(|f| f < ok[i].1.min(BATCH_MAX) + (64 << 20)).unwrap_or(false) {
                for (k, _) in &ok[i..] {
                    rep.skipped_other.push((k.clone(), crate::t!("磁盘空间不足，请清理后再试", "Not enough disk space — free up space and retry")));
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
            self.backup(Some(&batch), if mode == ArchiveMode::Keep { "archive" } else { "move" }, progress)?;
            let present = if mode == ArchiveMode::Move {
                let reps = self.sync(progress)?;
                if let Some(r) = reps.iter().find(|r| r.error.is_some()) {
                    let why = crate::t!("{} 同步失败：{}", "Sync to {} failed: {}", r.destination, r.error.clone().unwrap_or_default());
                    for k in batch.iter().chain(ok[i..].iter().map(|k| &k.0)) {
                        rep.skipped_other.push((k.clone(), why.clone()));
                    }
                    break;
                }
                Some(self.remote_pack_sets()?)
            } else {
                None
            };
            let _lock = self.lock()?;
            for key in &batch {
                progress("archive", done, total, key);
                done += 1;
                match self.archive_one(key, mode, present.as_deref()) {
                    Ok(n) => {
                        // Only saves reading it again later; never a reason to stop here.
                        if let (true, Ok(Some(r))) = (counted.contains(key), self.index.session(key)) {
                            let _ = self.index.set_usage_file(&r.root, &usage_mark(&r), 0, 0);
                        }
                        originals += n;
                        rep.archived.push(key.clone());
                    }
                    Err(e) => rep.skipped_other.push((key.clone(), format!("{e:#}"))),
                }
            }
        }
        progress("archive", total, total, "");
        let after = self.store.local.usage().unwrap_or(0);
        rep.freed += originals.saturating_sub(after.saturating_sub(before));
        Ok(rep)
    }

    /// 收起 ↔ 移走 for sessions already put away: move the compressed copy
    /// between this computer and the backup locations. Nothing in the tool's
    /// folder changes.
    fn shift(&mut self, keys: &[String], mode: ArchiveMode, rep: &mut ArchiveReport, progress: Progress) -> Result<()> {
        let before = self.store.local.usage().unwrap_or(0);
        let (from, to) = if mode == ArchiveMode::Move { (State::Archived, State::Moved) } else { (State::Moved, State::Archived) };
        let present = if mode == ArchiveMode::Move {
            let reps = self.sync(progress)?;
            if let Some(r) = reps.iter().find(|r| r.error.is_some()) {
                let why = crate::t!("{} 同步失败：{}", "Sync to {} failed: {}", r.destination, r.error.clone().unwrap_or_default());
                rep.skipped_other.extend(keys.iter().map(|k| (k.clone(), why.clone())));
                return Ok(());
            }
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
                    let snap = self.index.latest_snapshot(&row.root, &row.session_id)?.with_context(|| crate::t!("这个会话没有备份", "This session has no backup"))?;
                    let packs = self.packs_of(&self.manifest(&snap.id)?)?;
                    if mode == ArchiveMode::Move {
                        for set in &present {
                            for p in &packs {
                                anyhow::ensure!(set.contains(&pack_key(p)), "{}", crate::t!("备份位置还没有完整副本，请先完成备份", "Backup copy isn't complete yet — run a backup first"));
                            }
                        }
                    } else {
                        for p in &packs {
                            rep.fetched += self.store.ensure_local(p)?;
                        }
                    }
                    // It may have been woken while this was syncing or fetching.
                    anyhow::ensure!(self.index.change_state(key, from, to)?, "{}", crate::t!("状态刚刚变了，先跳过", "It changed in the meantime; skipped"));
                    Ok(())
                })();
                match r {
                    Ok(()) => rep.archived.push(key.clone()),
                    Err(e) => rep.skipped_other.push((key.clone(), format!("{e:#}"))),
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
            let Some(s) = self.index.latest_snapshot(&row.root, &row.session_id)? else { return Ok(HashSet::new()) };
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

    fn archive_one(&mut self, key: &str, mode: ArchiveMode, present: Option<&[HashSet<String>]>) -> Result<u64> {
        let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
        let root = self.root(&row.root).with_context(|| crate::t!("未知的会话位置", "Unknown session location"))?;
        let found = self.find_on_disk(&root, &row.session_id).with_context(|| crate::t!("原文件已经不在了", "The original files are already gone"))?;
        // Last check right before deleting: still idle, and no open SQLite write-ahead log.
        let in_use_cutoff = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        anyhow::ensure!(found.mtime() < in_use_cutoff, "{}", crate::t!("正在使用中，先跳过", "In use; skipped"));
        anyhow::ensure!(
            !found.files.iter().any(|f| f.rel.ends_with("-wal") && f.size > 0),
            "{}",
            crate::t!("数据库正在使用（存在 -wal 文件），请关闭工具后再试", "Database is still open (-wal file) — close the tool first")
        );
        let snap = self.index.latest_snapshot(&row.root, &row.session_id)?.with_context(|| crate::t!("还没有备份，请先备份再收起", "Not backed up yet — back up before hibernating"))?;
        let m = self.manifest(&snap.id)?;
        let packs = self.packs_of(&m)?;
        match mode {
            // Its compressed copy must live on this computer.
            ArchiveMode::Keep => {
                for p in &packs {
                    self.store.ensure_local(p)?;
                }
            }
            // Every destination must hold every piece before the original goes.
            ArchiveMode::Move => {
                for set in present.unwrap_or(&[]) {
                    for p in &packs {
                        anyhow::ensure!(
                            set.contains(&pack_key(p)),
                            "{}",
                            crate::t!("备份位置还没有完整副本，请先完成备份", "Backup copy isn't complete yet — run a backup first")
                        );
                    }
                }
            }
        }
        // Every file on disk must be in the snapshot, byte for byte, and restorable.
        for stat in &found.files {
            let e = m.files.iter().find(|e| e.stat.rel == stat.rel).with_context(|| crate::t!("备份缺少 {}", "The backup is missing {}", stat.rel))?;
            let disk = hash_file(&root.path.join(&stat.rel))?;
            anyhow::ensure!(disk == e.hash, "{}", crate::t!("{} 和备份不一致", "{} doesn't match the backup", stat.rel));
            // Read the whole file back out of the backup; every chunk and the whole file are checked.
            let n = std::io::copy(&mut self.file_reader(e), &mut std::io::sink()).with_context(|| crate::t!("{} 还原校验失败", "{} failed the restore check", stat.rel))?;
            anyhow::ensure!(n == e.stat.size, "{}", crate::t!("{} 还原校验失败", "{} failed the restore check", stat.rel));
        }
        self.index.set_pinned(&snap.id, true)?;
        let mut pinned = m.clone();
        pinned.pinned = true;
        self.store.write_manifest(&pinned)?;
        let freed = self.remove_originals(&root, &row, &found)?;
        self.index.set_state(key, if mode == ArchiveMode::Keep { State::Archived } else { State::Moved })?;
        Ok(freed)
    }

    /// Delete a session's files from the agent's folder.
    fn remove_originals(&self, root: &Root, row: &SessionRow, found: &Found) -> Result<u64> {
        let mut freed = 0;
        let mut dirs: HashSet<PathBuf> = HashSet::new();
        for stat in &found.files {
            let p = root.path.join(&stat.rel);
            std::fs::remove_file(&p).with_context(|| crate::t!("无法删除 {}", "Couldn't delete {}", p.display()))?;
            freed += stat.size;
            let mut d = p.parent().map(Path::to_path_buf);
            while let Some(dir) = d {
                if dir == root.path || !dir.starts_with(&root.path) {
                    break;
                }
                dirs.insert(dir.clone());
                d = dir.parent().map(Path::to_path_buf);
            }
        }
        // Remove now-empty session folders, deepest first; never the agent's top folders.
        let keep: HashSet<PathBuf> = ["conversations", "brain", "annotations", "sessions", "archived_sessions"]
            .iter()
            .map(|d| root.path.join(d))
            .collect();
        let mut dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| !keep.contains(d)).collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for d in dirs {
            if is_session_dir(root, &d, &row.session_id) {
                let _ = std::fs::remove_dir(&d);
            }
        }
        Ok(freed)
    }

    /// 删除: remove sessions for good — the original files and every backed-up
    /// version. Destinations drop them at the next sync.
    pub fn delete(&mut self, keys: &[String], progress: Progress) -> Result<DeleteReport> {
        let mut rep = DeleteReport::default();
        self.scan(progress)?;
        // What a deleted session used was still used: keep its counts (numbers only).
        let _ = self.count_sessions(keys);
        let me = self.cfg.device_id.clone();
        let in_use_cutoff = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
        let before = self.store.local.usage().unwrap_or(0);
        {
            let _lock = self.lock()?;
            let total = keys.len();
            for (i, key) in keys.iter().enumerate() {
                progress("delete", i, total, key);
                let Some(row) = self.index.session(key)? else {
                    rep.skipped_other.push((key.clone(), crate::t!("找不到", "Not found")));
                    continue;
                };
                if row.device != me {
                    rep.skipped_other.push((key.clone(), crate::t!("原文件在另一台电脑上，请到那台电脑删除", "On another computer — delete it there")));
                    continue;
                }
                if row.state == State::Local {
                    let root = self.root(&row.root).with_context(|| crate::t!("未知的会话位置", "Unknown session location"))?;
                    if let Some(found) = self.find_on_disk(&root, &row.session_id) {
                        if found.mtime() >= in_use_cutoff {
                            rep.skipped_in_use.push(key.clone());
                            continue;
                        }
                        match self.remove_originals(&root, &row, &found) {
                            Ok(n) => rep.freed += n,
                            Err(e) => {
                                rep.skipped_other.push((key.clone(), format!("{e:#}")));
                                continue;
                            }
                        }
                    }
                }
                for s in self.index.snapshots_of(&row.root, &row.session_id)? {
                    if s.device == me {
                        self.store.delete_manifest(&s.device, &s.id)?;
                        self.index.remove_snapshot(&s.id)?;
                    }
                }
                self.index.remove_session(key)?;
                rep.deleted.push(key.clone());
            }
            progress("delete", total, total, "");
        }
        if !rep.deleted.is_empty() {
            // Reclaim the backup space now; sync then removes it from destinations.
            self.prune(false, progress)?;
            if !self.store.remotes.is_empty() {
                let _ = self.sync(progress);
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
                "还有 {moved} 个已移走的会话只存在这里。先把它们放回或删除，再移除。",
                "{moved} moved-out sessions exist only here. Wake or delete them first."
            )
        );
        self.cfg.destinations.retain(|d| d.name != name);
        self.save_config()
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
        self.store.remotes.iter().map(|r| Ok(r.list("packs")?.into_iter().collect())).collect()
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
            self.store.evict(&id)?;
            freed += size;
        }
        Ok(freed)
    }

    /// Packs here that every destination has and no hibernated session needs.
    fn evictable(&self, sets: &[HashSet<String>]) -> Result<Vec<(String, u64)>> {
        let mut need: HashSet<String> = HashSet::new();
        let f = Filter { states: vec![State::Archived], device: Some(self.cfg.device_id.clone()), ..Default::default() };
        for r in self.index.list_sessions(&f)?.0 {
            if let Some(s) = self.index.latest_snapshot(&r.root, &r.session_id)? {
                need.extend(self.packs_of(&self.manifest(&s.id)?)?);
            }
        }
        let sizes: HashMap<String, u64> = self.index.packs()?.into_iter().map(|p| (p.0, p.1)).collect();
        let mut out = vec![];
        for k in self.store.local.list("packs")? {
            let id = k.rsplit('/').next().unwrap_or("").to_string();
            let Some(size) = sizes.get(&id) else { continue };
            if !need.contains(&id) && sets.iter().all(|s| s.contains(&k)) {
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

    pub fn restore(&mut self, key: &str, opts: &RestoreOpts) -> Result<RestoreReport> {
        let _lock = self.lock()?;
        let row = self.index.session(key)?.with_context(|| crate::t!("找不到会话", "Session not found"))?;
        let snap_id = match &opts.snapshot {
            Some(s) => s.clone(),
            None if !row.snapshot.is_empty() => row.snapshot.clone(),
            None => self.index.latest_snapshot(&row.root, &row.session_id)?.with_context(|| crate::t!("这个会话没有备份", "This session has no backup"))?.id,
        };
        let m = self.manifest(&snap_id)?;
        let root = self.root(&m.root).with_context(|| crate::t!("找不到该工具的目录，请先安装并打开一次", "Tool folder not found here. Open the tool once first."))?;
        let agent = m_agent(&m);
        if opts.as_new && agent == AgentKind::Agy {
            bail!(
                "{}",
                crate::t!(
                    "Antigravity 的会话暂不支持另存为新会话。可以先导出 Markdown，或直接放回原会话。",
                    "Antigravity sessions can't be saved as a new session yet. Export as Markdown or wake the original session instead."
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
        let mut project = m.meta.project.clone();
        if let Some((from, to)) = &opts.map {
            if project.starts_with(from.as_str()) {
                project = format!("{}{}", to, &project[from.len()..]);
            }
        }
        if agent == AgentKind::Claude && !project.is_empty() && opts.map.is_none() && !Path::new(&project).exists() {
            return Err(PathGone { project }.into());
        }
        let new_id_c = new_id.clone();
        let mut rep = RestoreReport { key: session_key(&m.root, &new_id), session_id: new_id.clone(), project: project.clone(), dry_run: opts.dry_run, ..Default::default() };
        let sid_old = m.session_id.clone();
        let rewrite = move |line: &str, as_new: bool, map: &Option<(String, String)>| -> String {
            let mut s = line.to_string();
            if as_new {
                s = s.replace(&sid_old, &new_id_c);
            }
            if let Some((from, to)) = map {
                // Paths sit inside JSON strings, so match their escaped form (Windows backslashes).
                s = s.replace(&format!("\"cwd\":\"{}", json_inner(from)), &format!("\"cwd\":\"{}", json_inner(to)));
            }
            s
        };
        let as_new = opts.as_new;
        let map = opts.map.clone();
        let f = |line: &str| rewrite(line, as_new, &map);
        // Produce one restored file into any writer (streamed, verified).
        let produce = |eng: &Engine, e: &FileEntry, transform: bool, w: &mut dyn std::io::Write| -> Result<()> {
            if transform {
                transform_stream(eng.file_reader(e), w, &f)
            } else {
                std::io::copy(&mut eng.file_reader(e), w).map_err(|err| anyhow::anyhow!("{err}"))?;
                Ok(())
            }
        };
        let mut writes: Vec<(PathBuf, &FileEntry, bool)> = vec![];
        for e in &m.files {
            let mut rel = e.stat.rel.clone();
            if opts.as_new {
                rel = rel.replace(&m.session_id, &new_id);
            }
            if agent == AgentKind::Claude && opts.map.is_some() {
                // First path component is the project folder name.
                if let Some(pos) = rel.find('/') {
                    rel = format!("{}{}", agents::claude::project_dir_name(&project), &rel[pos..]);
                }
            }
            let text_like = rel.ends_with(".jsonl") || rel.ends_with(".json") || rel.ends_with(".jsonl.zst");
            let transform = text_like && (opts.as_new || opts.map.is_some());
            let target = root.path.join(&rel);
            if target.exists() {
                let want = if transform {
                    let mut h = blake3::Hasher::new();
                    produce(self, e, true, &mut h)?;
                    h.finalize().to_hex().to_string()
                } else {
                    e.hash.clone()
                };
                if hash_file(&target)? == want {
                    rep.skipped_same += 1;
                    continue;
                }
                if !opts.force {
                    bail!(
                        "{}",
                        crate::t!(
                            "本机已有这个会话的另一个版本（{}）。可以另存为新会话，或加 --force 覆盖（覆盖前会自动备份）。",
                            "A different version of this session already exists locally ({}). Save as a new session, or pass --force to replace it (backed up first).",
                            rel
                        )
                    );
                }
            }
            rep.bytes += e.stat.size;
            writes.push((target, e, transform));
        }
        rep.files = writes.len();
        rep.resume = agents::resume_command(agent, &new_id, &project);
        if opts.dry_run {
            return Ok(rep);
        }
        if opts.force && writes.iter().any(|(t, _, _)| t.exists()) {
            drop(_lock);
            self.backup(Some(&[key.to_string()]), "before-restore", &no_progress)?;
        }
        for (target, e, transform) in &writes {
            let tmp = tmp_path(target);
            if let Some(p) = target.parent() {
                std::fs::create_dir_all(p)?;
            }
            let res = (|| -> Result<()> {
                let mut file = std::fs::File::create(&tmp)?;
                produce(self, e, *transform, &mut file)?;
                file.sync_all()?;
                // Keep the session's own time: tools (and hibernut) sort and
                // age sessions by it, so a woken session must not look new.
                if e.stat.mtime > 0 {
                    let t = std::time::UNIX_EPOCH + std::time::Duration::from_millis(e.stat.mtime as u64);
                    let _ = file.set_modified(t);
                }
                Ok(())
            })();
            if let Err(err) = res {
                let _ = std::fs::remove_file(&tmp);
                return Err(err.context(crate::t!("写入失败：{}", "Couldn't write {}", target.display())));
            }
            std::fs::rename(&tmp, target).with_context(|| crate::t!("写入失败：{}", "Couldn't write {}", target.display()))?;
            set_mode(target, e.mode);
        }
        // Refresh this session's row.
        if let Some(found) = self.find_on_disk(&root, &new_id) {
            let (meta, text) = agents::describe(&root, &found);
            let k = session_key(&root.label, &new_id);
            let dev = self.cfg.device_id.clone();
            self.index.upsert_local(&root.label, agent, &new_id, &dev, Some(&meta), found.size(), found.mtime(), found.files.len() as u32, &found.fingerprint())?;
            self.index.set_text(&k, &meta.title, &text)?;
            if !opts.as_new {
                self.index.set_backed_up(&k, &m.id, m.created)?;
            }
        }
        Ok(rep)
    }

    // ------------------------------------------------------------------ sync

    /// Push new objects to every destination and pull other devices' backups.
    pub fn sync(&mut self, progress: Progress) -> Result<Vec<SyncReport>> {
        let mut out = vec![];
        for i in 0..self.store.remotes.len() {
            let name = self.store.remotes[i].label();
            let r = self.sync_one(i, progress);
            let rep = match r {
                Ok(rep) => {
                    self.index.kv_set(&format!("sync:{name}"), &now_ms().to_string())?;
                    self.index.kv_set(&format!("sync-error:{name}"), "")?;
                    rep
                }
                Err(e) => {
                    self.index.kv_set(&format!("sync-error:{name}"), &format!("{e:#}"))?;
                    SyncReport { destination: name, error: Some(format!("{e:#}")), ..Default::default() }
                }
            };
            out.push(rep);
        }
        // Everything is safely in every destination: this computer can let go.
        if !out.is_empty() && out.iter().all(|r| r.error.is_none()) {
            self.offload_local()?;
        }
        Ok(out)
    }

    fn sync_one(&mut self, i: usize, progress: Progress) -> Result<SyncReport> {
        let remote = &self.store.remotes[i];
        let mut rep = SyncReport { destination: remote.label(), ..Default::default() };
        progress("sync", 0, 1, &rep.destination);
        // Same key on both sides?
        self.store.check_remote(remote.as_ref())?;
        let place = place_of(remote.as_ref())?;
        let remote_keys: HashSet<String> = ["packs", "index", "snapshots", "devices"]
            .iter()
            .map(|p| remote.list(p))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        let local_keys: HashSet<String> = ["packs", "index", "snapshots", "devices"]
            .iter()
            .map(|p| self.store.local.list(p))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        let me = self.cfg.device_id.clone();
        let mine = |k: &str| -> bool {
            k == format!("devices/{me}")
                || k.starts_with(&format!("snapshots/{me}/"))
                || k.rsplit('/').next().map(|n| n.starts_with(&format!("{me}-"))).unwrap_or(false)
        };
        // Upload what's missing (manifests last, so they never point at missing packs).
        let mut uploads: Vec<&String> = local_keys.iter().filter(|k| !remote_keys.contains(*k)).collect();
        uploads.sort_by_key(|k| (k.starts_with("snapshots/"), k.starts_with("index/"), (*k).clone()));
        let total = uploads.len();
        for (n, k) in uploads.iter().enumerate() {
            progress("upload", n, total, k);
            let data = self.store.local.get(k)?;
            rep.uploaded_bytes += data.len() as u64;
            remote.put(k, &data)?;
            rep.uploaded += 1;
        }
        // Packs that live only in other destinations (offloaded earlier): copy
        // them here too, so every destination holds a complete backup.
        for (id, _, _, dev) in self.index.packs()? {
            let k = pack_key(&id);
            if dev != me || remote_keys.contains(&k) || local_keys.contains(&k) {
                continue;
            }
            progress("upload", 0, 0, &k);
            let data = self.store.fetch_raw(&k)?;
            rep.uploaded_bytes += data.len() as u64;
            remote.put(&k, &data)?;
            rep.uploaded += 1;
        }
        // Remove what this device deleted (prune, 删除), never other devices' data.
        // A pack may be stored only there, but its list of chunks (index/<id>)
        // is kept here until the pack is deleted. If neither that nor index.db
        // knows it, it was deleted. index.db alone isn't enough: it may have
        // been lost, or a backup may not have written to it yet. Ask again each
        // time, since another process may be deleting right now.
        // On the first sync with a destination nothing counts as deleted: this
        // computer may have lost its data, and all it has may be there.
        // The place counts, not its name: an unplugged drive's empty folder, or
        // another folder added under the same name, is a different one.
        let place_key = format!("synced:{}", rep.destination);
        let synced = match self.index.kv_get(&place_key)? {
            Some(p) => p == place,
            // Up to 0.1.4 only the time was noted. After losing its data this
            // computer has a new hibernut.json, so that note proves nothing.
            None => self.index.kv_get(&format!("sync:{}", rep.destination))?.is_some() && place == place_of(self.store.local.as_ref())?,
        };
        let used = |k: &str| -> Result<bool> {
            let id = k.rsplit('/').next().unwrap_or("");
            Ok(if k.starts_with("snapshots/") {
                self.index.has_snapshot(id)? || self.store.local.exists(k)?
            } else {
                // The pack itself, if a backup was killed before writing the list.
                self.index.has_pack(id)? || self.store.local.exists(&format!("index/{id}"))? || self.store.local.exists(k)?
            })
        };
        let deleted_here = |k: &str| -> Result<bool> { Ok(synced && mine(k) && !k.starts_with("devices/") && !used(k)?) };
        let mut removed: HashSet<String> = HashSet::new();
        for k in &remote_keys {
            if deleted_here(k)? {
                remote.delete(k)?;
                removed.insert(k.clone());
                rep.deleted += 1;
            }
        }
        // Everything below reads what's left there.
        let remote_keys: HashSet<String> = remote_keys.into_iter().filter(|k| !removed.contains(k)).collect();
        // Pull: pack indexes, manifests and devices we don't know yet.
        let known_packs: HashSet<String> = self.index.packs()?.into_iter().map(|p| p.0).collect();
        let mut new_index: Vec<&String> = remote_keys.iter().filter(|k| k.starts_with("index/")).collect();
        new_index.retain(|k| !known_packs.contains(k.trim_start_matches("index/")));
        for k in new_index {
            let id = k.trim_start_matches("index/").to_string();
            let data = self.store.keys().decrypt(&remote.get(k)?)?;
            let idx: serde_json::Value = serde_json::from_slice(&data)?;
            let entries: Vec<(String, u64, u64)> = serde_json::from_value(idx["chunks"].clone())?;
            let raw = idx["raw"].as_u64().unwrap_or(0);
            let dev = id.split('-').next().unwrap_or("").to_string();
            // Without its pack (a deletion was cut short) it would only promise
            // chunks that don't exist.
            if deleted_here(k)? || self.index.has_pack(&id)? || !remote_keys.contains(&pack_key(&id)) {
                continue;
            }
            self.index.add_pack(&id, 0, raw, &dev, &entries)?;
            rep.imported_packs += 1;
        }
        let remote_snaps: Vec<&String> = remote_keys.iter().filter(|k| k.starts_with("snapshots/")).collect();
        let total = remote_snaps.len();
        for (n, k) in remote_snaps.iter().enumerate() {
            let id = k.rsplit('/').next().unwrap_or("");
            if self.index.has_snapshot(id)? {
                continue;
            }
            progress("download", n, total, k);
            let m: Manifest = serde_json::from_slice(&self.store.keys().decrypt(&remote.get(k)?)?)?;
            if deleted_here(k)? {
                continue;
            }
            self.import_manifest(&m)?;
            rep.imported_snapshots += 1;
        }
        // Other devices' snapshots that were pruned remotely.
        let remote_ids: HashSet<&str> = remote_snaps.iter().filter_map(|k| k.rsplit('/').next()).collect();
        for s in self.index.all_snapshots()? {
            if s.device != me && !remote_ids.contains(s.id.as_str()) {
                self.index.remove_snapshot(&s.id)?;
            }
        }
        for k in remote_keys.iter().filter(|k| k.starts_with("devices/")) {
            if let Ok(plain) = self.store.keys().decrypt(&remote.get(k)?) {
                if let Ok(d) = serde_json::from_slice::<DeviceInfo>(&plain) {
                    self.index.upsert_device(&d.id, &d.name, &d.os, d.updated)?;
                }
            }
        }
        // Unless the drive was plugged in, or out, halfway.
        if place_of(remote.as_ref())? == place {
            self.index.kv_set(&place_key, &place)?;
        }
        progress("sync", 1, 1, &rep.destination);
        Ok(rep)
    }

    /// Record a manifest from elsewhere (another device, or this device before a reinstall).
    pub fn import_manifest(&self, m: &Manifest) -> Result<()> {
        let json = serde_json::to_string(m)?;
        // One step, so a session woken meanwhile isn't called gone.
        let tx = self.index.begin()?;
        self.index.add_snapshot(&snapshot_row(m), &json)?;
        let key = session_key(&m.root, &m.session_id);
        let existing = self.index.session(&key)?;
        let newer = existing.as_ref().map(|e| e.backed_up <= m.created).unwrap_or(true);
        if let Some(e) = &existing {
            if e.state == State::Local {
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
    pub fn reindex(&mut self, progress: Progress) -> Result<usize> {
        let ids: Vec<String> = self.store.local.list("index")?;
        for k in &ids {
            let id = k.trim_start_matches("index/");
            if self.index.has_pack(id)? {
                continue;
            }
            let (raw, entries) = self.store.read_pack_index(id)?;
            let dev = id.split('-').next().unwrap_or("");
            self.index.add_pack(id, 0, raw, dev, &entries)?;
        }
        let snaps = self.store.local.list("snapshots")?;
        let total = snaps.len();
        for (i, k) in snaps.iter().enumerate() {
            progress("reindex", i, total, k);
            let m: Manifest = serde_json::from_slice(&self.store.get_object(k)?)?;
            self.import_manifest(&m)?;
        }
        self.scan(progress)?;
        Ok(total)
    }

    // ----------------------------------------------------------------- prune

    /// Thin out old versions per the retention policy, then reclaim space.
    pub fn prune(&mut self, dry_run: bool, progress: Progress) -> Result<PruneReport> {
        let _lock = self.lock()?;
        // A backup just before may have left this on. Rewritten packs stay here
        // first: hibernated sessions may need them (see `offload_local`).
        self.store.offload.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut rep = PruneReport { dry_run, ..Default::default() };
        let me = self.cfg.device_id.clone();
        let mut by_session: HashMap<(String, String), Vec<SnapshotRow>> = HashMap::new();
        for s in self.index.all_snapshots()? {
            if s.device == me {
                by_session.entry((s.root.clone(), s.session_id.clone())).or_default().push(s);
            }
        }
        let protected: HashSet<String> = {
            let (rows, _) = self.index.list_sessions(&Filter::default())?;
            rows.into_iter().filter(|r| r.state != State::Local).map(|r| r.snapshot).collect()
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
        if !dry_run {
            for s in &doomed {
                self.store.delete_manifest(&s.device, &s.id)?;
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
        let mut packer = Packer::new(&me);
        let mut retired: Vec<String> = vec![];
        for (n, (id, bytes, raw, _)) in packs.iter().enumerate() {
            progress("prune", n, total, id);
            let chunks = self.index.chunks_in_pack(id)?;
            let live_bytes: u64 = chunks.iter().filter(|c| live.contains(&c.0)).map(|c| c.2).sum();
            if live_bytes == 0 {
                rep.packs_removed += 1;
                rep.bytes_freed += bytes;
                if !dry_run {
                    self.store.delete_pack(id)?;
                    self.index.remove_pack(id)?;
                }
            } else if (live_bytes as f64) < 0.3 * (*raw as f64) && *raw > 1_000_000 {
                rep.packs_rewritten += 1;
                if !dry_run {
                    let data = self.store.read_pack(id)?;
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
            }
        }
        if !dry_run {
            self.repack_flush(&mut packer, &mut retired, &mut rep)?;
        }
        Ok(rep)
    }

    fn repack_flush(&mut self, packer: &mut Packer, retired: &mut Vec<String>, rep: &mut PruneReport) -> Result<()> {
        if let Some(p) = packer.flush(&self.store)? {
            // Move chunk rows to the new pack, then drop the old packs.
            for old in retired.iter() {
                let (bytes, _) = self.index.packs()?.into_iter().find(|x| &x.0 == old).map(|x| (x.1, x.2)).unwrap_or((0, 0));
                rep.bytes_freed += bytes;
                self.index.remove_pack(old)?;
            }
            self.index.add_pack(&p.id, p.stored, p.raw, &self.cfg.device_id, &p.entries)?;
            rep.bytes_freed = rep.bytes_freed.saturating_sub(p.stored);
            for old in retired.drain(..) {
                self.store.delete_pack(&old)?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- verify

    pub fn verify(&self, deep: bool, progress: Progress) -> Result<VerifyReport> {
        let mut rep = VerifyReport::default();
        let snaps = self.index.all_snapshots()?;
        rep.snapshots = snaps.len();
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
                            rep.problems.push(crate::t!("{} / {} 缺少数据块", "{} / {} is missing data chunks", agents::short_id(&s.session_id), f.stat.rel));
                        }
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
        Ok(rep)
    }

    // -------------------------------------------------------------- overview

    pub fn overview(&self) -> Result<Overview> {
        let rows = self.index.session_stats()?;
        let (stored, stored_raw) = self.index.store_totals()?;
        let days = self.cfg.old_after_days.max(1);
        let cutoff = now_ms() - days as i64 * 86_400_000;
        let in_use = now_ms() - self.cfg.in_use_minutes as i64 * 60_000;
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
            ..Default::default()
        };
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
                    if r.mtime < cutoff && r.mtime < in_use {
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

    // ------------------------------------------------------------------ misc

    /// Serialize mutating work across processes (CLI, daemon, desktop app).
    pub fn lock(&self) -> Result<FileLock> {
        FileLock::acquire(&self.paths.lock_file())
    }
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

/// Is `dir` a folder that belongs only to this session (safe to remove if empty)?
fn is_session_dir(root: &Root, dir: &Path, id: &str) -> bool {
    let Ok(rel) = dir.strip_prefix(&root.path) else { return false };
    rel.components().any(|c| c.as_os_str().to_string_lossy().contains(id))
}

/// Write the packer's buffered chunks out as one pack and record it.
/// Tells one store from another: when each was set up is in its hibernut.json.
fn place_of(store: &dyn crate::backend::Backend) -> Result<String> {
    Ok(blake3::hash(&store.get("hibernut.json")?).to_hex().to_string())
}

fn flush_pack(store: &Store, index: &Index, packer: &mut Packer, rep: &mut BackupReport) -> Result<()> {
    if let Some(p) = packer.flush(store)? {
        index.add_pack(&p.id, p.stored, p.raw, &packer.device, &p.entries)?;
        rep.stored_bytes += p.stored;
    }
    Ok(())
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
                .ok_or_else(|| err(crate::t!("备份缺少数据块 {}，请检查备份位置", "Missing chunk {} — check your backup location", &h[..12])))?;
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

/// A string as it appears between the quotes of a JSON string.
fn json_inner(s: &str) -> String {
    let j = serde_json::to_string(s).unwrap_or_default();
    j[1..j.len() - 1].to_string()
}

fn tmp_path(target: &Path) -> PathBuf {
    let name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    target.with_file_name(format!(".{name}.hibernut-tmp-{}", std::process::id()))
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

/// A simple cross-process lock file holding our pid.
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    pub fn acquire(path: &Path) -> Result<FileLock> {
        Self::acquire_within(path, 600)
    }

    /// Try every half second, `tries` times.
    pub fn acquire_within(path: &Path, tries: u32) -> Result<FileLock> {
        for n in 0..tries {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut f) => {
                    use std::io::Write;
                    let _ = write!(f, "{}", std::process::id());
                    return Ok(FileLock { path: path.to_path_buf() });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if lock_owner(path) == Some(std::process::id()) {
                        // Re-entrant use within this process: share it.
                        return Ok(FileLock { path: PathBuf::new() });
                    }
                    if left_behind(path) && Self::clear(path)? {
                        continue;
                    }
                }
                // Windows says this for a moment while the file is being deleted.
                Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && n < 10 => {}
                Err(e) => return Err(e).with_context(|| crate::t!("写入失败：{}", "Couldn't write {}", path.display())),
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        bail!("{}", crate::t!("另一个 hibernut 进程正在运行，请稍后再试", "Another hibernut process is running. Try again in a moment."))
    }

    /// Remove a lock whose process is gone. One process at a time: a second
    /// one would remove the new lock of the first.
    fn clear(path: &Path) -> Result<bool> {
        let guard = std::fs::File::create(path.with_extension("lock-takeover"))?;
        guard.lock()?;
        let stale = left_behind(path);
        if stale {
            let _ = std::fs::remove_file(path);
        }
        Ok(stale)
    }
}

fn lock_owner(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn left_behind(path: &Path) -> bool {
    match lock_owner(path) {
        Some(p) => !pid_alive(p),
        // Just created, its owner is about to write its pid; unless it never
        // got to.
        None => std::fs::metadata(path)
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().map_or(true, |d| d.as_secs() >= 10))
            .unwrap_or(false),
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Bytes under a folder (0 if it doesn't exist).
fn dir_size(p: &Path) -> u64 {
    walkdir::WalkDir::new(p).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}
