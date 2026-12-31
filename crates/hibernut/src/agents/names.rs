//! Which files are in the folders of sessions, remembered from scan to scan.
//!
//! Antigravity makes a folder for every step, so there can be 50,000 of them,
//! and listing them all takes five times as long as looking at every file in
//! them. A folder's own times tell whether a name in it came, went or changed,
//! so only folders where they differ are listed again. They tell nothing about
//! what is written into the files: those are looked at every time.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const FIRST_LINE: &str = "hibernut folders 1\n";

/// A folder that changed this recently isn't remembered: where times are
/// coarse, or another computer's, a second change could leave it looking the same.
const SETTLED_NS: i64 = 600 * 1_000_000_000;

/// Inode, size, and when it and its names last changed, in nanoseconds.
type Stamp = [i64; 4];

#[derive(Serialize, Deserialize)]
struct Folder {
    /// Below the folder where the walk began; "" for that one.
    rel: String,
    stamp: Stamp,
    /// In the order they were listed. One of a folder ends in `/`, one of a link in `//`.
    names: Vec<String>,
}

/// The names as one scan needs them. The default remembers nothing.
#[derive(Default)]
pub struct Names {
    file: Option<PathBuf>,
    /// Two lines for every folder where a walk began: its path, and the
    /// `Folder`s. They are only parsed when it is walked, by the thread that does.
    text: String,
    was: HashMap<PathBuf, Range<usize>>,
    /// How many were remembered, how many are new, and then all of them again.
    now: Mutex<HashMap<PathBuf, (usize, usize, String)>>,
}

impl Names {
    pub fn load(file: &Path) -> Names {
        let kept = std::fs::read(file).ok().and_then(|b| zstd::decode_all(&*b).ok()).and_then(|b| String::from_utf8(b).ok());
        let mut names = Names { file: Some(file.to_path_buf()), text: kept.filter(|t| t.starts_with(FIRST_LINE)).unwrap_or_default(), ..Default::default() };
        let mut at = FIRST_LINE.len();
        let mut lines = names.text.split_inclusive('\n').skip(1);
        while let (Some(path), Some(folders)) = (lines.next(), lines.next()) {
            at += path.len();
            if let Ok(path) = serde_json::from_str::<PathBuf>(path) {
                names.was.insert(path, at..at + folders.len());
            }
            at += folders.len();
        }
        names
    }

    /// Keep them for the next scan, if enough is new to be worth writing.
    /// If that fails, the next one only takes longer.
    pub fn save(self) {
        let Some(file) = &self.file else { return };
        let now = self.now.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (known, listed) = now.values().fold((0, 0), |sum, n| (sum.0 + n.0, sum.1 + n.1));
        // What a session that is gone had doesn't stay.
        if listed * 100 <= known && self.was.keys().all(|p| now.contains_key(p)) {
            return;
        }
        let mut text = FIRST_LINE.to_string();
        for (path, (_, listed, folders)) in &now {
            let folders = match self.was.get(path) {
                Some(r) if *listed == 0 => &self.text[r.clone()],
                _ => folders,
            };
            if let (Ok(path), false) = (serde_json::to_string(path), folders.is_empty()) {
                text.extend([&path, "\n", folders.trim_end(), "\n"]);
            }
        }
        // With a checksum: a file under a wrong name would be missed quietly.
        let pack = || -> std::io::Result<Vec<u8>> {
            let mut z = zstd::Encoder::new(vec![], 1)?;
            z.include_checksum(true)?;
            std::io::Write::write_all(&mut z, text.as_bytes())?;
            z.finish()
        };
        if let Ok(b) = pack() {
            let _ = crate::util::write_atomic(file, &b);
        }
    }

    /// Everything below `dir` except folders, and whether it is a link. Those to
    /// folders aren't followed.
    pub(crate) fn walk(&self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let mut files = vec![];
        let device = self.file.as_ref().and_then(|_| tells_changes(dir));
        let was: Vec<Folder> = self.was.get(dir).and_then(|r| serde_json::from_str(&self.text[r.clone()]).ok()).unwrap_or_default();
        let mut was: HashMap<String, Folder> = was.into_iter().map(|f| (f.rel.clone(), f)).collect();
        let known = was.len();
        let mut now: Vec<Folder> = vec![];
        let mut listed = 0;
        // Taken from the end, so what is in a folder comes before what is next to it.
        // `rel` is None below a name that isn't text: that can't be kept.
        let mut todo: Vec<(PathBuf, Option<String>, Is)> = vec![(dir.to_path_buf(), Some(String::new()), Is::Folder)];
        while let Some((path, rel, is)) = todo.pop() {
            if !matches!(is, Is::Folder) {
                files.push((path, matches!(is, Is::Link)));
                continue;
            }
            // Before listing it: if a name comes in between, it's listed again next time.
            let stamp = device.and_then(|d| stamp(&path, d));
            let same = rel.as_ref().and_then(|r| was.remove(r)).filter(|f| Some(f.stamp) == stamp);
            let (names, whole) = match &same {
                Some(f) => (f.names.iter().map(|n| parse(n)).collect(), true),
                None => list(&path),
            };
            let below = |name: &OsString| Some(format!("{}{}/", rel.as_deref()?, name.to_str()?));
            todo.extend(names.iter().rev().map(|(n, is)| (path.join(n), below(n), *is)));
            if same.is_some() {
                now.extend(same);
            } else if let (Some(rel), Some(stamp)) = (rel, stamp.filter(|s| whole && settled(s))) {
                let text: Option<Vec<String>> = names.iter().map(|(n, is)| Some(format!("{}{}", n.to_str()?, is.mark()))).collect();
                if let Some(names) = text {
                    now.push(Folder { rel, stamp, names });
                    listed += 1;
                }
            }
        }
        if self.file.is_some() {
            let folders = if listed > 0 { serde_json::to_string(&now).unwrap_or_default() } else { String::new() };
            self.now.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(dir.to_path_buf(), (known, listed, folders));
        }
        files
    }
}

#[derive(Clone, Copy)]
enum Is {
    Folder,
    Link,
    File,
}

impl Is {
    fn mark(self) -> &'static str {
        match self {
            Is::Folder => "/",
            Is::Link => "//",
            Is::File => "",
        }
    }
}

fn parse(name: &str) -> (OsString, Is) {
    let is = if name.ends_with("//") { Is::Link } else if name.ends_with('/') { Is::Folder } else { Is::File };
    (name.trim_end_matches('/').into(), is)
}

/// What is in a folder, and whether that is all. If not, it must not be
/// remembered: what kept it from being read may go without a trace in its times.
fn list(dir: &Path) -> (Vec<(OsString, Is)>, bool) {
    let one = |e: std::io::Result<std::fs::DirEntry>| {
        let e = e?;
        let t = e.file_type()?;
        Ok((e.file_name(), if t.is_dir() { Is::Folder } else if t.is_symlink() { Is::Link } else { Is::File }))
    };
    let all: Vec<std::io::Result<_>> = std::fs::read_dir(dir).map_or_else(|e| vec![Err(e)], |d| d.map(one).collect());
    let whole = all.iter().all(|e| e.is_ok());
    (all.into_iter().flatten().collect(), whole)
}

/// None for one on another device than `device`.
#[cfg(unix)]
fn stamp(dir: &Path, device: u64) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(dir).ok().filter(|m| m.is_dir() && m.dev() == device)?;
    let ns = |secs: i64, ns: i64| secs.saturating_mul(1_000_000_000).saturating_add(ns);
    Some([m.ino() as i64, m.size() as i64, ns(m.mtime(), m.mtime_nsec()), ns(m.ctime(), m.ctime_nsec())])
}

#[cfg(not(unix))]
fn stamp(_: &Path, _: u64) -> Option<Stamp> {
    None
}

fn settled(s: &Stamp) -> bool {
    s[2].max(s[3]) < crate::util::now_ms().saturating_mul(1_000_000) - SETTLED_NS
}

/// The device a folder is on, if it is of a kind where a folder's times surely
/// change with the names in it. They don't on every USB stick or network drive.
#[cfg(target_os = "macos")]
fn tells_changes(dir: &Path) -> Option<u64> {
    let fs = statfs(dir)?;
    let kind: Vec<u8> = fs.f_fstypename.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    [&b"apfs"[..], b"hfs"].contains(&&*kind).then(|| device(dir))?
}

#[cfg(target_os = "linux")]
fn tells_changes(dir: &Path) -> Option<u64> {
    // ext4, xfs, btrfs, f2fs, zfs, tmpfs
    [0xEF53, 0x5846_5342, 0x9123_683E, 0xF2F5_2010, 0x2FC1_2FC1, 0x0102_1994].contains(&(statfs(dir)?.f_type as u32)).then(|| device(dir))?
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn tells_changes(_: &Path) -> Option<u64> {
    None
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn device(dir: &Path) -> Option<u64> {
    std::fs::metadata(dir).ok().map(|m| std::os::unix::fs::MetadataExt::dev(&m))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn statfs(dir: &Path) -> Option<libc::statfs> {
    let path = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(dir.as_os_str())).ok()?;
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the path ends in 0, and `fs` is only read after the call filled it in.
    unsafe { (libc::statfs(path.as_ptr(), fs.as_mut_ptr()) == 0).then(|| fs.assume_init()) }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::fs;

    /// What a scan with these names finds, by the walk that lists everything.
    fn check(names: &Names, dir: &Path, about: &str) {
        let sorted = |mut v: Vec<(PathBuf, bool)>| {
            v.sort();
            v
        };
        assert_eq!(sorted(names.walk(dir)), sorted(Names::default().walk(dir)), "{about}");
    }

    /// As if nothing had changed for long: `SETTLED_NS` counts from now.
    fn settle(file: &Path, dir: &Path) {
        let names = Names::load(file);
        let folders: Vec<Folder> = walkdir::WalkDir::new(dir)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_dir())
            .map(|e| Folder {
                rel: e.path().strip_prefix(dir).unwrap().components().map(|c| format!("{}/", c.as_os_str().to_str().unwrap())).collect(),
                stamp: stamp(e.path(), device(dir).unwrap()).unwrap(),
                names: list(e.path()).0.iter().map(|(n, is)| format!("{}{}", n.to_str().unwrap(), is.mark())).collect(),
            })
            .collect();
        names.now.lock().unwrap().insert(dir.into(), (0, folders.len(), serde_json::to_string(&folders).unwrap()));
        names.save();
    }

    #[test]
    fn a_change_is_never_missed() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, file) = (tmp.path().join("brain/one"), tmp.path().join("folders"));
        for step in 0..20 {
            fs::create_dir_all(dir.join(format!("steps/{step}"))).unwrap();
            fs::write(dir.join(format!("steps/{step}/content.md")), "x").unwrap();
        }
        fs::create_dir_all(dir.join("empty")).unwrap();
        fs::write(dir.join("notes \"1\"\n.md"), "x").unwrap();
        std::os::unix::fs::symlink("steps", dir.join("link")).unwrap();
        // Too new to be remembered.
        let names = Names::load(&file);
        check(&names, &dir, "first");
        names.save();
        assert!(!file.exists());

        settle(&file, &dir);
        let known = |names: &Names| names.now.lock().unwrap()[&dir].1 == 0;
        let names = Names::load(&file);
        check(&names, &dir, "nothing changed");
        assert!(known(&names) && names.was.len() == 1);
        // It does go by what it remembers: this name isn't there.
        let text = fs::read(&file).map(|b| String::from_utf8(zstd::decode_all(&*b).unwrap()).unwrap()).unwrap();
        let other = text.replacen("content.md", "invented.md", 1);
        assert_ne!(text, other);
        let names = Names { text: other, file: Some(file.clone()), was: names.was, now: Default::default() };
        assert!(names.walk(&dir).iter().any(|f| f.0.ends_with("invented.md")));

        let changes: [(&str, &dyn Fn()); 8] = [
            ("a new file", &|| fs::write(dir.join("steps/3/more.md"), "x").unwrap()),
            ("a new folder", &|| {
                fs::create_dir(dir.join("steps/20")).unwrap();
                fs::write(dir.join("steps/20/content.md"), "x").unwrap();
            }),
            ("in an empty one", &|| fs::write(dir.join("empty/a"), "x").unwrap()),
            ("another name", &|| fs::rename(dir.join("steps/4/content.md"), dir.join("steps/4/other.md")).unwrap()),
            ("a removed file", &|| fs::remove_file(dir.join("steps/5/content.md")).unwrap()),
            ("a removed folder", &|| fs::remove_dir_all(dir.join("steps/6")).unwrap()),
            ("a file instead of a folder", &|| {
                fs::remove_dir_all(dir.join("steps/7")).unwrap();
                fs::write(dir.join("steps/7"), "x").unwrap();
            }),
            // Moved here from elsewhere, with older times than the one it replaces.
            ("another folder of that name", &|| {
                fs::rename(dir.join("steps/8"), tmp.path().join("aside")).unwrap();
                fs::rename(dir.join("steps/2"), dir.join("steps/8")).unwrap();
            }),
        ];
        for (about, change) in changes {
            settle(&file, &dir);
            change();
            let names = Names::load(&file);
            check(&names, &dir, about);
        }

        // Of a session that is gone nothing is kept.
        settle(&file, &dir);
        Names::load(&file).save();
        assert!(Names::load(&file).was.is_empty());
        // Nor is a damaged file a problem.
        fs::write(&file, "not zstd").unwrap();
        check(&Names::load(&file), &dir, "damaged");
        settle(&file, &dir);
        let whole = fs::read(&file).unwrap();
        for bit in 0..whole.len() * 8 {
            let mut b = whole.clone();
            b[bit / 8] ^= 1 << (bit % 8);
            fs::write(&file, b).unwrap();
            check(&Names::load(&file), &dir, "one bit is wrong");
        }
    }

    #[test]
    fn what_could_not_be_read_is_not_remembered() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!list(&tmp.path().join("missing")).1);
        assert!(list(tmp.path()).1);
    }
}
