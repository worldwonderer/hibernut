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

/// Human-readable size, e.g. "38.2 MB".
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", n)
    } else {
        format!("{:.1} {}", v, UNITS[i])
    }
}

/// "2 小时前" / "2 h ago" style relative time.
pub fn ago(ms: i64) -> String {
    let secs = ((now_ms() - ms) / 1000).max(0);
    let (m, h, d) = (secs / 60, secs / 3600, secs / 86400);
    if secs < 60 {
        crate::t!("刚刚", "just now")
    } else if m < 60 {
        crate::t!("{} 分钟前", "{} min ago", m)
    } else if h < 24 {
        crate::t!("{} 小时前", "{} h ago", h)
    } else if d == 1 {
        crate::t!("昨天", "yesterday")
    } else {
        crate::t!("{} 天前", "{} days ago", d)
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
    Ok(n * mult)
}

/// Write a file atomically (temp file + rename) and create parent dirs.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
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
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut p = path;
        while !p.exists() {
            p = p.parent()?;
        }
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        // SAFETY: statvfs fills the struct we pass; c is a valid C string.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        #[allow(clippy::unnecessary_cast)]
        Some(st.f_bavail as u64 * st.f_frsize as u64)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Lower the current thread's CPU and disk priority, for scheduled work that
/// nobody is waiting on. Threads it spawns inherit the setting.
pub fn background_thread() {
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


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durations() {
        assert_eq!(parse_duration_ms("7d").unwrap(), 7 * 86_400_000);
        assert_eq!(parse_duration_ms("12h").unwrap(), 12 * 3_600_000);
        assert!(parse_duration_ms("x").is_err());
    }
    #[test]
    fn bytes() {
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(38_200_000), "38.2 MB");
    }
}
