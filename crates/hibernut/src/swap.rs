//! Putting a session's files in place, or taking them away, as one step.
//!
//! A session can be many files, and hibernut can be stopped at any moment. So
//! the slow part (reading a backup) goes to files with other names first, then
//! everything is renamed. What is under way is noted in the index, and
//! `recover` completes or undoes it later. That needs no backup location, only
//! what's on this disk.
//!
//! An SQLite database and its log are worth nothing without each other, or
//! worse, with another's. So whenever a tool looks, it finds a database with
//! the log that belongs to it, or none: a second name for the log first, then
//! the database away, the logs changed, and the new database at last.

use crate::agents::{is_link, ASIDE};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// File size, modification time, and a `blake3` digest. The time is in ns, but
/// in ms without a digest: for a file that can't be opened right now.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Stamp(pub u64, pub i64, pub Option<u64>);

impl Stamp {
    pub fn stale(size: u64) -> Stamp {
        Stamp(size, i64::MIN, Some(0))
    }

    pub fn mtime_ms(self) -> i64 {
        match self.2 {
            Some(_) => self.1.div_euclid(1_000_000),
            None => self.1,
        }
    }
}

impl PartialEq for Stamp {
    fn eq(&self, other: &Self) -> bool {
        if self.0 != other.0 {
            return false;
        }
        match (self.2, other.2) {
            (Some(d1), Some(d2)) => self.1 == other.1 && d1 == d2,
            _ => self.mtime_ms() == other.mtime_ms(),
        }
    }
}

impl Eq for Stamp {}

fn mtime_ns(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
                .or_else(|| {
                    std::time::UNIX_EPOCH
                        .duration_since(t)
                        .ok()
                        .map(|d| -(d.as_nanos().min(i64::MAX as u128) as i64))
                })
        })
        .unwrap_or(0)
}

fn file_digest(f: &mut std::fs::File, len: u64) -> std::io::Result<u64> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&len.to_le_bytes());
    if len == 0 {
        let out = hasher.finalize();
        return Ok(u64::from_le_bytes(out.as_bytes()[..8].try_into().unwrap()));
    }
    const FULL_LIMIT: u64 = 16 << 20;
    let mut buf = [0u8; 64 * 1024];
    if len <= FULL_LIMIT {
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    } else {
        const WIN: u64 = 64 * 1024;
        for off in [0, (len / 2).saturating_sub(WIN / 2), len.saturating_sub(WIN)] {
            f.seek(SeekFrom::Start(off))?;
            let mut rem = (WIN as usize).min((len - off) as usize);
            while rem > 0 {
                let n = f.read(&mut buf[..rem])?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                rem -= n;
            }
        }
    }
    let out = hasher.finalize();
    Ok(u64::from_le_bytes(out.as_bytes()[..8].try_into().unwrap()))
}

/// Whether there is something with this name, also a link to nothing.
fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Content-and-metadata stamp invariant under `rename` / `hard_link` (never depends on path name).
/// Of a link, not of what it leads to: only the link is moved, and that may
/// lead nowhere while the rest is.
pub fn size_and_time(p: &Path) -> Option<Stamp> {
    if is_link(p) {
        let to = std::fs::read_link(p).ok()?;
        let to = to.as_os_str().as_encoded_bytes();
        let digest = blake3::hash(to).as_bytes()[..8].try_into().unwrap();
        return Some(Stamp(to.len() as u64, 0, Some(u64::from_le_bytes(digest))));
    }
    match std::fs::File::open(p) {
        Ok(mut f) => {
            let m = f.metadata().ok()?;
            if !m.is_file() {
                return None;
            }
            let len = m.len();
            let ns = mtime_ns(&m);
            let digest = file_digest(&mut f, len).ok()?;
            Some(Stamp(len, ns, Some(digest)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            let m = std::fs::metadata(p).ok()?;
            m.is_file().then(|| Stamp(m.len(), crate::util::mtime_ms(&m), None))
        }
    }
}

pub fn stamp_matches_stat(st: Stamp, size: u64, mtime_ms: i64) -> bool {
    st.0 == size && st.mtime_ms() == mtime_ms
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// New files are being written, under other names.
    Writing,
    /// Files are being renamed.
    Renaming,
    /// All in place; only what was set aside is left to remove.
    Done,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Step {
    pub path: PathBuf,
    /// What goes there, if anything.
    pub new: Option<PathBuf>,
    /// Where to put what is there now, if anything.
    pub old: Option<PathBuf>,
    /// Size, nanosecond mtime, and content digest of what is there now. If they change, someone is using it.
    pub was: Option<Stamp>,
    /// Size, nanosecond mtime, and content digest of `new`, once it's written.
    #[serde(default)]
    pub put: Option<Stamp>,
    /// What was set aside goes here in the end, rather than away.
    #[serde(default)]
    pub keep: Option<PathBuf>,
}

impl Step {
    fn aside(&self) -> bool {
        self.old.as_ref().is_some_and(|old| there(old)) && !self.two_names()
    }

    /// What is there has its second name already, and still the first.
    fn two_names(&self) -> bool {
        self.old.as_ref().is_some_and(|old| same_file::is_same_file(old, &self.path).unwrap_or(false))
    }

    fn placed(&self) -> bool {
        self.put.is_some() && self.new.as_ref().is_some_and(|new| !there(new))
    }

    /// Where new databases go that a tool made in this one's place. The same
    /// names each time, to go on where hibernut was stopped.
    fn names_beside(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let place = self.old.as_ref().unwrap_or(&self.path).to_string_lossy();
        (0..u32::MAX).map(move |n| {
            let hash = blake3::hash(format!("{place}{n}").as_bytes());
            let mut id = [0; 16];
            id.copy_from_slice(&hash.as_bytes()[..16]);
            beside_as(&self.path, uuid::Builder::from_random_bytes(id).into_uuid())
        })
    }

    fn free_beside(&self) -> PathBuf {
        self.names_beside().find(|p| !there(p)).unwrap_or_else(|| beside(&self.path))
    }

    fn last_beside(&self) -> Option<PathBuf> {
        self.names_beside().take_while(|p| there(p)).last()
    }

    /// SQLite takes an empty log for none, and uses it for a new database.
    fn is_empty_log(&self) -> bool {
        self.path.to_str().is_some_and(|p| p.ends_with(".db-wal")) && self.was.is_some_and(|st| st.0 == 0)
    }

    /// The index of a log, which SQLite makes again.
    fn is_shm(&self) -> bool {
        self.path.to_str().is_some_and(|p| p.ends_with(".db-shm"))
    }

    /// Whether what was there, now at `at`, isn't as it was: someone is using
    /// it. SQLite writes the index of a log through memory, and the system sets
    /// the file's time when it gets to that, maybe long after. So for an index
    /// the time says nothing; the content does, and whether a process has it.
    fn changed(&self, at: &Path) -> bool {
        let now = size_and_time(at);
        match (now, self.was) {
            (Some(Stamp(size, _, Some(digest))), Some(Stamp(was_size, _, Some(was_digest)))) if self.is_shm() => (size, digest) != (was_size, was_digest) || is_held(at),
            _ => now != self.was,
        }
    }

    fn failed(&self, e: std::io::Error) -> anyhow::Error {
        anyhow::Error::new(e).context(if self.new.is_some() {
            crate::t!("写入失败：{}", "Couldn't write {}", self.path.display())
        } else {
            crate::t!("无法删除 {}", "Couldn't delete {}", self.path.display())
        })
    }
}

/// Where hibernut can be stopped.
fn mv(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    tests::about_to();
    std::fs::rename(from, to)
}

fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    tests::about_to();
    std::fs::hard_link(from, to)
}

fn rm(path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    tests::about_to();
    crate::agents::remove_file(path)
}

/// Windows doesn't let go of a file that a tool has open, nor of any other name
/// it has. Better to know before the first change.
#[cfg(windows)]
fn can_move(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    std::fs::OpenOptions::new().access_mode(DELETE).share_mode(7).open(path).is_ok()
}

/// Whether another process has a database open.
fn is_open(db: &Path) -> bool {
    is_held(&with_end(db, "-shm"))
}

/// SQLite holds a lock in the index of a database that is open ("deadman
/// switch"), which goes with the process.
#[cfg(unix)]
fn is_held(shm: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(f) = std::fs::File::open(shm) else { return false };
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    lock.l_start = 128;
    lock.l_len = 1;
    // Only asks. Where there are no locks, nobody is known to have it open.
    let asked = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETLK, &mut lock) } == 0;
    asked && lock.l_type != libc::F_UNLCK as libc::c_short
}

/// `can_move` tells.
#[cfg(not(unix))]
fn is_held(_: &Path) -> bool {
    false
}

#[cfg(not(windows))]
fn can_move(path: &Path) -> bool {
    #[cfg(test)]
    return !tests::HELD.with_borrow(|h| h.iter().any(|f| same_file::is_same_file(f, path).unwrap_or(false)));
    #[cfg(not(test))]
    return there(path);
}

fn in_use() -> std::io::Error {
    crate::archive::in_use_error()
}

fn with_end(db: &Path, end: &str) -> PathBuf {
    PathBuf::from(format!("{}{end}", db.display()))
}

/// The SQLite database a file belongs to: itself, or the one it's the log of.
fn database(path: &Path) -> Option<PathBuf> {
    let p = path.to_str()?;
    let p = p.strip_suffix("-wal").or(p.strip_suffix("-shm")).unwrap_or(p);
    p.ends_with(".db").then(|| p.into())
}

fn written(p: &Path) -> bool {
    size_and_time(p).is_some_and(|st| st.0 > 0)
}

/// Another name for a file in the same folder, which its tool finds too: with
/// a new session id if the name ends in one.
pub fn beside(path: &Path) -> PathBuf {
    beside_as(path, uuid::Uuid::new_v4())
}

fn beside_as(path: &Path, id: uuid::Uuid) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let start = match stem.char_indices().rev().nth(35) {
        Some((i, _)) if uuid::Uuid::parse_str(&stem[i..]).is_ok() => stem[..i].to_string(),
        _ => format!("{stem}-"),
    };
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    path.with_file_name(format!("{start}{id}{ext}"))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Swap {
    pub stage: Stage,
    pub steps: Vec<Step>,
}

impl Swap {
    /// `files`: each place, whether something goes there, and the stamp of
    /// what is there.
    pub fn new(files: impl IntoIterator<Item = (PathBuf, bool, Option<Stamp>)>) -> Swap {
        let id = &uuid::Uuid::new_v4().simple().to_string()[..12];
        let steps = files
            .into_iter()
            .enumerate()
            .map(|(n, (path, comes, was))| Step {
                new: comes.then(|| path.with_file_name(format!("{ASIDE}{id}-{n}-new"))),
                old: was.map(|_| path.with_file_name(format!("{ASIDE}{id}-{n}-old"))),
                path,
                was,
                put: None,
                keep: None,
            })
            .collect();
        Swap { stage: Stage::Writing, steps }
    }

    /// The new files are written: from here on it's only renaming.
    pub fn ready(&mut self) {
        self.stage = Stage::Renaming;
        for s in &mut self.steps {
            s.put = s.new.as_deref().and_then(size_and_time);
        }
    }

    /// Whether a database has a log that wasn't there when it was looked at. An
    /// empty one too: a tool that has only opened it writes there later.
    fn new_log(&self, db: &Path) -> bool {
        let log = with_end(db, "-wal");
        db.extension().is_some_and(|e| e == "db") && there(&log) && self.steps.iter().all(|s| s.path != log)
    }

    /// The databases that are changed here, or only their logs.
    fn databases(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = vec![];
        for db in self.steps.iter().filter_map(|s| database(&s.path)) {
            if !out.contains(&db) {
                out.push(db);
            }
        }
        out
    }

    /// The step of a database itself, and those of its logs, the index first:
    /// it goes right after the database, and an empty log after that. Another
    /// process that starts in between uses them for a new database. That does
    /// no harm unless the first one is running too; see `is_open`.
    fn steps_of(&self, db: &Path) -> (Option<&Step>, Vec<&Step>) {
        let of = self.steps.iter().filter(|s| database(&s.path).as_deref() == Some(db));
        let (it, mut logs): (Vec<_>, Vec<_>) = of.partition(|s| s.path == db);
        logs.sort_by_key(|l| !l.is_shm());
        (it.first().copied(), logs)
    }

    fn others(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|s| database(&s.path).is_none())
    }

    /// Whether the tool has written to a database since hibernut was stopped.
    fn went_on(&self, db: &Path) -> bool {
        self.new_log(db)
            || self.steps.iter().filter(|s| s.path == db || s.path == with_end(db, "-wal")).any(|s| {
                let now = size_and_time(&s.path);
                if s.placed() {
                    now.is_some() && now != s.put
                } else if s.aside() || s.was.is_none() {
                    written(&s.path) || (now.is_some() && s.path == db)
                } else {
                    now != s.was
                }
            })
    }

    /// Set aside what is there. `strict`: only if nobody uses it.
    fn take(&self, s: &Step, strict: bool) -> std::io::Result<()> {
        let Some(old) = &s.old else { return Ok(()) };
        if s.two_names() {
            rm(&s.path)?;
        } else if strict || there(&s.path) {
            mv(&s.path, old)?;
        }
        if strict && (s.changed(old) || self.new_log(&s.path)) {
            return Err(in_use());
        }
        Ok(())
    }

    /// Change a database and its logs. See above for the order.
    fn swap_database(&self, db: &Path, strict: bool) -> Result<()> {
        let (it, logs) = self.steps_of(db);
        if strict && is_open(db) {
            return Err(crate::archive::why(crate::archive::IN_USE, crate::archive::open_text()));
        }
        for s in it.iter().chain(&logs).filter(|s| there(&s.path)) {
            if !can_move(&s.path) {
                return Err(s.failed(in_use()));
            }
        }
        for l in &logs {
            if let Some(old) = l.old.as_ref().filter(|old| !l.is_shm() && !l.is_empty_log() && !there(old) && there(&l.path)) {
                // Where files can't have two names, it's moved a moment later. A
                // tool that starts right then may remove it; it's in the backup.
                let _ = link(&l.path, old);
            }
        }
        if let Some(s) = it.filter(|s| !s.aside()) {
            self.take(s, strict).map_err(|e| s.failed(e))?;
        }
        for l in logs.iter().filter(|l| !l.placed()) {
            self.swap_log(l, strict).map_err(|e| l.failed(e))?;
        }
        if let Some((s, new)) = it.and_then(|s| Some((s, s.new.as_ref().filter(|_| !s.placed())?))) {
            // Someone else's; it isn't in a backup.
            let put = if there(&s.path) { Err(std::io::ErrorKind::AlreadyExists.into()) } else { mv(new, &s.path) };
            put.map_err(|e| s.failed(e))?;
        }
        Ok(())
    }

    fn swap_log(&self, l: &Step, strict: bool) -> std::io::Result<()> {
        let Some(new) = &l.new else {
            return if l.aside() { Ok(()) } else { self.take(l, strict) };
        };
        // The new one takes the place of the old one, which has its second
        // name, at once.
        if !l.two_names() {
            if l.old.is_some() && !l.aside() {
                self.take(l, strict)?;
            } else if written(&l.path) && !l.is_shm() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
        }
        mv(new, &l.path)?;
        if strict && l.old.as_deref().is_some_and(|old| l.changed(old)) {
            return Err(in_use());
        }
        Ok(())
    }

    /// What was there, back in its place.
    fn put_back(&self, s: &Step) -> Result<()> {
        let Some(old) = s.old.as_ref().filter(|old| there(old)) else { return Ok(()) };
        if s.two_names() {
            return Ok(rm(old)?);
        }
        if there(&s.path) && database(&s.path).is_none_or(|db| db == s.path) {
            self.set_beside(s)?;
        }
        Ok(mv(old, &s.path)?)
    }

    /// The tool wrote a new one meanwhile. Keep that where it's seen, a
    /// database together with its log.
    fn set_beside(&self, s: &Step) -> Result<()> {
        let to = s.free_beside();
        // An index or an empty log that is there is the new one's by now, also
        // if it was the other's. That one gets new ones.
        for old in self.steps.iter().filter(|l| (l.is_shm() || l.is_empty_log()) && database(&l.path).as_ref() == Some(&s.path) && l.two_names()).filter_map(|l| l.old.as_ref()) {
            rm(old)?;
        }
        let mut logs = vec![];
        for end in ["-wal", "-shm"] {
            let log = with_end(&s.path, end);
            let was_there = end == "-wal" && self.steps.iter().any(|l| l.path == log && !l.is_empty_log() && (l.two_names() || !l.aside() && size_and_time(&log) == l.was));
            if there(&log) && !was_there {
                let to = with_end(&to, end);
                let linked = link(&log, &to).is_ok() || same_file::is_same_file(&log, &to).unwrap_or(false);
                logs.push((log, to, linked));
            }
        }
        if let Err(e) = mv(&s.path, &to) {
            for (_, to, _) in logs.iter().filter(|l| l.2) {
                rm(to)?;
            }
            return Err(e.into());
        }
        for (log, to, linked) in logs {
            if linked {
                rm(&log)?;
            } else {
                mv(&log, &to)?;
            }
        }
        Ok(())
    }

    /// `set_beside` was stopped after the database: its logs go there too.
    fn rest_beside(&self, db: &Path) -> Result<()> {
        let (it, logs) = self.steps_of(db);
        let Some(to) = it.filter(|s| s.aside() && !there(db)).and_then(Step::last_beside) else { return Ok(()) };
        for end in ["-wal", "-shm"] {
            let (log, to) = (with_end(db, end), with_end(&to, end));
            let now = size_and_time(&log);
            let known = |l: &&Step| l.path == log && (l.two_names() || l.is_shm() || l.is_empty_log() || if l.placed() { now == l.put } else { !l.aside() && now == l.was });
            if same_file::is_same_file(&log, &to).unwrap_or(false) {
                rm(&log)?;
            } else if now.is_some() && !there(&to) && !logs.iter().any(known) {
                // Only where files can't have two names.
                mv(&log, &to)?;
            }
        }
        Ok(())
    }

    /// Rename everything, or nothing.
    pub fn run(&mut self) -> Result<()> {
        for s in self.steps.iter_mut().filter(|s| s.put.is_none()) {
            s.put = s.new.as_deref().and_then(size_and_time);
        }
        let done = self.run_all();
        if done.is_err() {
            self.undo()?;
        }
        done
    }

    fn run_all(&self) -> Result<()> {
        for db in self.databases() {
            self.swap_database(&db, true)?;
        }
        for s in self.others() {
            let put = self.take(s, true).and_then(|()| match &s.new {
                // Someone else's; it isn't in a backup.
                Some(_) if there(&s.path) => Err(std::io::ErrorKind::AlreadyExists.into()),
                Some(new) => mv(new, &s.path),
                None => Ok(()),
            });
            put.map_err(|e| s.failed(e))?;
        }
        // The tool may have gone on with one that was taken away first.
        if self.steps.iter().any(|s| s.new.is_none() && s.old.as_ref().is_some_and(|old| there(&s.path) || s.changed(old) || self.new_log(&s.path))) {
            return Err(in_use().into());
        }
        Ok(())
    }

    /// Everything back where it was. Can be tried again if it fails.
    pub fn undo(&mut self) -> Result<()> {
        for db in self.databases() {
            self.undo_database(&db)?;
        }
        for s in self.others() {
            // Unless the tool has written to it since; then `put_back` keeps it.
            if let Some(new) = s.new.as_ref().filter(|_| s.placed() && size_and_time(&s.path) == s.put) {
                mv(&s.path, new)?;
            }
            self.put_back(s)?;
        }
        Ok(())
    }

    fn undo_database(&self, db: &Path) -> Result<()> {
        self.rest_beside(db)?;
        let went_on = self.went_on(db);
        if !went_on {
            self.take_out(db)?;
        }
        let (it, logs) = self.steps_of(db);
        let aside = it.is_some_and(Step::aside);
        if let Some(s) = it.filter(|_| aside && there(db)) {
            self.set_beside(s)?;
        }
        if aside {
            return self.bring_back(db);
        }
        // Not to a database that the tool has gone on with.
        let keep_out = went_on && there(db);
        logs.into_iter().filter(|l| !keep_out || l.two_names()).try_for_each(|l| self.put_back(l))
    }

    /// A database that was set aside, and its logs. Those come first, and keep
    /// their second names until it's there: a tool that starts in between
    /// removes a log without a database.
    fn bring_back(&self, db: &Path) -> Result<()> {
        let (it, logs) = self.steps_of(db);
        if !it.is_some_and(Step::aside) {
            return logs.into_iter().try_for_each(|l| self.put_back(l));
        }
        for l in logs.iter().rev().filter(|l| l.aside()) {
            let Some(old) = &l.old else { continue };
            if there(&l.path) {
                rm(&l.path)?;
            }
            // An empty one would be used for a new database, under both names.
            if (l.is_empty_log() && !written(old)) || link(old, &l.path).is_err() {
                mv(old, &l.path)?;
            }
        }
        if there(db) {
            // Once more, later.
            return Err(in_use().into());
        }
        it.into_iter().chain(logs).try_for_each(|s| self.put_back(s))
    }

    /// Take a new database and its logs out again.
    fn take_out(&self, db: &Path) -> Result<()> {
        let (it, logs) = self.steps_of(db);
        for s in it.into_iter().chain(logs).filter(|s| s.placed() && there(&s.path)) {
            mv(&s.path, s.new.as_ref().unwrap_or(&s.path))?;
        }
        Ok(())
    }

    /// Remove the new files that didn't get to their place.
    pub fn drop_new(&self) {
        for p in self.steps.iter().filter_map(|s| s.new.as_ref()) {
            let _ = crate::agents::remove_file(p);
        }
    }

    /// A tool went on in what was set aside or taken out again, after the last
    /// look at it: that isn't in a backup.
    fn keep_changed(&self) -> Result<()> {
        let old = |s: &Step| s.old.clone().filter(|_| s.keep.is_none() && s.aside()).map(|p| (p, s.was));
        let new = |s: &Step| s.new.clone().filter(|new| s.put.is_some() && there(new)).map(|p| (p, s.put));
        let changed = |(p, then): &(PathBuf, Option<Stamp>)| written(p) && size_and_time(p) != *then;
        for side in [&old as &dyn Fn(&Step) -> Option<(PathBuf, Option<Stamp>)>, &new] {
            for db in self.databases() {
                let (it, logs) = self.steps_of(&db);
                let content = it.and_then(side);
                if it.is_some() && content.is_none() {
                    // Its log is nothing without it.
                    continue;
                }
                let log = logs.into_iter().filter(|l| !l.is_shm()).find_map(side);
                let to = it.map_or_else(|| beside(&db), Step::free_beside);
                // Stopped here after the log?
                let half = content.is_some() && there(&with_end(&to, "-wal"));
                if !half && !content.iter().chain(&log).any(changed) {
                    continue;
                }
                if let Some((log, _)) = log {
                    mv(&log, &with_end(&to, "-wal"))?;
                }
                if let Some((content, _)) = content {
                    mv(&content, &to)?;
                }
            }
            for s in self.others() {
                if let Some((p, _)) = side(s).filter(changed) {
                    mv(&p, &beside(&s.path))?;
                }
            }
        }
        Ok(())
    }

    /// Remove what is left under other names.
    pub fn clean(&self) -> Result<()> {
        self.keep_changed()?;
        for s in &self.steps {
            if let (Some(old), Some(keep)) = (s.old.as_ref().filter(|old| there(old)), &s.keep) {
                mv(old, keep)?;
            }
        }
        for p in self.steps.iter().flat_map(|s| s.new.iter().chain(&s.old)) {
            match rm(p) {
                Err(e) if !matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {
                    return Err(e).with_context(|| crate::t!("无法删除 {}", "Couldn't delete {}", p.display()));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// After hibernut was stopped halfway: finish waking (the files are all
    /// here), undo taking away (the user can ask again). Before `clean`, that
    /// has to be noted: afterwards it can't be decided once more.
    pub fn settle(&mut self) -> Result<()> {
        if self.stage == Stage::Renaming {
            // A tool that had a file open goes on in what was set aside.
            let goes_on = |s: &Step| s.old.as_deref().is_some_and(|old| size_and_time(old).is_some() && s.changed(old));
            if self.steps.iter().any(goes_on) || self.steps.iter().all(|s| s.new.is_none()) {
                self.undo()?;
            } else {
                self.finish()?;
            }
            self.stage = Stage::Done;
        }
        Ok(())
    }

    fn finish(&self) -> Result<()> {
        for db in self.databases() {
            self.finish_database(&db)?;
        }
        for s in self.others() {
            let placed = s.new.as_ref().is_some_and(|new| !there(new));
            if let Some(old) = s.old.as_ref().filter(|old| !placed && !there(old)) {
                if size_and_time(&s.path) == s.was {
                    mv(&s.path, old)?;
                }
            }
            let Some(new) = &s.new else { continue };
            if placed {
                // Unless it got lost.
                if !there(&s.path) {
                    self.put_back(s)?;
                }
                continue;
            }
            // If the tool wrote one there since, that one is newer.
            if !there(&s.path) {
                mv(new, &s.path)?;
            }
        }
        Ok(())
    }

    fn finish_database(&self, db: &Path) -> Result<()> {
        self.rest_beside(db)?;
        // Or will, if it has it open.
        let went_on = self.went_on(db) || is_open(db);
        if went_on && there(db) {
            // Both stay as they are now.
            return Ok(());
        }
        let (it, logs) = self.steps_of(db);
        let placed = it.is_some_and(Step::placed);
        if placed && there(db) {
            return Ok(());
        }
        // The new one can't be completed any more. The old one can.
        let lost = placed || it.is_some() && logs.iter().any(|l| l.placed() && !l.is_shm() && !there(&l.path));
        if !went_on && !lost {
            return self.swap_database(db, false);
        }
        // Unless the tool has written to them.
        if !self.went_on(db) {
            self.take_out(db)?;
        }
        self.bring_back(db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Swap {
        /// As the engine does; it notes the stage in between.
        fn recover(&mut self) -> Result<()> {
            self.settle()?;
            self.clean()
        }
    }
    use std::cell::Cell;
    use std::collections::BTreeMap;

    thread_local!(static LEFT: Cell<Option<usize>> = const { Cell::new(None) });

    /// Before every change to a file.
    pub fn about_to() {
        match LEFT.get() {
            Some(0) => std::panic::resume_unwind(Box::new(Killed)),
            n => LEFT.set(n.map(|n| n - 1)),
        }
    }

    fn files(dir: &Path) -> BTreeMap<String, String> {
        std::fs::read_dir(dir).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read_to_string(e.path()).unwrap())).collect()
    }

    fn some(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    /// The renames `run` makes, one by one.
    fn renames(s: &Swap) -> Vec<(PathBuf, PathBuf)> {
        let mut out = vec![];
        for s in &s.steps {
            out.extend(s.old.iter().map(|o| (s.path.clone(), o.clone())));
            out.extend(s.new.iter().map(|n| (n.clone(), s.path.clone())));
        }
        out
    }

    /// Stopped after any rename: a session goes back to being whole, and one
    /// that was being woken is.
    #[test]
    fn stopped_anywhere() {
        let old = [("a", "1"), ("b", "2"), ("c", "3")];
        for wake in [false, true] {
            for n in 0..=6 {
                for user_wrote in [false, true] {
                    let dir = tempfile::tempdir().unwrap();
                    let at = |f: &str| dir.path().join(f);
                    // Waking replaces a and b, and adds c.
                    for (f, body) in &old[..if wake { 2 } else { 3 }] {
                        std::fs::write(at(f), body).unwrap();
                    }
                    let mut swap = Swap::new(old.iter().map(|(f, _)| (at(f), wake, size_and_time(&at(f)))));
                    for s in swap.steps.iter().filter_map(|s| s.new.as_ref()) {
                        std::fs::write(s, "new").unwrap();
                    }
                    swap.stage = Stage::Renaming;
                    let renames = renames(&swap);
                    if n > renames.len() {
                        continue;
                    }
                    for (from, to) in &renames[..n] {
                        std::fs::rename(from, to).unwrap();
                    }
                    if user_wrote {
                        std::fs::write(at("b"), "from the tool").unwrap();
                    }
                    let mut swap: Swap = serde_json::from_str(&serde_json::to_string(&swap).unwrap()).unwrap();
                    swap.recover().unwrap();
                    let mut now = files(dir.path());
                    // Written before or after "b" was set aside?
                    let extra = now.keys().find(|k| k.starts_with("b-")).cloned();
                    if let Some(k) = &extra {
                        assert_eq!(now.remove(k).unwrap(), "from the tool");
                    }
                    let b = match (user_wrote && extra.is_none(), wake) {
                        (true, _) => "from the tool",
                        (_, true) => "new",
                        _ => "2",
                    };
                    assert_eq!(extra.is_some(), user_wrote && !wake && n >= 2);
                    let want = if wake { [("a", "new"), ("b", b), ("c", "new")] } else { [("a", "1"), ("b", b), ("c", "3")] };
                    assert_eq!(now, some(&want), "wake {wake}, stopped after {n}, user wrote {user_wrote}");
                }
            }
        }
    }

    #[test]
    fn nothing_changes_if_one_fails() {
        let dir = tempfile::tempdir().unwrap();
        let at = |f: &str| dir.path().join(f);
        std::fs::write(at("a"), "1").unwrap();
        std::fs::write(at("b"), "2").unwrap();
        // Taking away: "b" was written to since it was looked at.
        let was = size_and_time(&at("b"));
        let mut away = Swap::new([(at("a"), false, size_and_time(&at("a"))), (at("b"), false, was)]);
        std::fs::write(at("b"), "2, longer").unwrap();
        assert!(away.run().is_err());
        assert_eq!(files(dir.path()), some(&[("a", "1"), ("b", "2, longer")]));
        // Putting there: "c" appeared since.
        let mut put = Swap::new([(at("a"), true, size_and_time(&at("a"))), (at("c"), true, None)]);
        for s in &put.steps {
            std::fs::write(s.new.as_ref().unwrap(), "new").unwrap();
        }
        std::fs::write(at("c"), "3").unwrap();
        assert!(put.run().is_err());
        put.drop_new();
        assert_eq!(files(dir.path()), some(&[("a", "1"), ("b", "2, longer"), ("c", "3")]));
        // And when nothing is in the way.
        std::fs::remove_file(at("c")).unwrap();
        for s in &put.steps {
            std::fs::write(s.new.as_ref().unwrap(), "new").unwrap();
        }
        put.run().unwrap();
        put.clean().unwrap();
        assert_eq!(files(dir.path()), some(&[("a", "new"), ("b", "2, longer"), ("c", "new")]));
        // The new files vanished: what is there stays.
        let mut put = Swap::new([(at("a"), true, size_and_time(&at("a"))), (at("b"), true, size_and_time(&at("b")))]);
        assert!(put.run().is_err());
        put.undo().unwrap();
        put.drop_new();
        assert_eq!(files(dir.path()), some(&[("a", "new"), ("b", "2, longer"), ("c", "new")]));
    }

    /// Links go and come back as links, also once what they lead to is gone, and
    /// what is at the other end stays.
    #[cfg(unix)]
    #[test]
    fn links_are_moved_themselves() {
        let dir = tempfile::tempdir().unwrap();
        let at = |f: &str| dir.path().join(f);
        std::fs::create_dir(at("folder")).unwrap();
        std::fs::write(at("folder/x"), "x").unwrap();
        std::fs::write(at("file"), "1").unwrap();
        let links = ["file", "folder", "nothing"].map(|to| {
            let l = at(&format!("to-{to}"));
            std::os::unix::fs::symlink(to, &l).unwrap();
            l
        });
        let all: Vec<PathBuf> = std::iter::once(at("file")).chain(links.clone()).collect();
        let away = || Swap::new(all.iter().map(|p| (p.clone(), false, size_and_time(p))));
        let whole = || links.iter().all(|l| crate::agents::is_link(l)) && std::fs::read_to_string(at("to-file")).is_ok_and(|t| t == "1");
        // Stopped after any of them, and undone.
        for n in 0..=all.len() {
            let mut swap = away();
            swap.stage = Stage::Renaming;
            for (from, to) in &renames(&swap)[..n] {
                std::fs::rename(from, to).unwrap();
            }
            swap.recover().unwrap();
            assert!(whole(), "stopped after {n}");
        }
        let mut swap = away();
        swap.run().unwrap();
        swap.undo().unwrap();
        assert!(whole());
        let mut swap = away();
        swap.run().unwrap();
        swap.clean().unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "only the folder is left");
        assert_eq!(std::fs::read_to_string(at("folder/x")).unwrap(), "x");
        // One that was made to lead elsewhere meanwhile is someone's.
        std::os::unix::fs::symlink("folder", &links[0]).unwrap();
        let mut swap = Swap::new([(links[0].clone(), false, size_and_time(&links[0]))]);
        std::fs::remove_file(&links[0]).unwrap();
        std::os::unix::fs::symlink("file", &links[0]).unwrap();
        assert!(swap.run().is_err() && crate::agents::is_link(&links[0]));
    }

    /// The tool opens a file again after it was set aside.
    #[test]
    fn the_tool_goes_on_meanwhile() {
        let id = "31313131-3131-4131-8131-313131313131";
        for name in [format!("{id}.jsonl"), format!("rollout-2026-01-01T00-00-00-{id}.jsonl"), "output.txt".into()] {
            let dir = tempfile::tempdir().unwrap();
            let main = dir.path().join(&name);
            std::fs::write(&main, "all of it").unwrap();
            let mut away = Swap::new([(main.clone(), false, size_and_time(&main))]);
            std::fs::rename(&main, away.steps[0].old.as_ref().unwrap()).unwrap();
            std::fs::write(&main, "one more line").unwrap();
            away.undo().unwrap();
            assert_eq!(std::fs::read_to_string(&main).unwrap(), "all of it");
            let mut all = files(dir.path());
            all.remove(&name);
            let (other, text) = all.pop_first().unwrap();
            assert!(all.is_empty() && text == "one more line", "{other}");
            assert!(!other.contains(id) && other.starts_with(&name[..name.find(id).unwrap_or(6)]), "{other}");
        }
    }

    struct Killed;

    #[cfg(not(windows))]
    thread_local!(pub static HELD: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(vec![]) });

    #[cfg(windows)]
    #[test]
    fn an_open_database_cant_be_moved() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("a.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE steps(what);").unwrap();
        let mut away = Swap::new([db.clone(), with_end(&db, "-wal")].map(|f| (f.clone(), false, size_and_time(&f))));
        assert!(!can_move(&db) && away.run().is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(ASIDE)).count(), 0);
        drop(c);
        assert!(can_move(&db));
    }

    /// Not on Windows, where files that are open can't be renamed.
    #[cfg(unix)]
    mod databases {
        use super::*;

        /// Stop hibernut after `n` changes. Says whether it was done by then.
        fn stop_after(n: usize, f: impl FnOnce() -> Result<()>) -> bool {
            LEFT.set(Some(n));
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            LEFT.set(None);
            match r {
                Ok(r) => r.map(|()| true).unwrap(),
                Err(e) if e.is::<Killed>() => false,
                Err(e) => std::panic::resume_unwind(e),
            }
        }

        fn open(db: &Path) -> rusqlite::Connection {
            let c = rusqlite::Connection::open(db).unwrap();
            c.execute_batch("PRAGMA synchronous=OFF; PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS steps(what);").unwrap();
            c
        }

        fn add(c: &rusqlite::Connection, what: &str) {
            c.execute("INSERT INTO steps VALUES(?)", [what]).unwrap();
        }

        /// What a database and its log hold, read from a copy: the tool, played by
        /// a connection that is still open, was killed.
        fn steps(db: &Path) -> Vec<String> {
            let dir = tempfile::tempdir().unwrap();
            let copy = dir.path().join("copy.db");
            std::fs::copy(db, &copy).unwrap();
            if with_end(db, "-wal").exists() {
                std::fs::copy(with_end(db, "-wal"), with_end(&copy, "-wal")).unwrap();
            }
            let c = rusqlite::Connection::open(&copy).unwrap();
            assert_eq!(c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
            let mut st = c.prepare("SELECT what FROM steps ORDER BY rowid").unwrap();
            let rows = st.query_map([], |r| r.get(0)).unwrap();
            rows.map(Result::unwrap).collect()
        }

        /// A database of 60 steps, closed, and one of an older version.
        fn databases(dir: &Path) -> (PathBuf, PathBuf) {
            let (db, older) = (dir.join("31313131-3131-4131-8131-313131313131.db"), dir.join("older"));
            static MADE: std::sync::OnceLock<[Vec<u8>; 2]> = std::sync::OnceLock::new();
            let made = MADE.get_or_init(|| {
                [60, 3].map(|n| {
                    let dir = tempfile::tempdir().unwrap();
                    let c = open(&dir.path().join("a.db"));
                    c.execute_batch("BEGIN").unwrap();
                    (0..n).for_each(|i| add(&c, &format!("step {i}")));
                    c.execute_batch("COMMIT").unwrap();
                    drop(c);
                    std::fs::read(dir.path().join("a.db")).unwrap()
                })
            });
            std::fs::write(&db, &made[0]).unwrap();
            std::fs::write(&older, &made[1]).unwrap();
            (db, older)
        }

        /// Stopped with a session's database set aside, and its tool made a new
        /// one: each keeps its own log.
        #[test]
        fn two_databases_two_logs() {
            for with_log in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let (db, _) = databases(dir.path());
                let log = with_end(&db, "-wal");
                let before = with_log.then(|| {
                    let c = open(&db);
                    add(&c, "in the log");
                    c
                });
                let files: Vec<PathBuf> = [&db, &log].into_iter().filter(|f| f.exists()).cloned().collect();
                assert_eq!(files.len(), 1 + usize::from(with_log));
                let mut swap = Swap::new(files.iter().map(|f| (f.clone(), false, size_and_time(f))));
                swap.ready();
                for s in &swap.steps {
                    std::fs::rename(&s.path, s.old.as_ref().unwrap()).unwrap();
                }
                let _ = std::fs::remove_file(with_end(&db, "-shm"));
                let tool = open(&db);
                add(&tool, "a new start");
                swap.recover().unwrap();
                assert_eq!(steps(&db).len(), 60 + usize::from(with_log));
                let other = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "db") && *p != db).unwrap();
                assert_eq!(steps(&other), ["a new start"]);
                drop((before, tool));
            }
        }

        /// Stopped while waking an older version, and the tool goes on with what
        /// is there: that isn't replaced any more, and no log changes hands.
        #[test]
        fn the_tool_goes_on_with_its_database() {
            for (set_aside, placed) in [(false, false), (true, true)] {
                let dir = tempfile::tempdir().unwrap();
                let (db, older) = databases(dir.path());
                let mut swap = Swap::new([(db.clone(), true, size_and_time(&db))]);
                let s = &swap.steps[0];
                let (new, old) = (s.new.clone().unwrap(), s.old.clone().unwrap());
                std::fs::copy(&older, &new).unwrap();
                swap.ready();
                if set_aside {
                    std::fs::rename(&db, &old).unwrap();
                }
                if placed {
                    std::fs::rename(&new, &db).unwrap();
                }
                let tool = open(&db);
                add(&tool, "goes on");
                swap.recover().unwrap();
                assert_eq!(steps(&db).last().unwrap(), "goes on");
                assert_eq!(steps(&db).len(), if placed { 4 } else { 61 });
                assert!(!new.exists() && !old.exists());
            }
        }

        /// Waking an older version over a database with a log: the log goes first.
        fn older_over(dir: &Path) -> (PathBuf, rusqlite::Connection, Swap) {
            let (db, older) = databases(dir);
            let tool = open(&db);
            add(&tool, "in the log");
            let files = [with_end(&db, "-wal"), with_end(&db, "-shm"), db.clone()];
            let mut swap = Swap::new(files.into_iter().map(|f| (f.clone(), f == db, size_and_time(&f))));
            std::fs::copy(&older, swap.steps[2].new.as_ref().unwrap()).unwrap();
            swap.ready();
            (db, tool, swap)
        }

        /// What the user does with the tool after hibernut was stopped.
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Then {
            Nothing,
            /// It was open all the time.
            GoesOn,
            /// It's started again, and quits or crashes.
            Opens { quits: bool },
            /// Two at once.
            Both { quits: bool },
            /// It had only looked, and was killed. It's started again.
            Looked { quits: bool },
        }

        /// And whether it's started once more after `recover` was stopped too.
        const CASES: [(Then, bool); 13] = [
            (Then::Nothing, false),
            (Then::GoesOn, false),
            (Then::Opens { quits: true }, false),
            (Then::Opens { quits: false }, false),
            (Then::Both { quits: true }, false),
            (Then::Both { quits: false }, false),
            (Then::Looked { quits: true }, false),
            (Then::Looked { quits: false }, false),
            (Then::Looked { quits: false }, true),
            (Then::Nothing, true),
            (Then::GoesOn, true),
            (Then::Opens { quits: false }, true),
            (Then::Both { quits: true }, true),
        ];

        /// Stopped right between a database and its index or its empty log, see
        /// `steps_of`: that can't be made one step. With one process running,
        /// which has to have started after `is_open`, a second one that starts
        /// then mixes them up.
        fn between(db: &Path, empty: bool) -> bool {
            !db.exists() && (with_end(db, "-shm").exists() || empty && with_end(db, "-wal").exists())
        }

        /// Plays a tool in another process, for the test below.
        #[test]
        fn another_process() {
            if let Some(db) = std::env::var_os("HIBERNUT_TEST_OPEN") {
                let c = open(Path::new(&db));
                std::fs::write(with_end(Path::new(&db), "-ready"), "").unwrap();
                std::thread::sleep(std::time::Duration::from_secs(60));
                drop(c);
            }
        }

        fn start_another(db: &Path) -> std::process::Child {
            let mut tool = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "swap::tests::databases::another_process"])
                .env("HIBERNUT_TEST_OPEN", db)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            while !with_end(db, "-ready").exists() {
                assert!(tool.try_wait().unwrap().is_none());
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            tool
        }

        /// Stopped before the first change of waking an older version, and the
        /// tool opens the session: it stays, though nothing is written yet.
        #[test]
        fn opened_before_it_goes_on() {
            for (left, log_comes) in [(false, false), (false, true), (true, false), (true, true)] {
                let dir = tempfile::tempdir().unwrap();
                let (db, older) = databases(dir.path());
                if left {
                    ["-wal", "-shm"].iter().for_each(|end| std::fs::write(with_end(&db, end), "").unwrap());
                }
                let files = ["", "-shm", "-wal"].map(|end| (with_end(&db, end), end.is_empty() || log_comes && end == "-wal"));
                let files = files.into_iter().map(|(p, comes)| (p.clone(), comes, size_and_time(&p))).filter(|f| f.1 || f.2.is_some());
                let mut swap = Swap::new(files);
                for s in &swap.steps {
                    if let Some(new) = &s.new {
                        std::fs::write(new, if s.path == db { std::fs::read(&older).unwrap() } else { vec![] }).unwrap();
                    }
                }
                swap.ready();
                assert!(!stop_after(0, || swap.run()));
                let mut tool = start_another(&db);
                let same = same_file::Handle::from_path(&db).unwrap();
                swap.recover().unwrap();
                assert!(same == same_file::Handle::from_path(&db).unwrap(), "log left {left}, log comes {log_comes}");
                assert_eq!((steps(&db).len(), files_left(dir.path())), (60, 0));
                assert!(is_open(&db));
                tool.kill().unwrap();
                tool.wait().unwrap();
            }
        }

        /// Open in a tool, it's neither hibernated nor replaced. Once the tool
        /// is gone, also if it was killed, it can be.
        #[test]
        fn open_in_another_process() {
            let dir = tempfile::tempdir().unwrap();
            let (db, _) = databases(dir.path());
            let mut tool = start_another(&db);
            let away = || Swap::new(["", "-shm", "-wal"].map(|end| with_end(&db, end)).map(|f| (f.clone(), false, size_and_time(&f))));
            let mut swap = away();
            swap.ready();
            assert!(is_open(&db) && swap.run().is_err());
            assert!(db.exists() && files_left(dir.path()) == 0);
            tool.kill().unwrap();
            tool.wait().unwrap();
            assert!(!is_open(&db));
            let mut swap = away();
            swap.ready();
            swap.run().unwrap();
            assert!(!db.exists());
        }

        /// The rows of all databases in the folder.
        fn all_steps(dir: &Path) -> Vec<Vec<String>> {
            std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "db")).map(|p| steps(&p)).collect()
        }

        /// Stopped before any change to a file, both while waking or hibernating
        /// and in the next recovery: a database is never seen with another's log
        /// or without its own, and what the tool adds meanwhile isn't lost.
        #[test]
        fn a_database_and_its_log_stay_together() {
            // The log in the backup, and the one here: rows only in the log, or
            // none. Hibernating brings nothing.
            let all = [(true, true, true), (true, true, false), (true, false, true), (true, false, false), (false, false, true), (false, false, false)];
            std::thread::scope(|s| all.iter().for_each(|c| drop(s.spawn(|| stop_everywhere(*c)))));
        }

        fn stop_everywhere((comes, log_comes, log_here): (bool, bool, bool)) {
            {
                for (then, later) in CASES {
                    for n in 0.. {
                        let mut done = false;
                        // Until `recover` is whole before it's stopped.
                        for again in (!later).then_some(None).into_iter().chain((0..).map(Some)) {
                            let what = format!("comes {comes} with log {log_comes}, log here {log_here}, stopped after {n} and {again:?}, {then:?}, later {later}");
                            let dir = tempfile::tempdir().unwrap();
                            let away = tempfile::tempdir().unwrap();
                            let (db, _) = databases(dir.path());
                            let (_, older) = databases(away.path());
                            let mut tool = (log_here || matches!(then, Then::GoesOn | Then::Both { .. } | Then::Looked { .. })).then(|| open(&db));
                            if log_here {
                                add(tool.as_ref().unwrap(), "in the log");
                            }
                            if !matches!(then, Then::GoesOn | Then::Both { .. }) && tool.is_some() {
                                // It was killed: the files stay as they are.
                                let files = ["", "-wal", "-shm"].map(|end| (with_end(&db, end), std::fs::read(with_end(&db, end)).unwrap()));
                                tool = None;
                                files.iter().for_each(|(path, content)| {
                                    let _ = std::fs::remove_file(path);
                                    std::fs::write(path, content).unwrap();
                                });
                            }
                            let before = steps(&db);
                            let other = log_comes.then(|| {
                                let c = open(&older);
                                // Partly in the database already.
                                add(&c, "older 1");
                                c.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(())).unwrap();
                                add(&c, "older 2");
                                c
                            });
                            let after = steps(&older);
                            let mut list = vec![];
                            for end in ["", "-shm", "-wal"] {
                                let (path, from) = (with_end(&db, end), with_end(&older, end));
                                let was = size_and_time(&path);
                                let comes = comes && from.exists();
                                if comes || was.is_some() {
                                    list.push((path, from, comes, was));
                                }
                            }
                            let mut swap = Swap::new(list.iter().map(|(p, _, comes, was)| (p.clone(), *comes, *was)));
                            for (s, (_, from, ..)) in swap.steps.iter().zip(&list) {
                                if let Some(new) = &s.new {
                                    std::fs::copy(from, new).unwrap();
                                }
                            }
                            swap.ready();
                            // Even then, the note doesn't say so yet.
                            done = stop_after(n, || swap.run());
                            if done {
                                assert_eq!(all_steps(dir.path()), if comes { vec![after.clone()] } else { vec![] }, "{what}");
                                assert!(n > usize::from(log_here));
                            }
                            // Whatever is there is whole.
                            if db.exists() {
                                let now = steps(&db);
                                assert!(now == before || now == after, "{what}: {} rows", now.len());
                            }
                            let (mut second, mut third, mut added) = (None, None, false);
                            match then {
                                Then::Nothing => {}
                                Then::GoesOn => {
                                    add(tool.as_ref().unwrap(), "added");
                                    added = true;
                                }
                                Then::Both { .. } if between(&db, !log_here) => add(tool.as_ref().unwrap(), "goes on"),
                                Then::Opens { quits } | Then::Both { quits } | Then::Looked { quits } => {
                                    if matches!(then, Then::Both { .. }) {
                                        add(tool.as_ref().unwrap(), "goes on");
                                    }
                                    added = true;
                                    let c = open(&db);
                                    add(&c, "added");
                                    second = (!quits).then_some(c);
                                }
                            }
                            let mut swap: Swap = serde_json::from_str(&serde_json::to_string(&swap).unwrap()).unwrap();
                            let mut whole = false;
                            if let Some(m) = again {
                                whole = stop_after(m, || swap.recover());
                                if !whole && db.exists() {
                                    steps(&db);
                                }
                                if !whole && later && !(tool.is_some() && between(&db, !log_here)) {
                                    let c = open(&db);
                                    add(&c, "later");
                                    third = Some(c);
                                }
                            }
                            swap.recover().unwrap();
                            let now = steps(&db);
                            let all = all_steps(dir.path());
                            assert_eq!(files_left(dir.path()), 0, "{what}");
                            if then == Then::Nothing && third.is_none() {
                                assert_eq!(all.len(), 1, "{what}");
                                assert!(now == if comes { after } else { before }, "{what}: {} rows", now.len());
                            } else {
                                let mine = |row: &String| ["added", "goes on", "later"].contains(&row.as_str());
                                let wrote = [("added", added), ("goes on", matches!(then, Then::Both { .. })), ("later", third.is_some())];
                                for (row, _) in wrote.iter().filter(|w| w.1) {
                                    assert!(all.iter().flatten().any(|r| r == row), "{what}: {row} of {:?}", all.iter().map(Vec::len).collect::<Vec<_>>());
                                }
                                for a in &all {
                                    let rows = &a[..a.iter().position(mine).unwrap_or(a.len())];
                                    assert!(a[rows.len()..].iter().all(mine), "{what}");
                                    assert!(rows.is_empty() || rows == before || rows == after, "{what}: {} rows", a.len());
                                }
                                // What isn't in a backup is still here.
                                if !comes {
                                    assert!(all.iter().any(|a| a.starts_with(&before)), "{what}");
                                }
                            }
                            drop((tool, other, second, third));
                            if whole {
                                break;
                            }
                        }
                        if done {
                            break;
                        }
                    }
                }
            }
        }

        fn files_left(dir: &Path) -> usize {
            std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(ASIDE)).count()
        }

        /// Waking fails after the tool made a new database and a log: those stay together.
        #[test]
        fn undone_with_a_new_database_there() {
            let dir = tempfile::tempdir().unwrap();
            let (db, before, mut swap) = older_over(dir.path());
            for s in &swap.steps {
                std::fs::rename(&s.path, s.old.as_ref().unwrap()).unwrap();
            }
            let tool = open(&db);
            add(&tool, "a new start");
            swap.undo().unwrap();
            assert_eq!(steps(&db).len(), 61);
            let other = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "db") && *p != db).unwrap();
            assert_eq!(steps(&other), ["a new start"]);
            drop((before, tool));
        }

        /// The tool starts a log after the session was looked at, which leaves the
        /// database itself as it was.
        #[test]
        fn a_log_that_appears_meanwhile() {
            for wake in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let (db, older) = databases(dir.path());
                let mut swap = Swap::new([(db.clone(), wake, size_and_time(&db))]);
                if let Some(new) = &swap.steps[0].new {
                    std::fs::copy(&older, new).unwrap();
                }
                swap.ready();
                let tool = open(&db);
                add(&tool, "goes on");
                assert!(swap.run().is_err());
                swap.undo().unwrap();
                swap.drop_new();
                assert_eq!(steps(&db).len(), 61, "wake {wake}");
                drop(tool);
            }
        }

        /// The tool opens the session, only to look, while the backup is read,
        /// and writes later: that leaves an empty log and an unchanged database.
        #[test]
        fn opened_meanwhile() {
            for wake in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let (db, older) = databases(dir.path());
                let mut swap = Swap::new([(db.clone(), wake, size_and_time(&db))]);
                if let Some(new) = &swap.steps[0].new {
                    std::fs::copy(&older, new).unwrap();
                }
                let tool = rusqlite::Connection::open(&db).unwrap();
                tool.query_row("SELECT count(*) FROM steps", [], |_| Ok(())).unwrap();
                assert_eq!(size_and_time(&with_end(&db, "-wal")).unwrap().0, 0);
                swap.ready();
                assert!(swap.run().is_err());
                add(&tool, "goes on");
                assert_eq!(steps(&db).len(), 61);
            }
        }

        /// SQLite writes the index of a log through memory, and the system sets
        /// the file's time whenever it gets to that, on a busy machine right in
        /// the middle: that alone is nobody using it. Waking and hibernating go
        /// on, and so does what was stopped. Other content still counts.
        #[test]
        fn the_index_gets_its_time_late() {
            let shm_of = |db: &Path| with_end(db, "-shm");
            let late = |shm: &Path| {
                let f = std::fs::File::options().write(true).open(shm).unwrap();
                f.set_modified(f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_millis(174)).unwrap();
            };
            for wake in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let (db, tool, mut swap) = older_over(dir.path());
                if !wake {
                    swap.drop_new();
                    swap = Swap::new([shm_of(&db), with_end(&db, "-wal"), db.clone()].map(|f| (f.clone(), false, size_and_time(&f))));
                    swap.ready();
                }
                late(&shm_of(&db));
                swap.run().unwrap_or_else(|e| panic!("wake {wake}: {e:#}"));
                swap.clean().unwrap();
                assert_eq!(all_steps(dir.path()).iter().map(Vec::len).collect::<Vec<_>>(), if wake { vec![3] } else { vec![] }, "wake {wake}");
                assert_eq!(files_left(dir.path()), 0);
                drop(tool);
            }
            // Stopped with the index set aside: waking is still finished.
            for n in 0.. {
                let dir = tempfile::tempdir().unwrap();
                let (db, tool, mut swap) = older_over(dir.path());
                let done = stop_after(n, || swap.run());
                let index = swap.steps.iter().find(|s| s.is_shm()).unwrap();
                late(if index.aside() { index.old.as_ref().unwrap() } else { &index.path });
                swap.recover().unwrap();
                assert_eq!((steps(&db).len(), all_steps(dir.path()).len(), files_left(dir.path())), (3, 1, 0), "stopped after {n}");
                drop(tool);
                if done {
                    break;
                }
            }
            // Only opened, in another process: the lock tells, not the time.
            let dir = tempfile::tempdir().unwrap();
            let (db, _) = databases(dir.path());
            let mut other = start_another(&db);
            let swap = Swap::new([(shm_of(&db), false, size_and_time(&shm_of(&db)))]);
            assert!(swap.steps[0].changed(&shm_of(&db)));
            other.kill().unwrap();
            other.wait().unwrap();
            late(&shm_of(&db));
            assert!(!swap.steps[0].changed(&shm_of(&db)));
            // Written to since: someone is using it.
            let dir = tempfile::tempdir().unwrap();
            let (db, tool, mut swap) = older_over(dir.path());
            let mut index = std::fs::read(shm_of(&db)).unwrap();
            index[100] ^= 1;
            std::fs::write(shm_of(&db), index).unwrap();
            assert!(swap.run().is_err());
            swap.drop_new();
            assert_eq!((steps(&db).len(), files_left(dir.path())), (61, 0));
            drop(tool);
        }

        /// The tool has the session open where that means its files can't be
        /// moved: nothing changes, and nothing is left to be undone.
        #[test]
        fn a_database_that_is_held() {
            let dir = tempfile::tempdir().unwrap();
            let (db, tool, mut swap) = older_over(dir.path());
            HELD.set(vec![with_end(&db, "-wal")]);
            LEFT.set(Some(0));
            assert!(swap.run().is_err());
            LEFT.set(None);
            HELD.set(vec![]);
            swap.drop_new();
            assert_eq!((steps(&db).len(), files_left(dir.path())), (61, 0));
            drop(tool);
        }

        /// Stopped after waking, while the tool goes on in what was set aside, and
        /// a second one opens the database that was placed: both are kept.
        #[test]
        fn two_that_go_on() {
            let dir = tempfile::tempdir().unwrap();
            let (db, tool, mut swap) = older_over(dir.path());
            swap.run().unwrap();
            add(&tool, "goes on");
            let second = open(&db);
            add(&second, "a new start");
            swap.recover().unwrap();
            assert_eq!(steps(&db).len(), 62);
            let other = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "db") && *p != db).unwrap();
            assert_eq!(steps(&other).last().unwrap(), "a new start");
            assert_eq!(files_left(dir.path()), 0);
            drop((tool, second));
        }

        /// Even when a concurrent SQLite WAL checkpoint writes in-place without changing
        /// file byte length (8192 B) and within the exact same filesystem timestamp tick
        /// (0 ns delta), `Stamp`'s `blake3` digest detects the write and never loses `"added"`.
        #[test]
        fn same_size_same_mtime_checkpoint_write_is_never_lost() {
            for (n, expect_done) in [(4usize, false), (5usize, true)] {
                let dir = tempfile::tempdir().unwrap();
                let away = tempfile::tempdir().unwrap();
                let (db, _) = databases(dir.path());
                let (_, older) = databases(away.path());

                let tool = open(&db);
                add(&tool, "in the log");
                let list: Vec<(PathBuf, PathBuf, bool, Option<Stamp>)> = ["", "-shm", "-wal"]
                    .into_iter()
                    .map(|end| {
                        let path = with_end(&db, end);
                        let from = with_end(&older, end);
                        let was = size_and_time(&path);
                        (path, from, end.is_empty(), was)
                    })
                    .collect();

                let mut swap = Swap::new(list.iter().map(|(p, _, comes, was)| (p.clone(), *comes, *was)));
                std::fs::copy(&older, swap.steps[0].new.as_ref().unwrap()).unwrap();
                let frozen_mtime = std::fs::metadata(swap.steps[0].new.as_ref().unwrap()).unwrap().modified().unwrap();
                swap.ready();
                let put_size = swap.steps[0].put.unwrap().0;

                assert_eq!(stop_after(n, || swap.run()), expect_done, "n={n}");
                add(&tool, "goes on");
                {
                    let c = open(&db);
                    add(&c, "added");
                    // Dropping `c` checkpoints `db-wal` into `db` (still 8192 bytes) and unlinks `db-wal`.
                }
                // Force `db`'s mtime back to `frozen_mtime` to simulate a 0-nanosecond coarse clock tick.
                std::fs::File::options().write(true).open(&db).unwrap().set_modified(frozen_mtime).unwrap();
                assert_eq!(std::fs::metadata(&db).unwrap().len(), put_size, "page count unchanged");

                let mut swap: Swap = serde_json::from_str(&serde_json::to_string(&swap).unwrap()).unwrap();
                let _ = stop_after(1, || swap.recover());
                swap.recover().unwrap();

                let all = all_steps(dir.path());
                assert!(all.iter().flatten().any(|r| r == "added"), "n={n}: lost checkpointed 'added' row: {all:?}");
                assert!(all.iter().flatten().any(|r| r == "goes on"), "n={n}: lost 'goes on' row: {all:?}");
                assert_eq!(files_left(dir.path()), 0, "n={n}");
                drop(tool);
            }
        }
    }
}
