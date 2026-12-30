//! One hibernut at a time changes things: the app, the command line and the
//! scheduled job share a data folder.
//!
//! `hibernut.lock` exists while someone works and holds their pid. A pid alone
//! can't tell a crash from work in progress, since the system hands it out
//! again. So the owner also keeps `hibernut.lock-owner` locked through the
//! system, which lets go of it when the process ends, however that happens.

use crate::util::private_file;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// The locks this process has.
static HELD: Mutex<BTreeMap<PathBuf, Held>> = Mutex::new(BTreeMap::new());

struct Held {
    times: usize,
    owner: Option<File>,
    /// Whether others in this process may have it too.
    open: bool,
}

/// Released when dropped. Within one process it can be taken again meanwhile;
/// the last one to go releases it.
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    pub fn acquire(path: &Path) -> Result<FileLock> {
        Self::acquire_then(path, || Ok(()))
    }

    /// `first` runs before anyone else in this process gets it too, and only
    /// if nobody here has it already.
    pub fn acquire_then(path: &Path, first: impl FnOnce() -> Result<()>) -> Result<FileLock> {
        let (lock, new) = Self::wait(path, 600, false)?;
        if new {
            first()?;
            if let Some(h) = HELD.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&lock.path) {
                h.open = true;
            }
        }
        Ok(lock)
    }

    /// Try every half second, `tries` times.
    pub fn acquire_within(path: &Path, tries: u32) -> Result<FileLock> {
        Ok(Self::wait(path, tries, true)?.0)
    }

    fn wait(path: &Path, tries: u32, open: bool) -> Result<(FileLock, bool)> {
        for n in 0..tries {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(500));
            }
            if let Some(l) = Self::attempt(path, true, open, n < 10)? {
                return Ok(l);
            }
        }
        bail!("{}", crate::t!("另一个 hibernut 进程正在运行，请稍后再试", "Another hibernut process is running. Try again in a moment."))
    }

    /// Only if nobody has it, this process included. Doesn't wait.
    pub fn alone(path: &Path) -> Result<Option<FileLock>> {
        Ok(Self::attempt(path, false, false, true)?.map(|l| l.0))
    }

    fn attempt(path: &Path, share: bool, open: bool, early: bool) -> Result<Option<(FileLock, bool)>> {
        let path = spelled_one_way(path);
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(h) = held.get_mut(&path) {
            if !share || !h.open {
                return Ok(None);
            }
            h.times += 1;
            return Ok(Some((FileLock { path }, false)));
        }
        for _ in 0..2 {
            match private_file().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    let _ = write!(f, "{}", std::process::id());
                    held.insert(path.clone(), Held { times: 1, owner: claim(&path), open });
                    return Ok(Some((FileLock { path }, true)));
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    if !left_behind(&path) || !clear(&path)? {
                        return Ok(None);
                    }
                }
                // Windows says this for a moment while the file is being deleted.
                Err(e) if cfg!(windows) && e.kind() == ErrorKind::PermissionDenied && early => return Ok(None),
                Err(e) => return Err(e).with_context(|| crate::t!("写入失败：{}", "Couldn't write {}", path.display())),
            }
        }
        Ok(None)
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(h) = held.get_mut(&self.path) else { return };
        h.times -= 1;
        if h.times > 0 {
            return;
        }
        let owner = held.remove(&self.path).and_then(|h| h.owner);
        // Only a crash leaves a pid in there.
        if let Some(f) = &owner {
            let _ = f.set_len(0);
        }
        let _ = std::fs::remove_file(&self.path);
        // Closing isn't enough while a program being started still shares it.
        if let Some(f) = &owner {
            let _ = f.unlock();
        }
    }
}

/// The same folder can be reached by different paths.
fn spelled_one_way(path: &Path) -> PathBuf {
    match (path.parent().and_then(|p| p.canonicalize().ok()), path.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

fn owner_file(path: &Path) -> PathBuf {
    path.with_extension("lock-owner")
}

/// Show that the owner is alive. None where the disk can't lock files; then
/// the pid has to do.
fn claim(path: &Path) -> Option<File> {
    let mut f = private_file().read(true).write(true).create(true).truncate(false).open(owner_file(path)).ok()?;
    // Someone checking on the previous owner has it for a moment.
    for _ in 0..50 {
        match f.try_lock() {
            Ok(()) => {
                // On a full disk the lock alone has to do.
                let _ = f.set_len(0).and_then(|()| write!(f, "{}", std::process::id()));
                return Some(f);
            }
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
    None
}

/// Whether the process that made the lock is gone.
fn left_behind(path: &Path) -> bool {
    if let Ok(f) = File::options().read(true).write(true).open(owner_file(path)) {
        if matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
            return false;
        }
        let _ = f.unlock();
    }
    let Some(pid) = std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse::<u32>().ok()) else {
        // Just created, its owner is about to write its pid; unless it never
        // got to.
        return std::fs::metadata(path).and_then(|m| m.modified()).map(|t| t.elapsed().map_or(true, |d| d.as_secs() >= 10)).unwrap_or(false);
    };
    if let Ok(mut f) = File::options().read(true).write(true).open(owner_file(path)) {
        match f.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => return false,
            Ok(()) => {
                let mut last = String::new();
                let read = f.read_to_string(&mut last);
                let _ = f.unlock();
                if read.is_ok() && last.trim().parse() == Ok(pid) {
                    return true;
                }
            }
            Err(_) => {}
        }
    }
    // Made by a version before 0.1.6, or where files can't be locked. This
    // process doesn't have it, so its own pid was someone else's before.
    pid == std::process::id() || !pid_alive(pid)
}

/// Remove a lock whose process is gone. One process at a time: a second one
/// would remove the new lock of the first.
fn clear(path: &Path) -> Result<bool> {
    let guard = private_file().write(true).create(true).truncate(true).open(path.with_extension("lock-takeover"))?;
    // Where the disk can't lock files, go on without.
    let _ = guard.lock();
    let stale = left_behind(path);
    if stale {
        // The next owner may get the same pid.
        if let Ok(f) = File::options().write(true).open(owner_file(path)) {
            let _ = f.set_len(0);
        }
        let _ = std::fs::remove_file(path);
    }
    Ok(stale)
}

#[cfg(unix)]
pub(crate) fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: signal 0 only checks whether the process exists.
    let there = unsafe { libc::kill(pid, 0) } == 0;
    // Not allowed to signal it: it exists, as another user's.
    pid > 0 && (there || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

#[cfg(windows)]
pub(crate) fn pid_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    // SAFETY: plain calls; the handle is checked before use and closed once.
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            // That error means there is no such process. Any other (access
            // denied) means there is.
            return std::io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER);
        }
        // A process that ended counts as signalled.
        let ended = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
        CloseHandle(h);
        !ended
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn pid_alive(_: u32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process that runs until it's killed.
    fn other() -> std::process::Child {
        let mut c = if cfg!(windows) { std::process::Command::new("ping") } else { std::process::Command::new("sleep") };
        c.args(if cfg!(windows) { vec!["-n", "60", "127.0.0.1"] } else { vec!["60"] });
        c.stdout(std::process::Stdio::null()).spawn().unwrap()
    }

    #[test]
    fn tells_running_from_ended() {
        let mut c = other();
        let pid = c.id();
        assert!(pid_alive(std::process::id()) && pid_alive(pid));
        c.kill().unwrap();
        c.wait().unwrap();
        // `c` still holds a handle, so Windows still knows the pid.
        assert!(!pid_alive(pid));
        drop(c);
        assert!(!pid_alive(pid));
        assert!(!pid_alive(0) || cfg!(windows));
    }

    #[test]
    fn a_crashed_owner_doesnt_block() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hibernut.lock");
        let mut c = other();
        let pid = c.id().to_string();

        // Still running, and from a version that only wrote its pid.
        std::fs::write(&path, &pid).unwrap();
        assert!(FileLock::alone(&path).unwrap().is_none());
        // It crashed, and an unrelated program has its pid now.
        std::fs::write(owner_file(&path), &pid).unwrap();
        drop(FileLock::alone(&path).unwrap().expect("left behind"));
        assert!(!path.exists());
        assert_eq!(std::fs::read(owner_file(&path)).unwrap(), b"");

        // It ended, without an owner file.
        std::fs::write(&path, &pid).unwrap();
        c.kill().unwrap();
        c.wait().unwrap();
        drop(FileLock::alone(&path).unwrap().expect("left behind"));

        // This process has the pid the crashed one had.
        std::fs::write(&path, std::process::id().to_string()).unwrap();
        drop(FileLock::alone(&path).unwrap().expect("left behind"));
    }

    #[test]
    fn a_working_owner_is_respected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hibernut.lock");
        let first = FileLock::acquire(&path).unwrap();
        assert!(!left_behind(&path));
        // Even if its pid says nothing.
        let mut c = other();
        c.kill().unwrap();
        c.wait().unwrap();
        std::fs::write(&path, c.id().to_string()).unwrap();
        assert!(!left_behind(&path));

        // Taken twice here: released with the last one, in any order.
        assert!(FileLock::alone(&path).unwrap().is_none());
        let second = FileLock::acquire(&path).unwrap();
        drop(first);
        assert!(path.exists());
        drop(second);
        assert!(!path.exists());
        let alone = FileLock::alone(&path).unwrap().unwrap();
        // Then nobody else here gets it either, until it's done.
        assert!(FileLock::attempt(&path, true, true, true).unwrap().is_none());
        drop(alone);
        let mut ran = 0;
        let first = FileLock::acquire_then(&path, || {
            ran += 1;
            assert!(FileLock::attempt(&path, true, true, true).unwrap().is_none());
            Ok(())
        });
        let second = FileLock::acquire_then(&path, || unreachable!("not the first here"));
        assert!(first.is_ok() && second.is_ok());
        assert_eq!(ran, 1);
    }

    /// The disk was full, so the lock doesn't say whose it is.
    #[test]
    fn a_working_owner_without_a_pid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hibernut.lock");
        let lock = FileLock::acquire(&path).unwrap();
        let f = File::options().write(true).open(&path).unwrap();
        f.set_len(0).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(11)).unwrap();
        assert!(!left_behind(&path));
        drop(lock);
    }
}
