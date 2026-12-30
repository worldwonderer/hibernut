//! Moving a session's project path to another folder when it is restored.

/// `C:\x`, `C:/x` or `\\server\share`: separators may be either slash there,
/// and letter case doesn't matter.
fn is_windows(p: &str) -> bool {
    let b = p.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b.get(2).is_none_or(|c| matches!(c, b'/' | b'\\'));
    drive || p.starts_with(r"\\")
}

/// `path` with its start `from` replaced by `to`. None if it's neither `from`
/// nor inside it: `/a/bc` is not inside `/a/b`.
pub fn map_path(path: &str, from: &str, to: &str) -> Option<String> {
    let win = is_windows(path);
    let sep = move |c: char| c == '/' || (win && c == '\\');
    if from.trim().is_empty() || path.is_empty() {
        return None;
    }
    let mut left = path.chars();
    for c in from.trim_end_matches(sep).chars() {
        let p = left.next()?;
        let same = p == c || (win && ((sep(c) && sep(p)) || p.to_lowercase().eq(c.to_lowercase())));
        if !same {
            return None;
        }
    }
    let left = left.as_str();
    if !left.is_empty() && !left.starts_with(sep) {
        return None;
    }
    let tail = left.trim_start_matches(sep);
    let to_win = is_windows(to);
    let to_sep = if to_win && (to.contains('\\') || !to.contains('/')) { '\\' } else { '/' };
    let base = to.trim_end_matches(|c| c == '/' || (to_win && c == '\\'));
    if tail.is_empty() && !base.is_empty() && !base.ends_with(':') {
        return Some(base.to_string());
    }
    // The other computer may write its paths differently.
    let tail = if win || to_win { tail.replace(sep, &to_sep.to_string()) } else { tail.to_string() };
    Some(format!("{base}{to_sep}{tail}"))
}

/// Re-point every `"cwd":"…"` in a line of JSON. Works on the text rather than
/// a parsed value, so everything else in the line stays byte for byte.
pub fn rewrite_cwd(line: &str, from: &str, to: &str) -> String {
    const KEY: &str = "\"cwd\":";
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(KEY) {
        let value = at + KEY.len();
        let value = value + (rest.len() - value - rest[value..].trim_start_matches(' ').len());
        let Some(end) = string_end(&rest[value..]) else {
            out.push_str(&rest[..value]);
            rest = &rest[value..];
            continue;
        };
        out.push_str(&rest[..value]);
        let raw = &rest[value..value + end];
        // Paths are escaped in there (Windows backslashes).
        let mapped = serde_json::from_str::<String>(raw).ok().and_then(|p| map_path(&p, from, to)).and_then(|p| serde_json::to_string(&p).ok());
        out.push_str(mapped.as_deref().unwrap_or(raw));
        rest = &rest[value + end..];
    }
    out.push_str(rest);
    out
}

/// Length of the JSON string `s` starts with, quotes included.
fn string_end(s: &str) -> Option<usize> {
    let mut escaped = false;
    if !s.starts_with('"') {
        return None;
    }
    for (i, b) in s.bytes().enumerate().skip(1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some(i + 1),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_folders_match() {
        let m = |p, f, t| map_path(p, f, t);
        assert_eq!(m("/a/b/c", "/a/b", "/x").as_deref(), Some("/x/c"));
        assert_eq!(m("/a/b", "/a/b/", "/x/").as_deref(), Some("/x"));
        assert_eq!(m("/a/bc", "/a/b", "/x"), None);
        assert_eq!(m("/A/b", "/a/b", "/x"), None);
        assert_eq!(m("/a", "/a/b", "/x"), None);
        assert_eq!(m("/a/b", "/", "/x").as_deref(), Some("/x/a/b"));
        assert_eq!(m("/a/b", "/a/b", "/").as_deref(), Some("/"));
        assert_eq!(m("/a/b", "", "/x"), None);
        // A backslash is an ordinary character in a Unix name.
        assert_eq!(m(r"/a/b\c", "/a/b", "/x"), None);
    }

    #[test]
    fn windows_paths_match_like_windows_does() {
        let m = |p, f, t| map_path(p, f, t);
        assert_eq!(m(r"C:\Users\Me\app\sub", r"c:/users/me/app/", r"D:\work").as_deref(), Some(r"D:\work\sub"));
        assert_eq!(m(r"C:\Users\Me\app2", r"C:\Users\Me\app", r"D:\work"), None);
        assert_eq!(m(r"C:\app\a\b", r"C:\app", "/home/me/app").as_deref(), Some("/home/me/app/a/b"));
        assert_eq!(m("/home/me/app/a/b", "/home/me/app", r"D:\app").as_deref(), Some(r"D:\app\a\b"));
        assert_eq!(m(r"\\nas\share\app", r"\\NAS\share", r"C:\").as_deref(), Some(r"C:\app"));
        assert_eq!(m(r"C:\app", r"C:\app", r"D:\").as_deref(), Some(r"D:\"));
    }

    #[test]
    fn cwd_is_rewritten_only_where_it_belongs() {
        let line = r#"{"cwd":"/a/b","x":{"cwd": "/a/b/c"},"y":"/a/b","z":{"cwd":"/a/bc"},"t":"say \"cwd\":\"/a/b\""}"#;
        let want = r#"{"cwd":"/n","x":{"cwd": "/n/c"},"y":"/a/b","z":{"cwd":"/a/bc"},"t":"say \"cwd\":\"/a/b\""}"#;
        assert_eq!(rewrite_cwd(line, "/a/b", "/n"), want);
        assert_eq!(rewrite_cwd(r#"{"cwd":"C:\\a\\b"}"#, r"c:\a", r"D:\x y"), r#"{"cwd":"D:\\x y\\b"}"#);
        for odd in [r#"{"cwd":null}"#, r#"{"cwd":"/a/b"#, r#""cwd":"#, "", "中文 \"cwd\":\"/a/中\""] {
            assert_eq!(rewrite_cwd(odd, "/a/b", "/n"), odd);
        }
    }
}
