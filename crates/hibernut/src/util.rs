use anyhow::Context as _;
use chrono::{DateTime, Datelike as _, Local};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Human-readable size, e.g. "38.2 MB", the same as `bytes` in app.js.
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    // What is rounded up to 1000 is 1 of the next unit.
    while v.round() >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    match (v * 10.0).round() / 10.0 {
        r if i > 0 && r < 100.0 => format!("{r:.1} {}", UNITS[i]),
        _ => format!("{} {}", v.round(), UNITS[i]),
    }
}

/// "2 小时前" / "2 h ago" style relative time, the same as `ago` in app.js.
/// Later than 30 days it's the date, which says more than "412 days ago".
pub fn ago(ms: i64) -> String {
    ago_from(ms, now_ms(), crate::i18n::zh())
}

fn ago_from(ms: i64, now: i64, zh: bool) -> String {
    let local = |ms| DateTime::from_timestamp_millis(ms).unwrap_or_default().with_timezone(&Local);
    let (at, today) = (local(ms), local(now));
    // Yesterday is the day before, not 24 to 48 hours ago.
    let days = (today.date_naive() - at.date_naive()).num_days();
    let min = (now - ms).div_euclid(60_000);
    let n = |n: i64, unit: [&str; 2]| format!("{n} {}", unit[usize::from(!zh)]);
    let s = |text: [&'static str; 2]| text[usize::from(!zh)];
    match days {
        // Another computer's clock may be a little ahead.
        _ if min < 1 && (days == 0 || min > -10) => s(["刚刚", "just now"]).into(),
        _ if (1..60).contains(&min) => n(min, ["分钟前", "min ago"]),
        0 => n(min / 60, ["小时前", "h ago"]),
        1 => s(["昨天", "yesterday"]).into(),
        2..=30 => n(days, ["天前", "days ago"]),
        _ if at.year() == today.year() => at.format(s(["%-m月%-d日", "%b %-d"])).to_string(),
        _ => at.format(s(["%Y年%-m月%-d日", "%b %-d, %Y"])).to_string(),
    }
}

/// Parse "7d", "12h", "30m", "2w" into milliseconds.
pub fn parse_duration_ms(s: &str) -> anyhow::Result<i64> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = num.parse().map_err(|_| anyhow::anyhow!("{}", crate::t!("无法识别时长 {s}，请用类似 7d、12h 的格式", "Invalid duration: {s}. Use a format like 7d or 12h.")))?;
    let mult = match unit {
        "" | "d" => 86_400_000,
        "h" => 3_600_000,
        "m" => 60_000,
        "w" => 7 * 86_400_000,
        _ => anyhow::bail!("{}", crate::t!("不支持时长单位 {unit}，可用 m、h、d、w", "Invalid duration unit: {unit}. Use m, h, d, or w.")),
    };
    n.checked_mul(mult).with_context(|| crate::t!("时长太长：{s}", "Duration too long: {s}"))
}

/// Days in milliseconds. A number from outside may be negative or absurd.
pub fn days_ms(days: i64) -> i64 {
    days.max(0).saturating_mul(86_400_000)
}

/// For every file hibernut makes for itself: only this user can read it, from
/// the first byte. Disks that know no such modes (exFAT, SMB) ignore it, and
/// so does Windows, where the user's folders are private already.
pub fn private_file() -> std::fs::OpenOptions {
    #[allow(unused_mut)]
    let mut o = std::fs::File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

/// Whether an AI tool started this. Claude Code, Codex and Antigravity each leave
/// a sign of their own, and some set `AI_AGENT`. Empty counts as not set.
pub fn run_by_ai() -> bool {
    ["AI_AGENT", "CLAUDECODE", "CODEX_THREAD_ID", "ANTIGRAVITY_CONVERSATION_ID"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

/// `create_dir_all`, but what it makes is only for this user.
pub fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(path)
}

/// Write a private file that must not exist yet, and create parent dirs.
pub fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        private_dir(parent)?;
    }
    let mut f = private_file().write(true).create_new(true).open(path)?;
    f.write_all(data).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

/// Write a private file atomically (temp file + rename) and create parent dirs.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    // A name of its own each time: threads here and other computers may be
    // writing the same file.
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}-{:08x}", std::process::id(), rand::random::<u32>()));
    let tmp = path.with_file_name(name);
    write_new(&tmp, data)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Wait until a file is on the disk itself. Only one that is lost is an error:
/// some network drives don't know how to do this, and are taken at their word.
pub fn sync_file(path: &Path) -> std::io::Result<()> {
    use std::io::ErrorKind::{QuotaExceeded, StorageFull};
    // Windows wants it open for writing.
    let f = std::fs::File::options().read(true).write(cfg!(windows)).open(path)?;
    let io_error = if cfg!(windows) { 1117 } else { 5 };
    match f.sync_all() {
        Err(e) if matches!(e.kind(), StorageFull | QuotaExceeded) || e.raw_os_error() == Some(io_error) => return Err(e),
        _ => {}
    }
    // Its name too.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// Truncate a string to at most `max` chars, adding an ellipsis.
pub fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// First line of text, collapsed.
pub fn one_line(s: &str, max: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&collapsed, max)
}

/// Display width (CJK and emoji count as 2 columns).
pub fn width(s: &str) -> usize {
    s.chars()
        .map(|c| match c as u32 {
            0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD => 2,
            _ => 1,
        })
        .sum()
}

/// On one line, clipped to a display width.
pub fn short(s: &str, w: usize) -> String {
    fit(s, w).trim_end().to_string()
}

/// Clip to a display width and pad with spaces to exactly that width.
pub fn fit(s: &str, w: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let s = one_line(s, 400);
    let total = width(&s);
    for c in s.chars() {
        let cw = width(c.encode_utf8(&mut [0; 4]));
        if total > w && used + cw > w - 1 {
            out.push('…');
            used += 1;
            break;
        }
        out.push(c);
        used += cw;
    }
    while used < w {
        out.push(' ');
        used += 1;
    }
    out
}

/// Free bytes on the disk holding `path` (None where we can't tell).
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        // SAFETY: statvfs fills the struct we pass; c is a valid C string.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        #[allow(clippy::unnecessary_cast)]
        Some(st.f_bavail as u64 * st.f_frsize as u64)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(folder: *const u16, for_me: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let name: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // SAFETY: the name ends in 0, `free` lives until the call returns, and
        // the other two may be null.
        let ok = unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0;
        ok.then_some(free)
    }
    #[cfg(not(any(unix, windows)))]
    None
}

/// Lower the current thread's CPU and disk priority, for scheduled work that
/// nobody is waiting on. Threads it spawns inherit the setting.
/// Threads for disk-bound work like walking session folders and parsing
/// transcripts: enough to be quick, few enough not to swamp the machine.
pub fn io_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(2).clamp(1, 4)
}

/// Map `f` over `items` on up to `threads` scoped threads, keeping order.
pub fn par_map<T: Send, R: Send>(items: Vec<T>, threads: usize, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let threads = threads.max(1).min(items.len().max(1));
    if threads <= 1 || items.len() < 64 {
        return items.into_iter().map(f).collect();
    }
    // Handed out a few at a time: some take a hundred times as long as others.
    let few = (items.len() / threads / 64).clamp(1, 64);
    let next = std::sync::Mutex::new(items.into_iter().enumerate());
    let (f, next) = (&f, &next);
    let bg = is_background();
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let work = move || {
            inherit_background(bg);
            let take = || Some(next.lock().unwrap().by_ref().take(few).collect::<Vec<_>>()).filter(|v| !v.is_empty());
            std::iter::from_fn(take).flatten().map(|(i, x)| (i, f(x))).collect::<Vec<_>>()
        };
        let handles: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        handles.into_iter().flat_map(|h| h.join().expect("worker panicked")).collect()
    });
    out.sort_unstable_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// The allocator both binaries use (`#[global_allocator]`).
pub use mimalloc::MiMalloc as Allocator;

/// Hand memory freed after a big job (like the first scan) back to the
/// system, so the app doesn't keep looking large while it sits idle.
pub fn release_memory() {
    // SAFETY: only frees memory that is no longer in use.
    unsafe { libmimalloc_sys::mi_collect(true) };
}

thread_local! {
    static BACKGROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether `background_thread` was called on this thread (new threads don't inherit it).
pub fn is_background() -> bool {
    BACKGROUND.with(|b| b.get())
}

/// For a worker thread: lower its priority if the thread that started it was lowered.
pub fn inherit_background(parent: bool) {
    if parent && !is_background() {
        background_thread();
    }
}

pub fn background_thread() {
    BACKGROUND.with(|b| b.set(true));
    // SAFETY: plain syscalls that only change the calling thread's priority.
    #[cfg(target_os = "macos")]
    unsafe {
        libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        // On Linux, PRIO_PROCESS with who = 0 applies to the calling thread.
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

/// Like `background_thread`, for work that takes hours and that someone waits
/// for. On a Mac that one keeps to the slow cores and made vectors at a third
/// of the speed; this gives way to what is being used, and is as fast as any
/// other thread if nothing is.
pub fn patient_thread() {
    #[cfg(target_os = "macos")]
    // SAFETY: only changes the calling thread's priority.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(not(target_os = "macos"))]
    background_thread();
}


/// `~/…` for paths under the home folder, for display.
pub fn tilde(p: &std::path::Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(rest) = p.strip_prefix(&home) {
            return format!("~/{}", rest.display());
        }
    }
    p.display().to_string()
}

/// Open a folder in Finder / Explorer / the file manager.
pub fn open_folder(p: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(p).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

/// Drives and network shares a backup could go to: external disks and
/// mounted NAS folders, not the system disk.
pub fn backup_volumes() -> Vec<(String, std::path::PathBuf)> {
    let mut out = vec![];
    #[cfg(target_os = "macos")]
    if let Ok(rd) = std::fs::read_dir("/Volumes") {
        for e in rd.flatten() {
            let p = e.path();
            // The system disk shows up here as a link to "/". Installer
            // images (an opened .dmg) are read-only and can't hold backups.
            if std::fs::canonicalize(&p).map(|c| c == Path::new("/")).unwrap_or(true) || read_only(&p) || not_for_people(&p) {
                continue;
            }
            out.push((e.file_name().to_string_lossy().to_string(), p));
        }
    }
    #[cfg(target_os = "windows")]
    {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
        for c in b'D'..=b'Z' {
            let d = format!("{}:", c as char);
            let p = std::path::PathBuf::from(format!("{d}\\"));
            if d != sys && p.exists() {
                out.push((d, p));
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let user = std::env::var("USER").unwrap_or_default();
        for base in [format!("/media/{user}"), format!("/run/media/{user}"), "/mnt".to_string()] {
            if let Ok(rd) = std::fs::read_dir(&base) {
                for e in rd.flatten() {
                    if e.path().is_dir() && !read_only(&e.path()) {
                        out.push((e.file_name().to_string_lossy().to_string(), e.path()));
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// A mounted volume that can't be written to (an opened disk image, a CD).
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
fn read_only(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return true };
    // SAFETY: statvfs fills the struct we pass; c is a valid C string.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return true;
    }
    let flags = st.f_flag as u64;
    flags & libc::ST_RDONLY as u64 != 0
}

/// A volume that the Finder doesn't show, such as the system's "Recovery". By
/// that mark and not by name: someone's own drive may have any name.
#[cfg(target_os = "macos")]
fn not_for_people(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return true };
    // SAFETY: statfs fills the struct we pass; c is a valid C string.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return true;
    }
    st.f_flags & libc::MNT_DONTBROWSE as u32 != 0
}

/// Which of these processes are running, and since when (ms); 0 if that can't
/// be told.
#[cfg(unix)]
pub fn running_since(pids: &[u32]) -> HashMap<u32, i64> {
    // One number that no process here can have makes `ps` refuse the whole list.
    let exists = |pid: &&u32| {
        // SAFETY: signal 0 only asks.
        i32::try_from(**pid).is_ok_and(|p| p > 0 && (unsafe { libc::kill(p, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)))
    };
    let mut running: HashMap<u32, i64> = pids.iter().filter(exists).map(|p| (*p, 0)).collect();
    if running.is_empty() {
        return running;
    }
    let list = running.keys().map(u32::to_string).collect::<Vec<_>>().join(",");
    let out = std::process::Command::new("ps").args(["-o", "pid=,etime=", "-p", &list]).env("LC_ALL", "C").stderr(std::process::Stdio::null()).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let now = now_ms();
    let line = |l: &str| {
        let (pid, age) = l.trim().split_once(char::is_whitespace)?;
        Some((pid.parse::<u32>().ok()?, now - elapsed_ms(age.trim())?))
    };
    // Small systems have no `ps`, or one that doesn't know these options.
    for (pid, since) in text.lines().filter_map(line) {
        running.entry(pid).and_modify(|s| *s = since);
    }
    running
}

/// How `ps` writes the age of a process: `[[days-]hours:]minutes:seconds`.
#[cfg(unix)]
fn elapsed_ms(s: &str) -> Option<i64> {
    let (days, time) = s.split_once('-').unwrap_or(("0", s));
    let secs = time.split(':').try_fold(0i64, |sum, part| Some(sum * 60 + part.parse::<i64>().ok()?))?;
    Some((days.parse::<i64>().ok()? * 86_400 + secs) * 1000)
}

/// Which of these processes are running, and since when (ms).
#[cfg(windows)]
pub fn running_since(pids: &[u32]) -> HashMap<u32, i64> {
    type Handle = *mut std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn WaitForSingleObject(process: Handle, ms: u32) -> u32;
        fn GetProcessTimes(process: Handle, created: *mut [u32; 2], exited: *mut [u32; 2], kernel: *mut [u32; 2], user: *mut [u32; 2]) -> i32;
        fn CloseHandle(process: Handle) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const TIMEOUT: u32 = 258;
    // From 1601 in steps of 100 ns to 1970 in ms.
    let ms = |[low, high]: [u32; 2]| (((high as u64) << 32 | low as u64) / 10_000) as i64 - 11_644_473_600_000;
    let since = |pid: u32| {
        // SAFETY: the handle is checked and closed here, and the four times are
        // FILETIMEs, two u32 each, that live until the call returns.
        unsafe {
            let p = OpenProcess(SYNCHRONIZE | QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return None;
            }
            let (mut created, mut other) = ([0u32; 2], [[0u32; 2]; 3]);
            let [exited, kernel, user] = &mut other;
            // One that has ended can still be opened while others hold on to it.
            let runs = WaitForSingleObject(p, 0) == TIMEOUT && GetProcessTimes(p, &mut created, exited, kernel, user) != 0;
            CloseHandle(p);
            runs.then(|| ms(created))
        }
    };
    pids.iter().filter_map(|pid| Some((*pid, since(*pid)?))).collect()
}

/// Ask for a folder with the system's own picker. None if cancelled or
/// there's no picker on this system.
pub fn pick_folder(prompt: &str) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let out = std::process::Command::new("osascript")
        .args(["-e", "activate", "-e", &format!("POSIX path of (choose folder with prompt \"{}\")", prompt.replace('"', "'"))])
        .output()
        .ok()?;
    #[cfg(target_os = "windows")]
    let out = {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '{}'; $d.ShowNewFolderButton = $true; if ($d.ShowDialog() -eq 'OK') {{ [Console]::OutputEncoding = [Text.Encoding]::UTF8; [Console]::Out.Write($d.SelectedPath) }}",
            prompt.replace('\'', "''")
        );
        std::process::Command::new("powershell").args(["-NoProfile", "-STA", "-Command", &script]).creation_flags(0x0800_0000).output().ok()?
    };
    #[cfg(target_os = "linux")]
    let out = std::process::Command::new("zenity").args(["--file-selection", "--directory", "--title", prompt]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let s = if s.len() > 1 { s.trim_end_matches('/').to_string() } else { s };
    (out.status.success() && !s.is_empty()).then(|| std::path::PathBuf::from(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_is_known() {
        let tmp = tempfile::tempdir().unwrap();
        // Also for a folder that isn't there yet.
        for p in [tmp.path().to_path_buf(), tmp.path().join("not/yet")] {
            assert!(free_space(&p).is_some_and(|n| n > 1_000_000 && n < 1 << 60), "{:?}", free_space(&p));
        }
    }

    #[test]
    fn a_process_runs_until_it_ends() {
        let started = now_ms();
        let mut c = if cfg!(windows) { std::process::Command::new("ping") } else { std::process::Command::new("sleep") };
        let mut child = c.args(if cfg!(windows) { &["-n", "60", "127.0.0.1"][..] } else { &["60"] }).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (pid, me) = (child.id(), std::process::id());
        let r = running_since(&[pid, me, 999_999_999]);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(r.len(), 2, "{r:?}");
        assert!((r[&pid] - started).abs() < 30_000 && r[&me] <= r[&pid] + 1000, "{r:?}, {started}");
        assert!(!running_since(&[pid, me]).contains_key(&pid));
    }

    /// Against what `mount` says of the volumes of this Mac: the system disk is
    /// one to see, the volumes it comes with are not.
    #[cfg(target_os = "macos")]
    #[test]
    fn volumes_the_finder_hides_are_not_offered() {
        let out = std::process::Command::new("/sbin/mount").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        // "/dev/disk3s6 on /System/Volumes/VM (apfs, local, nobrowse)"
        let disks: Vec<(&Path, bool)> = text
            .lines()
            .filter(|l| l.starts_with("/dev/"))
            .filter_map(|l| {
                let (at, how) = l.split_once(" on ")?.1.rsplit_once(" (")?;
                Some((Path::new(at), how.trim_end_matches(')').split(", ").any(|f| f == "nobrowse")))
            })
            .collect();
        assert!(disks.contains(&(Path::new("/"), false)), "{text}");
        let offered = backup_volumes();
        for (at, hidden) in disks {
            assert_eq!(not_for_people(at), hidden, "{}", at.display());
            assert!(!hidden || offered.iter().all(|v| v.1 != at), "{} is offered", at.display());
        }
        assert!(not_for_people(Path::new("/Volumes/there is no such volume")));
    }

    #[cfg(unix)]
    #[test]
    fn ages_as_ps_writes_them() {
        let min = 60_000;
        assert_eq!(elapsed_ms("00:07"), Some(7000));
        assert_eq!(elapsed_ms("02:00:00"), Some(120 * min));
        assert_eq!(elapsed_ms("03-01:00:00"), Some(73 * 60 * min));
        assert_eq!(elapsed_ms("ELAPSED"), None);
    }
    #[test]
    fn durations() {
        assert_eq!(parse_duration_ms("7d").unwrap(), 7 * 86_400_000);
        assert!(parse_duration_ms("99999999999999d").is_err());
        assert_eq!((days_ms(2), days_ms(-1), days_ms(i64::MAX)), (2 * 86_400_000, 0, i64::MAX));
        assert_eq!(parse_duration_ms("12h").unwrap(), 12 * 3_600_000);
        assert!(parse_duration_ms("x").is_err());
    }
    #[test]
    fn bytes() {
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(38_200_000), "38.2 MB");
        assert_eq!((human_bytes(0), human_bytes(1000), human_bytes(1_250)), ("0 B".into(), "1.0 KB".into(), "1.3 KB".into()));
        // Never "1000 KB" nor "100.0 KB", in any unit.
        for (i, (unit, next)) in [("KB", "MB"), ("MB", "GB"), ("GB", "TB")].into_iter().enumerate() {
            let k = 1000u64.pow(i as u32 + 1);
            assert_eq!(human_bytes(k * 999 + k / 10 * 4), format!("999 {unit}"));
            assert_eq!(human_bytes(k * 999 + k / 2), format!("1.0 {next}"));
            assert_eq!(human_bytes(k * 1000 - 1), format!("1.0 {next}"));
            assert_eq!(human_bytes(k * 1000), format!("1.0 {next}"));
            assert_eq!(human_bytes(k * 99 + k / 100 * 94), format!("99.9 {unit}"));
            assert_eq!(human_bytes(k * 99 + k / 100 * 95), format!("100 {unit}"));
        }
        assert_eq!(human_bytes(999_500_000_000_000), "1000 TB");
    }

    #[test]
    fn how_long_ago() {
        use chrono::TimeZone as _;
        let at = |y, m, d, h, min| Local.with_ymd_and_hms(y, m, d, h, min, 0).unwrap().timestamp_millis();
        let now = at(2027, 3, 10, 0, 30);
        for (ms, zh, en) in [
            (now, "刚刚", "just now"),
            (now - 59_999, "刚刚", "just now"),
            (now - 60_000, "1 分钟前", "1 min ago"),
            // Across midnight the minutes still say more.
            (at(2027, 3, 9, 23, 31), "59 分钟前", "59 min ago"),
            (at(2027, 3, 9, 23, 30), "昨天", "yesterday"),
            (at(2027, 3, 9, 0, 0), "昨天", "yesterday"),
            (at(2027, 3, 8, 23, 59), "2 天前", "2 days ago"),
            (at(2027, 2, 8, 12, 0), "30 天前", "30 days ago"),
            (at(2027, 2, 7, 23, 59), "2月7日", "Feb 7"),
            (at(2027, 1, 1, 0, 0), "1月1日", "Jan 1"),
            (at(2026, 12, 31, 23, 59), "2026年12月31日", "Dec 31, 2026"),
            // To come: a clock that is ahead, and a date that is wrong.
            (now + 5_000, "刚刚", "just now"),
            (at(2027, 3, 10, 9, 0), "刚刚", "just now"),
            (at(2027, 3, 11, 0, 0), "3月11日", "Mar 11"),
            (at(2028, 1, 2, 0, 0), "2028年1月2日", "Jan 2, 2028"),
        ] {
            assert_eq!((ago_from(ms, now, true).as_str(), ago_from(ms, now, false).as_str()), (zh, en));
        }
        let late = at(2027, 3, 10, 23, 30);
        assert_eq!((ago_from(at(2027, 3, 10, 0, 0), late, false), ago_from(at(2027, 3, 9, 23, 59), late, false)), ("23 h ago".into(), "yesterday".into()));
        // Within 30 days it stays a number of days, also over new year.
        assert_eq!(ago_from(at(2026, 12, 20, 12, 0), at(2027, 1, 2, 12, 0), false), "13 days ago");
    }

    #[test]
    fn titles_fit_their_column() {
        let (zh, en) = ("把旧的支付服务换成新的".repeat(11), "Migrate the whole checkout ".repeat(5));
        for t in [zh.as_str(), en.as_str(), "短", ""] {
            assert_eq!(width(&fit(t, 40)), 40, "{t}");
            assert!(width(&short(t, 40)) <= 40 && !short(t, 40).ends_with(' '), "{t}");
        }
        assert!(short(&zh, 40).ends_with('…') && short(&en, 40).ends_with('…'));
    }

    #[test]
    fn par_map_keeps_order() {
        let v: Vec<u32> = (0..1000).collect();
        let out = super::par_map(v.clone(), 4, |x| x * 2);
        assert_eq!(out, v.iter().map(|x| x * 2).collect::<Vec<_>>());
        assert!(super::par_map(Vec::<u32>::new(), 4, |x| x).is_empty());
    }
}
