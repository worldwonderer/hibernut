//! Masking secrets in session text: before it goes into the search index, and
//! before it is shown, handed to an AI (MCP) or exported.
//!
//! One scanner finds where the secret values are (`spans`); everything else is
//! built on it: `mask` replaces them with `***` and keeps the name in front, so
//! `AUTH_SECRET` can still be searched for, and `clip` never ends in the middle
//! of one, so what is left of it can't slip past a later `mask`.
//!
//! It works left to right and never looks at the same bytes more than a few
//! times, because transcripts can be tens of MB.

use regex::Regex;
use std::sync::OnceLock;

pub const MASK: &str = "***";

/// How far past a cut `clip` looks for the rest of a secret.
pub const LOOKAHEAD: usize = 1024;
/// And how far back for its start (a private key block is 1.5–4 KB).
pub const LOOKBACK: usize = 8192;
/// Enough of a value to tell what it is. A secret is then followed to its end.
const VALUE: usize = 1024;

// ------------------------------------------------------------------ API

/// Replace secret values with `***`. Doing it twice changes nothing more.
pub fn mask(text: &str) -> String {
    let mut out = text.to_string();
    // One secret may have hidden the next from view: go on until nothing is
    // left. Text without any is only read once.
    for _ in 0..4 {
        let found = spans(&out);
        if found.is_empty() {
            break;
        }
        let mut masked = String::with_capacity(out.len());
        let mut at = 0;
        for (start, end) in found {
            masked.push_str(&out[at..start]);
            masked.push_str(MASK);
            at = end;
        }
        masked.push_str(&out[at..]);
        out = masked;
    }
    out
}

/// Remove inline base64 images and other huge blobs.
pub fn strip_blobs(text: &str) -> String {
    strip_blobs_with(text, crate::i18n::s("[已省略二进制内容]", "[binary content omitted]"))
}

/// What the index and recall packs store: the same in every language.
pub fn sanitize_indexed(text: &str) -> String {
    mask(&strip_blobs_with(text, "[binary content omitted]"))
}

/// Session text on its way out: blobs dropped, and secrets masked if `hide`
/// (the "mask secrets" setting). Clip only what this returns.
pub fn for_output(text: &str, hide: bool) -> String {
    let t = strip_blobs(text);
    if hide {
        mask(&t)
    } else {
        t
    }
}

/// `util::clip` that drops a secret at the cut instead of keeping part of it,
/// which nothing would recognize as a secret afterwards.
pub fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.len() <= max || text.chars().nth(max).is_none() {
        return text.to_string();
    }
    clip_long(text, max)
}

/// `clip` for text known to be longer than `max` chars. Only reads the first
/// `max + LOOKAHEAD` of them, so a prefix that long gives the same result.
pub fn clip_long(text: &str, max: usize) -> String {
    let cut = text.char_indices().nth(max).map(|(i, _)| i).unwrap_or(text.len());
    format!("{}…", cut_at(text, cut))
}

/// The first `cut` bytes at most, without part of a secret at the end.
pub fn cut_at(text: &str, mut cut: usize) -> &str {
    if cut >= text.len() {
        return text;
    }
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let end = cut + text[cut..].char_indices().nth(LOOKAHEAD).map(|(i, _)| i).unwrap_or(text.len() - cut);
    let mut from = cut.saturating_sub(LOOKBACK);
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    let whole = spans(&text[from..end]);
    if let Some((s, _)) = whole.iter().find(|(s, e)| from + s < cut && from + e > cut) {
        cut = from + s;
    }
    // One right before the cut may have lost what gives it away, like the `@`
    // after a password in a link.
    while let Some((s, _)) = whole.iter().rev().find(|(s, _)| from + s < cut).filter(|_| !whole.is_empty()) {
        let kept = spans(&format!("{}…", &text[from..cut]));
        if kept.iter().any(|(ks, ke)| ks <= s && ke > s) {
            break;
        }
        cut = from + s;
    }
    &text[..cut]
}

/// The end of a text from byte `from` on, without part of a secret at its
/// start, nor one whose name was cut off, nor the rest of a blob.
pub fn cut_from(text: &str, mut from: usize) -> &str {
    const BLOB: usize = 800;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let b = text.as_bytes();
    let before = b[..from].iter().rev().take(BLOB).take_while(|c| is_b64(**c)).count();
    let after = b[from..].iter().take_while(|c| is_b64(**c)).count();
    if before > 0 && before + after >= BLOB {
        from += after;
    }
    let mut back = from.saturating_sub(LOOKBACK);
    while !text.is_char_boundary(back) {
        back -= 1;
    }
    let whole = spans(&text[back..]);
    loop {
        let kept = spans(&text[from..]);
        let lost = whole.iter().map(|(s, e)| (back + s, back + e)).find(|&(s, e)| e > from && !kept.iter().any(|(ks, ke)| from + ks <= s && from + ke >= e));
        match lost {
            Some((_, end)) => from = end,
            None => return &text[from..],
        }
    }
}

/// `util::one_line`, cut like `clip`.
pub fn one_line(text: &str, max: usize) -> String {
    clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// The start of a text on one line, masked: titles and previews, which only
/// ever go into the index.
pub fn headline(text: &str, max: usize) -> String {
    let mut line = String::new();
    let mut chars = 0;
    for w in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(w);
        chars += w.chars().count() + 1;
        if chars > max + LOOKAHEAD {
            break;
        }
    }
    clip(&mask(&line), max)
}

fn strip_blobs_with(text: &str, placeholder: &str) -> String {
    const MIN: usize = 800;
    // One that says it is data: tool output is clipped to less than MIN.
    const MIN_DATA_URI: usize = 64;
    let b = text.as_bytes();
    if b.len() < MIN_DATA_URI {
        return text.to_string();
    }
    let mut out = String::new();
    let (mut at, mut i) = (0, 0);
    while i < b.len() {
        if !is_b64(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        // `=` only ends base64: the one in `TOKEN=` belongs to the name.
        while i < b.len() && is_b64(b[i]) && b[i] != b'=' {
            i += 1;
        }
        while i < b.len() && b[i] == b'=' {
            i += 1;
        }
        if i - start < MIN_DATA_URI {
            continue;
        }
        let from = data_uri_start(text, start);
        if i - start >= MIN || from < start {
            out.push_str(&text[at..from.max(at)]);
            out.push_str(placeholder);
            at = i;
        }
    }
    if at == 0 {
        return text.to_string();
    }
    out.push_str(&text[at..]);
    out
}

/// Where the `data:image/png;base64,` right before `blob` starts, if there is one.
fn data_uri_start(text: &str, blob: usize) -> usize {
    let b = text.as_bytes();
    let Some(head) = b[..blob].strip_suffix(b";base64,") else { return blob };
    let from = head.len().saturating_sub(100);
    let Some(p) = (from..head.len()).rev().find(|&p| head[p..].starts_with(b"data:")) else { return blob };
    let mime = &head[p + 5..];
    let ok = mime.contains(&b'/') && mime.iter().all(|c| c.is_ascii_alphanumeric() || b"/.+-".contains(c));
    if ok { p } else { blob }
}

// ------------------------------------------------------------------ Finding them

/// Byte ranges of secret values, in order and without overlaps.
pub fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = vec![];
    private_key_blocks(text, &mut out);
    provider_tokens(text, &mut out);
    recovery_keys(text, &mut out);
    url_passwords(text, &mut out);
    auth_schemes(text, &mut out);
    command_passwords(text, &mut out);
    named_values(text, &mut out);
    accounts(text, &mut out);
    out.retain(|(s, e)| s < e);
    out.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(out.len());
    for (s, e) in out {
        match merged.last_mut() {
            Some(l) if s <= l.1 => l.1 = l.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

fn is_b64(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=')
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

/// Nothing before `at` that would make it the middle of a longer word. In JSON
/// inside JSON a line break is written `\n`: that `n` isn't part of the word.
fn starts_word(b: &[u8], at: usize) -> bool {
    at == 0 || !b[at - 1].is_ascii_alphanumeric() || (at >= 2 && b[at - 2] == b'\\' && matches!(b[at - 1], b'n' | b'r' | b't'))
}

fn private_key_blocks(text: &str, out: &mut Vec<(usize, usize)>) {
    static BEGIN: OnceLock<Regex> = OnceLock::new();
    let begin = re(&BEGIN, r"-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY(?: BLOCK)?-----");
    let b = text.as_bytes();
    let (mut at, mut no_end) = (0, false);
    while let Some(m) = begin.find_at(text, at) {
        let end = if no_end { None } else { text[m.end()..].find("-----END ").map(|i| m.end() + i) };
        no_end |= end.is_none();
        // Another block starting first means this one was cut short.
        let end = end.filter(|&e| !text[m.end()..e].contains("-----BEGIN "));
        at = match end {
            Some(e) => text[e + 9..].find("-----").map(|i| e + 9 + i + 5).filter(|&x| x - e < 80).unwrap_or(e + 9),
            None => {
                // Cut short: take the lines of base64 that follow.
                let (mut i, mut last) = (m.end(), m.end());
                loop {
                    while i < b.len() && (b[i].is_ascii_whitespace() || matches!(b[i], b'\\' | b'"' | b'\'' | b'+')) {
                        // `\n` spelled out
                        i += if b[i] == b'\\' && matches!(b.get(i + 1), Some(b'n' | b'r')) { 2 } else { 1 };
                    }
                    let start = i;
                    while i < b.len() && is_b64(b[i]) {
                        i += 1;
                    }
                    if i - start < 16 {
                        break last;
                    }
                    last = i;
                }
            }
        };
        out.push((m.start(), at));
    }
}

/// Tokens recognizable by the prefix their provider gives them. The pattern
/// matches the shortest valid start; the rest is taken from there.
fn provider_tokens(text: &str, out: &mut Vec<(usize, usize)>) {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = re(
        &P,
        concat!(
            r"(?-u)(?:sk-(?:ant|proj|live|test|svcacct|admin|or)-[A-Za-z0-9_\-]{8}|sk-[A-Za-z0-9_\-]{16}|[sr]k_(?:live|test)_[A-Za-z0-9]{10}",
            r"|whsec_[A-Za-z0-9+/=]{16}|gh[pousr]_[A-Za-z0-9]{12}|github_pat_[A-Za-z0-9_]{16}|gl(?:pat|dt|rt|cbt|ptt|soat)-[A-Za-z0-9_\-]{12}",
            r"|xox[abeoprs][-.][A-Za-z0-9\-]{10}|xapp-[0-9]-[A-Za-z0-9\-]{10}|A[KS]IA[0-9A-Z]{16}|AIza[0-9A-Za-z_\-]{24}|ya29\.[0-9A-Za-z_\-]{16}",
            r"|(?i:AGE-SECRET-KEY-1)[0-9A-Za-z]{16}|eyJ[A-Za-z0-9_\-]{16}|npm_[A-Za-z0-9]{20}|hf_[A-Za-z0-9]{20}|gsk_[A-Za-z0-9]{20}|xai-[A-Za-z0-9]{20}",
            r"|r8_[A-Za-z0-9]{20}|pplx-[A-Za-z0-9]{20}|tvly-[A-Za-z0-9\-]{16}|pypi-[A-Za-z0-9_\-]{16}|do[opr]_v1_[a-f0-9]{32}|shp(?:at|ca|pa|ss)_[a-fA-F0-9]{24}",
            r"|sq0[a-z]{3}-[A-Za-z0-9_\-]{16}|SG\.[A-Za-z0-9_\-]{16}|lin_api_[A-Za-z0-9]{20}|ntn_[A-Za-z0-9]{20}|secret_[A-Za-z0-9]{40}|figd_[A-Za-z0-9_\-]{20}",
            r"|dckr_pat_[A-Za-z0-9_\-]{16}|dapi[a-f0-9]{32}|ATATT3[A-Za-z0-9_\-]{20}|key-[a-f0-9]{32}|SK[a-f0-9]{32}|sntrys_[A-Za-z0-9+/=_]{20}|nvapi-[A-Za-z0-9_\-]{20}",
            r"|PMAK-[a-f0-9\-]{20}|rubygems_[a-f0-9]{20}|hooks\.slack\.com/services/[A-Za-z0-9/]{16}|/api/webhooks/[0-9]{8,24}/[A-Za-z0-9_\-]{20}|[0-9]{8,10}:AA[A-Za-z0-9_\-]{33})",
        ),
    );
    let b = text.as_bytes();
    let mut at = 0;
    while let Some(m) = p.find_at(text, at) {
        let s = m.as_str();
        at = m.start() + 1;
        // Distinctive enough even when glued to something else.
        let distinct = ["sk-ant-", "sk-proj-", "ghp_", "gho_", "ghs_", "ghu_", "ghr_", "github_pat_", "hooks.", "/api/"].iter().any(|p| s.starts_with(p));
        if !distinct && !starts_word(b, m.start()) {
            continue;
        }
        let dots = s.starts_with("eyJ") || s.starts_with("ya29.") || s.starts_with("SG.") || s.starts_with("xox");
        let mut end = m.end();
        while end < b.len() && (is_word(b[end]) || (matches!(b[end], b'.' | b'+' | b'/' | b'=') && dots && b.get(end + 1).is_some_and(|&c| is_word(c) || c == b'.'))) {
            end += 1;
        }
        let whole = &text[m.start()..end];
        let ok = if s.starts_with("AKIA") || s.starts_with("ASIA") {
            end == m.end()
        } else if ["sk-ant-", "sk-proj-", "sk-svcacct-", "sk-or-", "sk-live-", "sk-test-", "sk-admin-"].iter().any(|p| s.starts_with(p)) {
            true
        } else if s.starts_with("sk-") {
            // Not `sk-toggleable__content-arrow`.
            whole[3..].split(['-', '_']).any(|seg| seg.len() >= 8 && has_digit(seg) && has_alpha(seg))
        } else {
            has_digit(whole) || whole.len() >= 40
        };
        if !ok {
            at = end;
            continue;
        }
        let start = match s {
            _ if s.starts_with("hooks.") => m.start() + "hooks.slack.com/services/".len(),
            _ if s.starts_with("/api/") => m.start() + "/api/webhooks/".len(),
            _ => m.start(),
        };
        if s.starts_with("hooks.") {
            while end < b.len() && (is_word(b[end]) || b[end] == b'/') {
                end += 1;
            }
        }
        out.push((start, end));
        at = end;
    }
}

/// An age key as `hibernut key show` prints it: in blocks with spaces between
/// them, which may also be wrapped. It has 58 characters after the 1.
fn recovery_keys(text: &str, out: &mut Vec<(usize, usize)>) {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = re(&P, r"AGE-SECRET-KEY-1[02-9AC-HJ-NP-Z]{7}(?:(?:\\[nrt]|[\s>|│*`]){0,12}[02-9AC-HJ-NP-Z]){1,51}");
    out.extend(p.find_iter(text).map(|m| (m.start(), m.end())));
}

/// `scheme://user:password@host`: the password, or a token used as the user.
fn url_passwords(text: &str, out: &mut Vec<(usize, usize)>) {
    let b = text.as_bytes();
    let mut seen = 0;
    for (i, _) in text.match_indices("://") {
        let start = i + 3;
        if start < seen {
            continue;
        }
        let ends = |c: u8| c.is_ascii_whitespace() || matches!(c, b'"' | b'\'' | b'`' | b'<' | b'>' | b'\\' | b'|');
        let mut stop = start;
        while stop < b.len() && stop - start < 2048 && !ends(b[stop]) {
            stop += 1;
        }
        let all = &b[start..stop];
        let authority = all.iter().position(|c| matches!(c, b'/' | b'?' | b'#')).unwrap_or(all.len());
        let mut at = all[..authority].iter().rposition(|&c| c == b'@');
        // Databases are often given passwords with an unescaped `/` or `#`,
        // but `redis://localhost:6379/0?tag=a@b` has none.
        let scheme = b[..i].iter().rposition(|c| !(c.is_ascii_alphanumeric() || *c == b'+')).map(|p| p + 1).unwrap_or(0).max(i.saturating_sub(24));
        if ["postgres", "mysql", "mariadb", "mongodb", "redis", "amqp", "mssql", "sqlserver", "clickhouse"].iter().any(|s| b[scheme..i].starts_with(s.as_bytes())) {
            let query = all.iter().position(|&c| c == b'?').unwrap_or(all.len());
            let port = all[..authority].iter().position(|&c| c == b':').map(|p| &all[p + 1..authority]).unwrap_or(b"0");
            if at.is_some() || !port.iter().all(u8::is_ascii_digit) {
                at = all[..query].iter().rposition(|&c| c == b'@').or(at);
            }
        }
        let Some(at) = at else { continue };
        seen = start + at;
        let (user_end, pass) = match all[..at].iter().position(|&c| c == b':') {
            Some(c) => (c, Some(c + 1)),
            None => (at, None),
        };
        if let Some(p) = pass {
            let v = &text[start + p..start + at];
            if !v.is_empty() && !is_placeholder(v) && !is_reference(v) {
                out.push((start + p, start + at));
            }
        }
        let user = &text[start..start + user_end];
        if user.len() >= 16 && has_digit(user) && has_alpha(user) && !user.contains(['.', '%', '{']) && !is_placeholder(user) {
            out.push((start, start + user_end));
        }
    }
}

/// `Bearer …` and `Basic …` anywhere (an `Authorization` name is handled with the other names).
fn auth_schemes(text: &str, out: &mut Vec<(usize, usize)>) {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = re(&P, r"(?i-u:bearer|basic)[ \t]{1,4}");
    let b = text.as_bytes();
    for m in p.find_iter(text) {
        if !starts_word(b, m.start()) {
            continue;
        }
        let start = m.end();
        let mut end = start;
        while end < b.len() && (is_b64(b[end]) || matches!(b[end], b'.' | b'_' | b'~' | b'-')) {
            end += 1;
        }
        let v = text[start..end].trim_end_matches('.');
        let ok = if m.as_str()[..1].eq_ignore_ascii_case("b") && m.as_str()[..5].eq_ignore_ascii_case("basic") {
            v.len() >= 8 && (basic_pair(v) || (v.len() >= 24 && has_digit(v) && looks_random(v)))
        } else {
            // "Bearer authentication" is prose.
            v.len() >= 8 && (has_digit(v) && has_alpha(v) || v.len() >= 20) && !is_placeholder(v) && !is_known_word(v)
        };
        if ok {
            out.push((start, start + v.len()));
        }
    }
}

/// Is it base64 of `user:password`?
fn basic_pair(v: &str) -> bool {
    let (mut bits, mut n, mut colon) = (0u32, 0, false);
    for c in v.trim_end_matches('=').bytes() {
        let d = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return false,
        };
        bits = (bits << 6) | d as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            let byte = (bits >> n) as u8;
            if !(0x20..0x7f).contains(&byte) {
                return false;
            }
            colon |= byte == b':';
        }
    }
    colon
}

/// Passwords commands take without a name: `curl -u me:pw`, `sshpass -p pw`,
/// `mysql -ppw`, `docker login -p pw`, `redis-cli -a pw`.
fn command_passwords(text: &str, out: &mut Vec<(usize, usize)>) {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = re(&P, r"[ \t](?:-u[ \t]*|(?:--user|--proxy-user)(?:[ \t]+|=))|sshpass[ \t]+-p[ \t]*|(?:mysql|mariadb|mysqldump|mysqladmin)[ \t][^\n|;&]{0,160}?[ \t]-p|(?:docker|podman)[ \t]+login[ \t][^\n|;&]{0,160}?-p[ \t]+|redis-cli[ \t](?:[^\n|;&]{0,160}?[ \t])?-a[ \t]+");
    let b = text.as_bytes();
    for m in p.find_iter(text) {
        let mut start = m.end();
        let quote = b.get(start).copied().filter(|c| matches!(c, b'"' | b'\''));
        start += quote.is_some() as usize;
        let mut end = start;
        while end < b.len() && !b[end].is_ascii_control() && if let Some(q) = quote { b[end] != q } else { !matches!(b[end], b' ' | b'"' | b'\'' | b'`' | b'\\') } {
            end += 1;
        }
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if m.as_str().trim_start().starts_with('-') {
            let from = m.start().saturating_sub(400);
            let line = b[from..m.start()].iter().rposition(|&c| c == b'\n').map(|p| from + p + 1).unwrap_or(from);
            let is_curl = b[line..m.start()].windows(4).any(|w| w == b"curl") || b[line..m.start()].windows(4).any(|w| w == b"wget");
            match b[start..end].iter().position(|&c| c == b':') {
                Some(c) if is_curl && !b[start + c + 1..end].starts_with(b"//") => start += c + 1,
                _ => continue,
            }
        }
        let v = &text[start..end];
        if v.len() >= 3 && !is_placeholder(v) && !is_reference(v) {
            out.push((start, end));
        }
    }
}

/// `账号：me@example.com / X`, `login: admin / X`, `user/pass: admin/X`, `me@example.com X`:
/// a password right after the account, without a name of its own.
fn accounts(text: &str, out: &mut Vec<(usize, usize)>) {
    static P: OnceLock<Regex> = OnceLock::new();
    // The first group names the password too, so what comes second must be one.
    let p = re(
        &P,
        concat!(
            r"(?:((?:账号|帐号|账户|用户名)[/和与、]?密码|账密|(?i-u:\b(?:user(?:name|s)?|login|account)(?: ?/ ?| and |[ _-])(?:password|passwd|pass|pwd)\b))",
            r"|账号|帐号|账户|用户名|登录名|(?i-u:\b(?:login|log in|sign in|account|user ?name|user|credentials)\b))",
            r#"["'`*]{0,3}[ \t]*(?:[:：=]|(?i-u:is|are|with|as)\b|是|为)?[ \t]*["'`*]{0,3}"#
        ),
    );
    let b = text.as_bytes();
    let is_user = |c: &u8| is_word(*c) || matches!(c, b'.' | b'+' | b'@');
    // Where it ends, if there is one.
    let mut second = |from: usize, named: bool| -> Option<usize> {
        let (start, mut end, slash) = second_of_pair(text, from)?;
        let v = &text[start..end];
        if gives_itself_away(v) || (named && slash && could_be_password(v)) {
            // `Ab1!c,d2`: a comma may be part of it. But not of a whole list.
            while end - start < 64 && b.get(end).is_some_and(|c| b",;.:?*()[]{}".contains(c)) && b.get(end + 1).is_some_and(u8::is_ascii_alphanumeric) {
                end += 1 + b[end + 1..].iter().take(VALUE).take_while(|c| c.is_ascii_graphic() && !b"\"'`\\,;|<>()[]{}".contains(c)).count();
            }
            out.push((start, end));
            return Some(end);
        }
        None
    };
    // An account may be in the value before it, and its password after that.
    let mut done = 0;
    for m in p.captures_iter(text) {
        let whole = m.get(0).unwrap();
        // `user-guide/…` has no label.
        if b[whole.end() - 1].is_ascii_alphanumeric() {
            continue;
        }
        let user = b[whole.end()..].iter().take(65).take_while(|c| is_user(c)).count();
        if (1..=64).contains(&user) && whole.end() + user >= done {
            done = second(whole.end() + user, m.get(1).is_some()).unwrap_or(done);
        }
    }
    done = 0;
    let mut seen = 0;
    for (at, _) in text.match_indices('@') {
        let name = b[seen..at].iter().rev().take(65).take_while(|c| is_user(c) && **c != b'@').count();
        let host = b[at + 1..].iter().take(254).take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.')).count();
        let host = text[at + 1..at + 1 + host].trim_end_matches(['.', '-']);
        let Some((site, top)) = host.rsplit_once('.') else { continue };
        // Not `git@github.com:me/app` in a link.
        let link = at - name >= 1 && b[at - name - 1] == b'/';
        if !(1..=64).contains(&name) || site.is_empty() || top.len() < 2 || !top.bytes().all(|c| c.is_ascii_alphabetic()) || link {
            continue;
        }
        seen = at + 1 + host.len();
        if seen >= done {
            done = second(seen, false).unwrap_or(done);
        }
    }
}

/// What follows an account name that ends at `at`, after a space, a slash or
/// the like: where it starts and ends, and whether it was more than a space.
fn second_of_pair(text: &str, at: usize) -> Option<(usize, usize, bool)> {
    let b = text.as_bytes();
    let blanks = |i: usize| i + b[i..].iter().take(8).take_while(|c| matches!(c, b' ' | b'\t')).count();
    let quotes = |i: usize| i + b[i..].iter().take(3).take_while(|c| matches!(c, b'"' | b'\'' | b'`' | b'*')).count();
    let closed = quotes(at) + usize::from(matches!(b.get(quotes(at)), Some(b'>' | b')')));
    let i = blanks(closed);
    let mark = text[i..].chars().next().filter(|c| matches!(c, '/' | '|' | ',' | '，' | '、' | '；' | ';')).map_or(0, char::len_utf8);
    if i == closed && mark == 0 {
        return None;
    }
    let open = blanks(i + mark);
    let start = quotes(open);
    let ends = |c: u8| !c.is_ascii_graphic() || b"\"'`\\,;|<>()[]{}".contains(&c);
    let end = start + b[start..].iter().take(VALUE).take_while(|c| !ends(**c)).count();
    let end = start + text[start..end].trim_end_matches(['.', ':', '?', '*']).len();
    // `a/b/c` is a path.
    (end > start && !(mark == 1 && b[i] == b'/' && open == i + 1 && i == closed && text[start..end].contains('/'))).then_some((start, end, mark > 0))
}

/// Can this be the password where one is expected? Not a version, a file, an address…
fn could_be_password(v: &str) -> bool {
    is_mixed(v)
        && v.len() >= 6
        && !v.contains(['=', '(', '[', '{', '<', ','])
        && !v.contains("://")
        && !(is_uuid(v) || is_path(v) || is_reference(v) || is_placeholder(v) || is_env_name(v) || is_known_word(v) || is_code(v, false))
        && v.trim_start_matches(['v', 'V']).bytes().any(|c| !(c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+' | b'/' | b':' | b'%')))
}

/// Can this only be a password, even in the middle of a sentence? It has
/// letters, digits and a sign, or changes between small and capital letters
/// and digits the way no word does.
fn gives_itself_away(v: &str) -> bool {
    if v.len() < 8 || v.len() > 64 || !could_be_password(v) || !has_digit(v) || v.contains('/') {
        return false;
    }
    let b = v.as_bytes();
    let digits = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let sign = |i: usize| match b[i] {
        b'!' | b'&' | b'*' => true,
        // `US$1200`, `Ticket#4521`
        b'$' | b'#' => i + 1 + digits(i + 1) < b.len(),
        // `react@18.2.0`, `react@^18.2.0`, `me@example.com`
        b'@' => {
            let i = i + 1 + b[i + 1..].iter().take_while(|c| matches!(c, b'^' | b'~')).count();
            let site = v[i..].rsplit_once('.').is_some_and(|(_, top)| top.len() >= 2 && top.bytes().all(|c| c.is_ascii_alphabetic()));
            !(site || (digits(i) > 0 && b.get(i + digits(i)) == Some(&b'.')))
        }
        // `Hello%20World`
        b'%' => !(b.len() > i + 2 && b[i + 1..i + 3].iter().all(u8::is_ascii_hexdigit)),
        b'^' => i > 0,
        _ => false,
    };
    let random = v.bytes().all(|c| c.is_ascii_alphanumeric()) && v.bytes().filter(u8::is_ascii_digit).count() >= 2 && turns(v) * 2 > v.len() && v.bytes().any(|c| c.is_ascii_uppercase()) && v.bytes().any(|c| c.is_ascii_lowercase());
    random || (0..b.len()).any(sign)
}

// ------------------------------------------------------------------ name = value

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Name {
    /// Holds a password, which can be any word.
    Password,
    /// Holds a secret or token.
    Secret,
    /// May hold one (`CACHE_KEY`, `tokens`): only if the value looks like it.
    Maybe,
    Authorization,
    Cookie,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sep {
    Eq,
    Colon,
    /// "the password is …", 密码是…, 密码改成…
    Is,
    /// "set the token to …", `TOKEN → …`, `TOKEN (…)`
    To,
    /// `"--token", "…"`, `setenv("TOKEN", "…")`
    Next,
    /// `token:` with the value on the next line
    Below,
    /// `secret set TOKEN --body VALUE`
    Body,
    /// A table cell.
    Cell,
    /// `--token VALUE`, `ENV TOKEN VALUE`, `password "…"`
    Space,
    /// `<password>…</password>`
    Tag,
}

/// Where a name was found, and how it is written.
struct Named<'a> {
    text: &'a str,
    name: Name,
    /// Where the name starts and ends.
    start: usize,
    end: usize,
    /// All capitals, the way environment variables are written.
    caps: bool,
    /// `--name`
    flag: bool,
    /// `?name=`, `&name=`
    query: bool,
    /// An argument: `f(name=…`, `f(a, name=…`
    arg: bool,
    /// Up to where cookies have been looked at: one header may name many.
    cookies_to: &'a std::cell::Cell<usize>,
}

fn named_values(text: &str, out: &mut Vec<(usize, usize)>) {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = re(
        &P,
        r"(?i-u:secret|token|passw|pwd|passphrase|passcode|_pass|\.pass|credential|creds|key|auth|cookie|signature|sig)|[a-z]Pass|密码|口令|密钥|私钥|令牌|凭证",
    );
    let b = text.as_bytes();
    let cookies_to = &std::cell::Cell::new(0);
    let mut done = 0;
    let mut at = 0;
    while let Some(m) = p.find_at(text, at) {
        at = m.end();
        if m.start() < done {
            continue;
        }
        let named = if m.as_str().is_ascii() {
            let mut start = m.start();
            while start > done && (is_word(b[start - 1]) || matches!(b[start - 1], b'.' | b'$')) {
                start -= 1;
            }
            let mut end = m.end();
            while end < b.len() && (is_word(b[end]) || b[end] == b'.') {
                end += 1;
            }
            at = end;
            done = end;
            while end > start && matches!(b[end - 1], b'.' | b'-') {
                end -= 1;
            }
            // The `n` of a spelled out line break.
            if start > 0 && start < m.start() && b[start - 1] == b'\\' && matches!(b[start], b'n' | b'r' | b't') {
                start += 1;
            }
            let raw = &text[start..end];
            let Some(name) = two_word_key(text, start, raw).or_else(|| classify(raw)).or_else(|| url_signature(b, start, raw)) else { continue };
            let before = text[..start].trim_end_matches([' ', '\t', '\n']).as_bytes().last().copied();
            Named {
                text,
                name,
                start,
                end,
                caps: raw.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') && has_alpha(raw),
                // `-pTopSecret` is a password itself, see `command_passwords`.
                flag: raw.starts_with("--") || (raw.starts_with('-') && raw.bytes().all(|c| c.is_ascii_lowercase() || c == b'-')),
                query: matches!(before, Some(b'?' | b'&')) || text[..start].ends_with("&amp;"),
                arg: matches!(before, Some(b'(' | b',')),
                cookies_to,
            }
        } else {
            let name = if matches!(m.as_str(), "密码" | "口令") { Name::Password } else { Name::Secret };
            Named { text, name, start: m.start(), end: m.end(), caps: false, flag: false, query: false, arg: false, cookies_to }
        };
        let before = out.len();
        named.find(out);
        if let Some(last) = out[before..].iter().map(|s| s.1).max() {
            done = done.max(last);
            at = at.max(last);
        }
    }
}

/// The words of an identifier's end, lowercase: `spring.dbPassword_2` → db, password, 2.
fn words(raw: &str) -> Vec<String> {
    let b = raw.as_bytes();
    let from = b.len().saturating_sub(96);
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    for i in from..b.len() {
        let c = b[i];
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev = if i > from { b[i - 1] } else { b'_' };
        let camel = c.is_ascii_uppercase() && (prev.is_ascii_lowercase() || prev.is_ascii_digit() || (prev.is_ascii_uppercase() && b.get(i + 1).is_some_and(u8::is_ascii_lowercase)));
        if camel && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(c.to_ascii_lowercase() as char);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Does this name say its value is a secret? Decided by its last words, not
/// counting an ending like `_PROD` or `_2`.
fn classify(raw: &str) -> Option<Name> {
    let mut w = words(raw);
    if raw.contains(".") && raw.split('.').next_back().is_some_and(|e| matches!(e, "rs" | "ts" | "js" | "py" | "go" | "md" | "json" | "toml" | "yaml" | "yml")) {
        return None;
    }
    while w.len() > 1 {
        let l = w[w.len() - 1].as_str();
        let version = l.trim_start_matches('v').bytes().all(|c| c.is_ascii_digit());
        let ending = matches!(
            l,
            "old" | "new" | "prod" | "production" | "dev" | "development" | "staging" | "stage" | "test" | "live" | "local" | "current" | "previous" | "prev" | "primary" | "secondary" | "backup" | "default" | "main"
                | "value" | "raw" | "plain" | "plaintext" | "b64" | "base64" | "hex" | "str" | "string" | "base" | "confirm" | "confirmation" | "repeat" | "again"
        );
        if !version && !ending {
            break;
        }
        w.pop();
    }
    let n = w.len();
    if n == 0 {
        return None;
    }
    let last = w[n - 1].trim_end_matches(|c: char| c.is_ascii_digit());
    let prev = if n > 1 { w[n - 2].as_str() } else { "" };
    let ends = |all: &[&str]| all.iter().any(|e| last.ends_with(e));
    // Counts and vocabulary of language models, not credentials.
    if last == "token" && matches!(prev, "max" | "min" | "num" | "total" | "input" | "output" | "per" | "prompt" | "completion" | "cached" | "reasoning" | "eos" | "bos" | "pad" | "unk" | "mask" | "sep" | "cls" | "special" | "stop" | "first" | "last") {
        return None;
    }
    if last == "authorization" {
        return Some(Name::Authorization);
    }
    if last == "cookie" {
        return Some(Name::Cookie);
    }
    if ends(&["password", "passwd", "pwd", "passphrase", "passcode"]) {
        return Some(Name::Password);
    }
    if last == "pass" && n > 1 {
        return Some(Name::Password);
    }
    if ends(&["secret", "token", "apikey", "secretkey", "accesskey", "privatekey", "encryptionkey", "signingkey", "credential"]) {
        return Some(Name::Secret);
    }
    if last == "key" {
        return match prev {
            "public" | "publishable" | "primary" | "foreign" | "sort" | "partition" => None,
            "api" | "secret" | "private" | "access" | "encryption" | "encrypt" | "decryption" | "signing" | "sign" | "auth" | "master" | "hmac" | "jwt" | "aes" | "webhook" | "deploy" | "account" | "license"
            | "admin" => Some(Name::Secret),
            _ => Some(Name::Maybe),
        };
    }
    matches!(last, "tokens" | "keys" | "passwords" | "secrets" | "credentials" | "creds" | "auth").then_some(Name::Maybe)
}

/// "API key: …" with a space in the name.
fn two_word_key(text: &str, start: usize, raw: &str) -> Option<Name> {
    if !raw.eq_ignore_ascii_case("key") {
        return None;
    }
    let before = text[..start].strip_suffix(' ')?;
    let b = before.as_bytes();
    let from = b.iter().rposition(|c| !c.is_ascii_alphanumeric()).map(|p| p + 1).unwrap_or(0).max(b.len().saturating_sub(16));
    before.get(from..).and_then(|w| classify(&format!("{w}_key")))
}

/// Signatures that open a link: `?sig=…`, `&X-Amz-Signature=…`.
fn url_signature(b: &[u8], start: usize, raw: &str) -> Option<Name> {
    (start > 0 && matches!(b[start - 1], b'?' | b'&') && matches!(words(raw).last().map(String::as_str), Some("sig" | "signature"))).then_some(Name::Secret)
}

/// A quoted string: what is between the quotes, and where it ends with them.
struct Quoted {
    start: usize,
    end: usize,
    after: usize,
}

/// Read a quoted string at `at`. Quotes may be escaped (JSON inside JSON):
/// then the closing one is escaped the same way. Without a closing one it
/// goes to the end of the line.
fn quoted(text: &str, at: usize) -> Option<Quoted> {
    let b = text.as_bytes();
    let mut i = at;
    // r"…", b'…', f"…", @"…", r#"…"#
    for _ in 0..3 {
        if b.get(i).is_some_and(|c| matches!(c, b'b' | b'B' | b'r' | b'R' | b'f' | b'F' | b'u' | b'U' | b'@' | b'#')) {
            i += 1;
        }
    }
    if !matches!(b.get(i), Some(b'"' | b'\'' | b'`')) {
        i = at;
    }
    for (open, close) in [("“", "”"), ("「", "」"), ("‘", "’")] {
        if text[i..].starts_with(open) {
            let start = i + open.len();
            // Often there is no closing one: don't read a long line for each.
            let most = text[start..].char_indices().nth(VALUE).map_or(text.len() - start, |(i, _)| i);
            let len = text[start..start + most].find([close.chars().next().unwrap(), '\n']).unwrap_or(most);
            return Some(Quoted { start, end: start + len, after: start + len });
        }
    }
    let esc = b[i..].iter().take_while(|&&c| c == b'\\').count();
    i += esc;
    let q = b.get(i).copied().filter(|c| matches!(c, b'"' | b'\'' | b'`'))?;
    i += 1;
    if esc == 0 && b[i..].starts_with(&[q, q]) {
        // """…"""
        let start = i + 2;
        let fence = [q, q, q];
        let len = b[start..].windows(3).position(|w| w == fence);
        let end = len.map(|l| start + l).unwrap_or(start);
        return Some(Quoted { start, end, after: end });
    }
    let start = i;
    let mut slashes = 0;
    while i < b.len() && b[i] != b'\n' {
        match b[i] {
            b'\\' => slashes += 1,
            c => {
                if c == q && (slashes <= esc && (esc > 0 || slashes == 0) || slashes % 2 == 0 && esc == 0) {
                    let end = i - slashes.min(esc);
                    return Some(Quoted { start, end, after: i + 1 });
                }
                slashes = 0;
            }
        }
        i += 1;
    }
    Some(Quoted { start, end: i, after: i })
}

impl Named<'_> {
    fn find(&self, out: &mut Vec<(usize, usize)>) {
        let Some((sep, at, tight)) = self.separator() else { return self.after_space(out) };
        let (text, b) = (self.text, self.text.as_bytes());
        match self.name {
            Name::Authorization => return self.authorization(sep, at, out),
            Name::Cookie => return self.cookies(sep, at, out),
            _ => {}
        }
        if sep == Sep::Tag {
            let end = text[at..].find(['<', '\n']).map(|i| at + i).unwrap_or(text.len());
            if text[end..].starts_with("</") && self.quoted_secret(text[at..end].trim()) {
                out.push((at, end));
            }
            return;
        }
        if b.get(at) == Some(&b'[') && sep != Sep::Space {
            return self.list(at + 1, out);
        }
        if tight && self.closes_quote(at) {
            return;
        }
        if let Some(q) = quoted(text, at) {
            let v = &text[q.start..q.end];
            let ok = self.quoted_secret(v);
            let ok = ok
                && match sep {
                    // `"--token", "--verbose"`, `["AUTH_SECRET", "S3_BUCKET"]`
                    Sep::Next => !v.starts_with('-') && (self.flag || looks_random(v) || (is_mixed(v) && v.bytes().any(|c| c.is_ascii_lowercase()) && classify(v).is_none())),
                    // `password "x1y2"`, "the token `x1y2`": only if it can't be a word.
                    Sep::Space | Sep::Is | Sep::To | Sep::Cell | Sep::Below => self.flag || is_mixed(v),
                    _ => true,
                };
            if ok {
                out.push((q.start, q.end));
            }
            return;
        }
        if sep == Sep::Next {
            return;
        }
        let end = self.value_end(sep, at, tight, VALUE);
        let v = &text[at..end];
        if self.plain_secret(sep, tight, v, end) {
            out.push((at, if end - at < VALUE { end } else { self.value_end(sep, at, tight, usize::MAX) }));
            return;
        }
        if text[at..].starts_with(MASK) {
            return;
        }
        // `password: str = "…"`, `let token: String = "…"`, `token = String::from("…")`
        if let Some(q) = self.typed_or_wrapped(sep, at) {
            let v = &text[q.start..q.end];
            if self.quoted_secret(v) && (sep != Sep::Eq || is_mixed(v)) {
                out.push((q.start, q.end));
            }
        }
    }

    /// `密码 X`, `username admin password X`
    fn after_space(&self, out: &mut Vec<(usize, usize)>) {
        let b = self.text.as_bytes();
        let gap = |c: &u8| matches!(c, b' ' | b'\t');
        let at = self.end + b[self.end..].iter().take(3).take_while(|c| matches!(c, b'"' | b'\'' | b'`' | b'*')).count();
        let at = at + b[at..].iter().take(8).take_while(|c| gap(c)).count();
        if self.name != Name::Password || !gap(&b[at - 1]) {
            return;
        }
        let end = self.value_end(Sep::Space, at, false, VALUE);
        let v = &self.text[at..end];
        if gives_itself_away(v) || (could_be_password(v) && self.after_account()) {
            out.push((at, end));
        }
    }

    /// Is there an account right before the name: `账号 admin 密码`?
    fn after_account(&self) -> bool {
        static P: OnceLock<Regex> = OnceLock::new();
        let p = re(&P, r#"(?:账号|帐号|账户|用户名|登录名|(?i-u:\b(?:login|account|user ?name|user)))["'`*]{0,3}[ \t:：=是为]{1,4}["'`*]{0,3}([A-Za-z0-9_.+@-]{2,64})["'`*]{0,3}[ \t,，、/;；]{0,3}(?:的|(?i-u:and)[ \t])?["'`*]{0,3}$"#);
        let mut from = self.start.saturating_sub(120);
        while !self.text.is_char_boundary(from) {
            from += 1;
        }
        p.captures(&self.text[from..self.start]).is_some_and(|c| c[1].eq_ignore_ascii_case("admin") || !is_known_word(&c[1]))
    }

    /// Does the quote at `at` close one from before the name, as in `` `token=` ``
    /// and `split("token=")`, instead of opening a value?
    fn closes_quote(&self, at: usize) -> bool {
        let b = self.text.as_bytes();
        let Some(q) = b.get(at).copied().filter(|c| matches!(c, b'"' | b'\'' | b'`')) else { return false };
        let from = at.saturating_sub(VALUE);
        let line = b[from..at].iter().rposition(|c| *c == b'\n').map_or(from, |p| from + p + 1);
        if line == from && from > 0 {
            return false;
        }
        // The `'` in `don't` opens nothing.
        let quotes = (line..at).filter(|&i| b[i] == q && !(i > 0 && (b[i - 1] == b'\\' || (q == b'\'' && b[i - 1].is_ascii_alphabetic() && b[i + 1].is_ascii_alphabetic())))).count();
        // A value that begins with a blank or a bracket is hardly one.
        quotes % 2 == 1 && self.text[at + 1..].chars().next().is_none_or(|c| c.is_whitespace() || !c.is_ascii() || ")]},;:.".contains(c))
    }

    /// What follows the name, where the value starts, and whether both touch.
    fn separator(&self) -> Option<(Sep, usize, bool)> {
        let b = self.text.as_bytes();
        let mut i = self.end;
        if b.get(i) == Some(&b'>') && self.start > 0 && b[self.start - 1] == b'<' {
            return Some((Sep::Tag, i + 1, true));
        }
        // `"token":`, `\"token\":`, `**Token**:`, `x["token"] =`, `token?:`, `key[32] =`
        for _ in 0..8 {
            match b.get(i) {
                Some(b'"' | b'\'' | b'`' | b'*' | b']') => i += 1,
                Some(b'\\') if matches!(b.get(i + 1), Some(b'\\' | b'"' | b'\'')) => i += 1,
                Some(b'?' | b'!') if b.get(i + 1) == Some(&b':') => i += 1,
                Some(b'[') => match b[i..].iter().take(12).position(|&c| c == b']') {
                    Some(p) => i += p + 1,
                    None => break,
                },
                _ => break,
            }
        }
        if let Some(at) = self.value_field(i) {
            return Some((Sep::Colon, at, false));
        }
        let blanks = |mut i: usize| {
            while matches!(b.get(i), Some(b' ' | b'\t')) {
                i += 1;
            }
            i
        };
        let touching = i;
        i = blanks(i);
        let spaced = i > touching;
        let rest = &self.text[i..];
        let (sep, mut j) = if rest.starts_with("::") {
            return None;
        } else if rest.starts_with(":=") {
            (Sep::Eq, i + 2)
        } else if rest.starts_with(':') {
            (Sep::Colon, i + 1)
        } else if rest.starts_with('：') {
            (Sep::Colon, i + '：'.len_utf8())
        } else if rest.starts_with('＝') {
            (Sep::Eq, i + '＝'.len_utf8())
        } else if rest.starts_with('=') || rest.starts_with("!=") {
            let n = rest.bytes().take_while(|c| matches!(c, b'=' | b'!' | b'>' | b'~')).count();
            (Sep::Eq, i + n.min(3))
        } else if rest.starts_with("?=") {
            (Sep::Eq, i + 2)
        } else if rest.starts_with(',') && (self.flag || self.caps) && i > self.end {
            let j = i + 1 + rest[1..].bytes().take(64).take_while(u8::is_ascii_whitespace).count();
            return quoted(self.text, j).map(|_| (Sep::Next, j, false));
        } else if rest.starts_with('|') && !rest.starts_with("||") {
            (Sep::Cell, i + 1)
        } else if spaced && rest.starts_with("is ") {
            (Sep::Is, i + 3)
        } else if let Some(n) = ["to ", "→", "->", "("].iter().find(|w| spaced && rest.starts_with(**w)).map(|w| w.len()) {
            (Sep::To, i + n)
        } else if let Some(n) = ["的值是", "的值为", "值是", "值为", "设为", "设置为", "设成", "设置成", "改为", "改成", "换成", "更新为"].iter().find(|w| rest.starts_with(**w)).map(|w| w.len()) {
            (Sep::Is, i + n)
        } else if let Some(n) = ["--body", "-b", "--value"].iter().find(|w| self.caps && spaced && rest.starts_with(**w) && matches!(rest.as_bytes().get(w.len()), Some(b' ' | b'='))).map(|w| w.len()) {
            (Sep::Body, i + n + 1)
        } else if rest.starts_with('是') || rest.starts_with('为') {
            let j = i + '是'.len_utf8();
            (Sep::Is, j + self.text[j..].chars().next().filter(|c| matches!(c, ':' | '：')).map_or(0, char::len_utf8))
        } else if spaced && (self.flag || self.after_env() || matches!(rest.as_bytes().first(), Some(b'"' | b'\'' | b'`')) || (self.name != Name::Maybe && self.typed_ahead(i))) {
            (Sep::Space, i)
        } else {
            return None;
        };
        let after = j;
        j = blanks(j);
        // The end of `**Token:** …` or `**Token**: `, but not a mask.
        if self.text[j..].starts_with("**") && !self.text[j..].starts_with(MASK) {
            j = blanks(j + 2);
        }
        if sep == Sep::Colon {
            if let Some(below) = self.below(j) {
                return Some((Sep::Below, below, false));
            }
        }
        Some((sep, j, !spaced && j == after))
    }

    /// `{"name": "TOKEN", "value": "…"}`, `- name: TOKEN⏎  value: …`: where the value starts.
    fn value_field(&self, at: usize) -> Option<usize> {
        let b = self.text.as_bytes();
        let gap = |c: u8| c.is_ascii_whitespace() || matches!(c, b',' | b'"' | b'\'' | b'\\');
        let mut i = at + b[at..].iter().take(64).take_while(|c| gap(**c)).count();
        // `\n` spelled out
        i += (b.get(i) == Some(&b'n') && b[i - 1] == b'\\') as usize;
        i += b[i..].iter().take(64).take_while(|c| gap(**c)).count();
        if i == at || !b.get(i..i + 5)?.eq_ignore_ascii_case(b"value") {
            return None;
        }
        i += 5;
        i += b[i..].iter().take(8).take_while(|c| matches!(c, b'"' | b'\'' | b'\\')).count();
        i += b[i..].iter().take(8).take_while(|c| matches!(c, b' ' | b'\t')).count();
        matches!(b.get(i), Some(b':' | b'=')).then(|| i + 1 + b[i + 1..].iter().take(8).take_while(|c| matches!(c, b' ' | b'\t')).count())
    }

    /// YAML: nothing after `token:` (or a `|`), and one word alone on the next line.
    fn below(&self, at: usize) -> Option<usize> {
        let b = self.text.as_bytes();
        let mut i = at + b[at..].iter().take(3).take_while(|c| matches!(c, b'|' | b'>' | b'-' | b'+')).count();
        i += (b.get(i) == Some(&b'\r')) as usize;
        if b.get(i) != Some(&b'\n') {
            return None;
        }
        let indent = b[i + 1..].iter().take(64).take_while(|c| matches!(c, b' ' | b'\t')).count();
        let start = i + 1 + indent;
        let len = b[start..].iter().take(VALUE).take_while(|c| !c.is_ascii_whitespace()).count();
        (indent > 0 && len > 0 && b.get(start + len).is_none_or(|c| matches!(c, b'\n' | b'\r'))).then_some(start)
    }

    /// Dockerfile: `ENV TOKEN value`, `ARG …`
    fn after_env(&self) -> bool {
        self.caps && ["ENV ", "ARG ", "env ", "SetEnv ", "setx "].iter().any(|p| self.text[..self.start].ends_with(p))
    }

    /// Go: `var token string = "…"`
    fn typed_ahead(&self, at: usize) -> bool {
        self.typed_or_wrapped(Sep::Colon, at).is_some()
    }

    /// The string in `: Type = "…"` or in `= wrap("…")`.
    fn typed_or_wrapped(&self, sep: Sep, at: usize) -> Option<Quoted> {
        let b = self.text.as_bytes();
        let mut i = at;
        let ends_with = if sep == Sep::Eq { b'(' } else { b'=' };
        while i < b.len() && i - at < 60 && (is_word(b[i]) || matches!(b[i], b' ' | b'&' | b'\'' | b'<' | b'>' | b'[' | b']' | b':' | b'|' | b'.' | b'?' | b'*')) {
            i += 1;
        }
        if i == at || b.get(i) != Some(&ends_with) {
            return None;
        }
        i += 1;
        while matches!(b.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        matches!(b.get(i), Some(b'"' | b'\'' | b'`' | b'b' | b'r' | b'\\')).then(|| quoted(self.text, i)).flatten()
    }

    /// `["…", "…"]`
    fn list(&self, mut i: usize, out: &mut Vec<(usize, usize)>) {
        let b = self.text.as_bytes();
        for _ in 0..256 {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') {
                i += 1;
            }
            let Some(q) = quoted(self.text, i).filter(|q| q.after > q.end) else { return };
            let v = &self.text[q.start..q.end];
            if self.quoted_secret(v) && (self.name != Name::Maybe || looks_random(v)) {
                out.push((q.start, q.end));
            }
            i = q.after;
        }
    }

    /// `Authorization: <scheme> <credentials>`
    fn authorization(&self, sep: Sep, at: usize, out: &mut Vec<(usize, usize)>) {
        if !matches!(sep, Sep::Eq | Sep::Colon) {
            return;
        }
        let b = self.text.as_bytes();
        let (mut i, end) = match quoted(self.text, at) {
            Some(q) => (q.start, q.end),
            None => {
                let mut end = at;
                // A header isn't longer; reading on would add up when it repeats.
                while end < b.len() && end - at < 2 * VALUE && !matches!(b[end], b'\n' | b'\r' | b'"' | b'\'' | b'`') && !(b[end] == b'\\' && b.get(end + 1).is_some_and(|c| matches!(c, b'n' | b'r' | b'"' | b'\\'))) {
                    end += 1;
                }
                while !self.text.is_char_boundary(end) {
                    end -= 1;
                }
                (at, end)
            }
        };
        let v = &self.text[i..end];
        let scheme = v.find(' ').filter(|&n| n > 0 && v[..n].bytes().all(is_word) && (!(has_digit(&v[..n]) && n >= 16) || v.starts_with("AWS4")));
        if let Some(n) = scheme {
            let lower = v[..n].to_ascii_lowercase();
            // These go on to the end of the header; others are one word.
            let whole = lower.starts_with("aws4") || matches!(lower.as_str(), "digest" | "hawk" | "oauth" | "signature");
            if !whole && !matches!(lower.as_str(), "bearer" | "basic" | "token" | "apikey" | "api-key" | "key" | "negotiate" | "ntlm" | "ssws" | "bot" | "jwt" | "splunk") {
                return;
            }
            i += n + 1;
            let cred = self.text[i..end].trim_start();
            i = end - cred.len();
            let len = if whole { cred.trim_end().len() } else { cred.find(|c: char| c.is_whitespace() || !c.is_ascii()).unwrap_or(cred.len()) };
            let cred = cred[..len].trim_end_matches([',', ';', ')', '}']);
            let prose = cred.len() < if is_plain_word(cred) { 20 } else { 4 };
            if !prose && !is_placeholder(cred) && !is_reference(cred) && !is_code(cred, true) {
                out.push((i, i + cred.len()));
            }
            return;
        }
        let len = v.find(char::is_whitespace).unwrap_or(v.len());
        let cred = v[..len].trim_end_matches([',', ';', ')', '}']);
        if cred.len() >= 8 && is_mixed(cred) && !is_placeholder(cred) && !is_reference(cred) && !is_code(cred, false) {
            out.push((i, i + cred.len()));
        }
    }

    /// `Cookie: a=…; b=…`: values that look like a session, not `SameSite=None`.
    fn cookies(&self, sep: Sep, at: usize, out: &mut Vec<(usize, usize)>) {
        if sep != Sep::Colon || at < self.cookies_to.get() {
            return;
        }
        let line = &self.text[at..];
        let line = &line[..line.find(['\n', '\r', '"', '\'', '`', '\\']).unwrap_or(line.len())];
        self.cookies_to.set(at + line.len());
        let mut i = at;
        for part in line.split_inclusive(';') {
            if let Some(eq) = part.find('=') {
                let v = part[eq + 1..].trim_end_matches(';').trim();
                if looks_random(v) || (v.len() >= 16 && is_uuid(v)) {
                    let s = i + eq + 1 + (part[eq + 1..].len() - part[eq + 1..].trim_start().len());
                    out.push((s, s + v.len()));
                }
            }
            i += part.len();
        }
    }

    /// Where an unquoted value ends, looking at `most` bytes (and the rest of a character) at least.
    fn value_end(&self, sep: Sep, at: usize, tight: bool, most: usize) -> usize {
        let (text, b) = (self.text, self.text.as_bytes());
        // A shell takes everything up to the next blank.
        let env = self.is_env(sep, tight);
        let alnum = |i: usize| b.get(i).is_some_and(u8::is_ascii_alphanumeric);
        let mut end = text.len();
        for (o, c) in text[at..].char_indices() {
            let i = at + o;
            if o >= most {
                return i;
            }
            let stop = match c {
                _ if c.is_whitespace() || crate::recall::is_cjk(c) || matches!(c as u32, 0x3000..=0x303F | 0xFF00..=0xFFEF | 0x2026 | 0x201C | 0x201D) => true,
                '&' | '#' | '<' | '>' | ')' | '"' | '\'' | '`' | '\\' | ']' if self.query => true,
                '"' | '\'' | '`' => !alnum(i + 1),
                '\\' => matches!(b.get(i + 1), Some(b'n' | b'r' | b't' | b'"' | b'\'' | b'`' | b'\\') | None),
                '<' => !env || matches!(b.get(i + 1), Some(b'/')),
                ',' | ';' | '&' if !env => !b.get(i + 1).is_some_and(|c| c.is_ascii_graphic() && !matches!(c, b'"' | b'\'' | b'`' | b')' | b']' | b'}' | b'&')) || self.starts_pair(i + 1),
                ')' | ']' | '}' if !env => !alnum(i + 1),
                '|' => sep == Sep::Cell || !tight,
                _ => false,
            };
            if stop {
                end = i;
                break;
            }
        }
        if env {
            return end;
        }
        at + text[at..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*']).len()
    }

    /// Is this `name=` or `User Id=`, the next pair of a list?
    fn starts_pair(&self, at: usize) -> bool {
        let b = self.text.as_bytes();
        let n = b[at..].iter().take(40).take_while(|c| is_word(**c) || matches!(c, b' ' | b'.')).count();
        n > 0 && matches!(b.get(at + n), Some(b'=' | b':'))
    }

    /// `NAME=value` as in a `.env` file or a shell.
    fn is_env(&self, sep: Sep, tight: bool) -> bool {
        self.caps && sep == Sep::Eq && tight && !self.query
    }

    fn quoted_secret(&self, v: &str) -> bool {
        let t = v.trim();
        if !t.contains(char::is_alphanumeric) || is_placeholder(t) || is_reference(t) || is_env_name(t) || is_known_word(t) {
            return false;
        }
        if self.name == Name::Maybe {
            return looks_random(t);
        }
        // A folder is not a secret, the way `$PWD` isn't one.
        !(self.name == Name::Password && is_path(t))
    }

    /// Is this unquoted value a literal secret, rather than code, a type or prose?
    fn plain_secret(&self, sep: Sep, tight: bool, v: &str, end: usize) -> bool {
        let env = self.is_env(sep, tight);
        // `x-api-key: value` as a header, to the end of the line or quotes.
        let header = sep == Sep::Colon && self.text[self.start..].get(..2).is_some_and(|x| x.eq_ignore_ascii_case("x-")) && v.len() >= 6 && matches!(self.text.as_bytes().get(end), None | Some(b'\n' | b'\r' | b'"' | b'\'' | b'`' | b'\\'));
        let given = env || header || self.query || sep == Sep::Body || (self.flag && matches!(sep, Sep::Eq | Sep::Space)) || (sep == Sep::Space && self.after_env());
        if v.is_empty() || is_placeholder(v) || is_reference(v) || is_env_name(v) || is_known_word(v) || is_path(v) || is_code(v, given) || v.contains("://") {
            return false;
        }
        if self.name == Name::Maybe {
            return looks_random(v);
        }
        let password = self.name == Name::Password;
        if v.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'.' | b',' | b':' | b'/' | b'_' | b'-')) {
            // `token: 4096` counts something; `password=1234` doesn't.
            return v.bytes().all(|c| c.is_ascii_digit()) && if password { v.len() >= 4 } else { given && v.len() >= 6 };
        }
        match sep {
            Sep::Is => return v.len() >= if password { 6 } else { 12 } && has_digit(v) && has_alpha(v) && !v.contains(['/', '.', '(', ':']),
            Sep::To => return looks_random(v) || (password && v.len() >= 6 && has_digit(v) && has_alpha(v) && !v.contains(['/', '.', '(', ':'])),
            Sep::Below => return looks_random(v),
            Sep::Cell => return v.len() >= 8 && is_mixed(v),
            Sep::Space if !given => return false,
            _ => {}
        }
        if given {
            return true;
        }
        if looks_random(v) {
            return true;
        }
        if is_mixed(v) {
            if v.len() < if password { 5 } else { 6 } {
                return false;
            }
            // `token = token2`, `secret: value1`, `token = a+b`
            let letters = v.trim_end_matches(|c: char| c.is_ascii_digit());
            let numbered = v.len() - letters.len() <= 2 && letters.bytes().all(|c| c.is_ascii_alphabetic() || c == b'_');
            return password || !((numbered && !self.caps) || (!tight && !has_digit(v)));
        }
        // `secret=abc,def;ghi`: no word, and code would have brackets.
        if tight && sep == Sep::Eq && !self.arg && v.len() >= 6 && v.contains([',', ';']) && !v.contains(['(', ')', '[', ']', '{', '}', '<', '>']) {
            return true;
        }
        // Letters only from here on: a word, unless it stands where nothing else could.
        let plain = v.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') || (self.caps && is_plain_word(v) && !v.starts_with(|c: char| c.is_ascii_uppercase()));
        if !plain || classify(v).is_some() || self.arg {
            return false;
        }
        let min = if password { 6 } else { 12 };
        if tight && sep == Sep::Eq {
            return v.len() >= 6;
        }
        let rest = self.text[end..].trim_start_matches([' ', '\t', '\r']);
        let alone = rest.is_empty() || rest.starts_with(['\n', '#', '…']) || rest.starts_with("\\n");
        let before = self.text[..self.start].trim_end_matches([' ', '\t', '-']);
        alone && (before.is_empty() || before.ends_with('\n')) && (self.caps || v.len() >= min)
    }
}

// ------------------------------------------------------------------ What values look like

fn has_digit(v: &str) -> bool {
    v.bytes().any(|c| c.is_ascii_digit())
}

fn has_alpha(v: &str) -> bool {
    v.bytes().any(|c| c.is_ascii_alphabetic())
}

/// Letters with digits or punctuation no ordinary word or identifier has.
fn is_mixed(v: &str) -> bool {
    has_alpha(v) && (has_digit(v) || v.bytes().any(|c| b"!@#$%^&*+=~?".contains(&c)))
}

fn is_plain_word(v: &str) -> bool {
    v.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-')
}

/// Nothing there, or something that stands for a value.
fn is_placeholder(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    let first = v.as_bytes().first().copied().unwrap_or(b' ');
    if v.starts_with(MASK) {
        return !v.bytes().any(|c| c.is_ascii_alphanumeric());
    }
    v.bytes().all(|c| !c.is_ascii_alphanumeric() && c.is_ascii())
        || (first == b'<' && v[1..].trim_end_matches('>').bytes().all(|c| is_word(c) || matches!(c, b' ' | b'.' | b'/' | b'|')))
        || v.starts_with("{{")
        || (first == b'[' && v[1..].starts_with(|c: char| c.is_ascii_alphabetic() || !c.is_ascii()))
        || (v.len() >= 3 && lower.bytes().all(|c| matches!(c, b'x' | b'-' | b'.' | b'*')))
        || lower.starts_with("your-")
        || lower.starts_with("your_")
        || lower.starts_with("your ")
        || lower == "redacted"
        || lower == "placeholder"
}

/// `$NAME`, `${NAME}`, `$(command)`, `%NAME%`, or text made only of those.
fn is_reference(v: &str) -> bool {
    if let Some(name) = v.strip_prefix('$') {
        let name = name.strip_prefix("env:").unwrap_or(name);
        if name.starts_with('(') || (!name.is_empty() && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')) {
            return true;
        }
    }
    if v.len() > 2 && v.starts_with('%') && v.ends_with('%') && v[1..v.len() - 1].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return true;
    }
    if !v.contains('{') {
        return false;
    }
    // Take out `${…}` and `{…}`: is there anything else?
    let (mut depth, mut rest) = (0usize, String::new());
    for c in v.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => rest.push(c),
            _ => {}
        }
    }
    let rest = rest.trim().to_ascii_lowercase();
    let inside = v.find('{').map(|i| &v[i + 1..]).unwrap_or("");
    let named = inside.trim_start_matches(['{', ' ']).starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$'));
    named && matches!(rest.trim_matches(|c: char| !c.is_ascii_alphanumeric()), "" | "bearer" | "basic" | "token")
}

/// The name of a variable that holds the secret: `api_key_env = "OPENAI_API_KEY"`, `--token TOKEN`.
fn is_env_name(v: &str) -> bool {
    v.bytes().all(|c| c.is_ascii_uppercase() || c == b'_') && classify(v).is_some()
}

/// Types, states and algorithms that turn up where a value would.
fn is_known_word(v: &str) -> bool {
    let w = v.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_ascii_lowercase();
    matches!(
        w.as_str(),
        "string" | "str" | "text" | "varchar" | "char" | "bytes" | "byte" | "number" | "integer" | "int" | "float" | "bool" | "boolean" | "object" | "any" | "unknown" | "never" | "void" | "null" | "none" | "nil"
            | "undefined" | "true" | "false" | "yes" | "no" | "on" | "off" | "option" | "optional" | "required" | "missing" | "invalid" | "valid" | "expired" | "unset" | "empty" | "blank" | "hidden" | "masked"
            | "redacted" | "omitted" | "inherit" | "include" | "omit" | "same-origin" | "read" | "write" | "admin" | "default" | "auto" | "value" | "file" | "env" | "stdin" | "prompt" | "error" | "ok" | "failed"
            | "changed" | "rotated" | "enabled" | "disabled" | "not" | "must" | "should" | "can" | "cannot" | "will" | "may" | "is" | "are" | "was" | "the" | "a" | "an" | "this" | "that" | "to" | "for" | "from" | "in"
            | "of" | "and" | "or" | "with" | "if" | "when" | "use" | "used" | "see" | "set" | "get" | "your" | "flag" | "argument" | "parameter" | "authentication" | "bearer" | "basic" | "new" | "await" | "async"
            | "sha1" | "sha256" | "sha384" | "sha512" | "md5" | "base64" | "bcrypt" | "scrypt" | "argon2" | "argon2id" | "pbkdf2" | "hs256" | "rs256" | "es256" | "oauth2" | "x25519" | "ed25519" | "aes128" | "aes256"
            | "rsa2048" | "rsa4096" | "utf8" | "utf-8" | "uuid" | "uuidv4" | "uuidv7" | "hex" | "u8" | "u16" | "u32" | "u64" | "i32" | "i64"
    )
}

/// `/run/secrets/db`, `./key.pem`, `~/.ssh/id_ed25519` (base64 may start with `/` too).
fn is_path(v: &str) -> bool {
    let win = v.as_bytes();
    let rooted = v.starts_with('/') || v.starts_with("./") || v.starts_with("../") || v.starts_with("~/") || (win.len() > 2 && win[0].is_ascii_alphabetic() && win[1] == b':' && matches!(win[2], b'\\' | b'/'));
    rooted && !v.contains(['+', '=']) && v.split(['/', '\\']).all(|s| !looks_random(s) && turns(s) * 3 < s.len().max(9))
}

/// Code: a call, a member (`self.token`), a path (`Token::New`), a generic type.
/// `given`: written where a shell or URL takes values literally, so only what
/// clearly reads a value from somewhere else counts.
fn is_code(v: &str, given: bool) -> bool {
    let b = v.as_bytes();
    let ident = b.iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'?' | b'!' | b'$')).count();
    let after = b.get(ident).copied();
    let head = &v[..ident];
    let known = ["process.env", "os.environ", "os.getenv", "import.meta.env", "env.", "secrets.", "vars.", "config.", "settings.", "self.", "this.", "args.", "opts."].iter().any(|p| v.starts_with(p));
    if known {
        return true;
    }
    let is_name = ident > 0 && !b[0].is_ascii_digit() && !looks_random(head);
    if given {
        let call = after == Some(b'(') && is_name && !has_digit(head) && !b[ident..].iter().rev().take(1).any(u8::is_ascii_alphanumeric);
        return call || (is_name && after.is_none() && head.contains('.') && head.rsplit('.').next().and_then(classify).is_some());
    }
    if v.contains("::") || v.contains("->") || v.contains("=>") || matches!(b[0], b'&' | b'*' | b'(' | b'{' | b'[' | b'|' | b'>' | b'<') {
        return true;
    }
    if !is_name {
        return false;
    }
    match after {
        Some(b'(' | b'[' | b'<') => true,
        None if head.contains('.') => head.split('.').all(|s| !s.is_empty() && !s.as_bytes()[0].is_ascii_digit() && turns(s) < 4),
        _ => false,
    }
}

/// How often it goes from capitals to small letters to digits: random text does it all the time.
fn turns(v: &str) -> usize {
    let class = |c: u8| if c.is_ascii_digit() { 0 } else if c.is_ascii_uppercase() { 1 } else if c.is_ascii_lowercase() { 2 } else { 3 };
    v.as_bytes().windows(2).filter(|w| class(w[0]) != class(w[1]) && class(w[0]) != 3 && class(w[1]) != 3).count()
}

fn is_uuid(v: &str) -> bool {
    v.len() == 36 && v.bytes().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() })
}

/// Long and without the shape of words: hex, base64 and the like, but not a
/// UUID, a path or `user-profile-cache-v2`.
fn looks_random(v: &str) -> bool {
    let v = v.strip_prefix("base64:").unwrap_or(v);
    if v.len() < 16 || is_uuid(v) || !v.bytes().all(|c| is_b64(c) || matches!(c, b'_' | b'-' | b'.' | b'~')) {
        return false;
    }
    let digits = v.bytes().filter(|c| c.is_ascii_digit()).count();
    if v.len() >= 32 && digits > 0 && digits < v.len() && v.bytes().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    v.split(|c: char| !c.is_ascii_alphanumeric()).any(|s| {
        let t = turns(s) * 100;
        (s.len() >= 12 && has_digit(s) && has_alpha(s) && t >= s.len() * 22) || (s.len() >= 16 && t >= s.len() * 36)
    }) || (v.len() >= 32 && digits >= 3 && turns(v) * 100 >= v.len() * 28)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    /// (text, what must be gone, what must stay)
    fn secrets() -> Vec<(String, Vec<String>, Vec<&'static str>)> {
        let c = |t: &str, gone: &[&str], stay: &[&'static str]| (t.replace("{HEX}", HEX), gone.iter().map(|g| g.replace("{HEX}", HEX)).collect(), stay.to_vec());
        vec![
            // .env and shell
            c("AUTH_SECRET={HEX}", &["{HEX}", "9f86", "0a08"], &["AUTH_SECRET="]),
            c("DB_PASSWORD=hunter2", &["hunter2"], &["DB_PASSWORD="]),
            c("DB_PASSWORD=root", &["root"], &["DB_PASSWORD="]),
            c("DB_PASSWORD=ab,cd;ef&gh", &["ab,", "cd", "ef", "gh"], &["DB_PASSWORD="]),
            c("DB_PASSWORD=pa'ss\"wo)rd}x", &["pa", "wo", "}x"], &["DB_PASSWORD="]),
            c("MY_API_KEY=abc123def456", &["abc123", "def456"], &["MY_API_KEY="]),
            c("export GITLAB_TOKEN=\"abc def ghi\" && npm test", &["abc", "def", "ghi"], &["export GITLAB_TOKEN=", "&& npm test"]),
            c("set SESSION_SECRET=letmein", &["letmein"], &["SESSION_SECRET"]),
            c("SMTP_PASS=xkcd936", &["xkcd936"], &["SMTP_PASS="]),
            c("AUTH_SECRET_PROD=s3cr3tvalue\nPORT=3000", &["s3cr3tvalue"], &["AUTH_SECRET_PROD=", "PORT=3000"]),
            c("SECRET_KEY_BASE={HEX}", &["{HEX}"], &["SECRET_KEY_BASE="]),
            c("AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", &["wJalr", "K7MDENG", "CYEX"], &["AWS_SECRET_ACCESS_KEY="]),
            c("PRIVATE_KEY=abcdefgh", &["abcdefgh"], &["PRIVATE_KEY="]),
            c("STRIPE_KEY={HEX}", &["{HEX}"], &["STRIPE_KEY="]),
            c("APP_KEY=base64:dGhpc2lzYXNlY3JldGtleTEyMzQ1Njc4OTA=", &["dGhpc2"], &["APP_KEY="]),
            c("AUTH_SECRET = 'my secret with spaces'", &["my secret", "spaces"], &["AUTH_SECRET = '"]),
            c("ENV DB_PASSWORD hunter2x", &["hunter2x"], &["ENV DB_PASSWORD"]),
            c("DB_PASSWORD=$ecret!23", &["ecret!23"], &["DB_PASSWORD="]),
            c("PGPASSWORD=letmein psql -h db", &["letmein"], &["PGPASSWORD=", "psql -h db"]),
            // JSON, JSON inside JSON, objects
            c(r#"{"password": "correct horse battery", "user": "bob"}"#, &["correct", "horse", "battery"], &["\"password\"", "\"user\": \"bob\""]),
            c(r#"{"apiKey":"abcdef","n":1}"#, &["abcdef"], &["apiKey", "\"n\":1"]),
            c(r#"{"dbPassword":"zy\"xq, vk"}"#, &["zy", "xq", "vk"], &["dbPassword"]),
            c(r#"{"text":"{\"client_secret\":\"v4lue-here\",\"id\":7}"}"#, &["v4lue"], &["client_secret", "id\\\":7"]),
            c(r#""{\\\"auth_token\\\":\\\"deepvalue1\\\",\\\"ok\\\":true}""#, &["deepvalue1"], &["auth_token", "true"]),
            c(r#"→ {"stdout":"AUTH_SECRET=abcd1234efgh\nDB_PASSWORD=zz9plural\nPORT=1"}"#, &["abcd1234", "efgh", "zz9plural"], &["AUTH_SECRET=", "DB_PASSWORD=", "PORT=1"]),
            c(r#"{"tokens": ["a81bc81bdeadbeef4e5dabd3", "b1946ac92492d2347c6235b4"]}"#, &["a81bc", "b1946"], &["tokens"]),
            c("{ password: 'x', token: \"y z\" }", &["'x'", "y z"], &["password", "token"]),
            // YAML and TOML
            c("  password: hunter2\n  user: bob", &["hunter2"], &["password: ", "user: bob"]),
            c("database:\n  password: letmein\n  host: db", &["letmein"], &["host: db"]),
            c("POSTGRES_PASSWORD: postgres", &["postgres"], &["POSTGRES_PASSWORD: "]),
            c("secret_token = \"abcdef0123\"", &["abcdef"], &["secret_token = "]),
            c("signing_key = '''multi'''", &["multi"], &["signing_key"]),
            c("smtp.password = hunter22", &["hunter22"], &["smtp.password = "]),
            // Flags, links, headers
            c("deploy --token abc123def --region eu", &["abc123def"], &["--token ", "--region eu"]),
            c("mycli --password=s3cret,with;stuff run", &["s3cret", "with", "stuff"], &["--password=", " run"]),
            c("mycli --db-password 'two words' run", &["two words"], &["--db-password", " run"]),
            c("GET https://x.dev/cb?token=abcdef&page=2", &["abcdef"], &["?token=", "&page=2"]),
            c("https://x.dev/f?sv=1&sig=Zm9vYmFy%3D", &["Zm9v"], &["sv=1", "&sig="]),
            c("Authorization: Bearer abcdefghijklmnopqrstuvwxyz", &["abcdefghij"], &["Authorization: Bearer "]),
            c("Authorization: Basic dXNlcjpwYXNz", &["dXNlcj"], &["Authorization: Basic "]),
            c("-H 'Authorization: token 0123abcd4567' https://api", &["0123abcd"], &["Authorization: token ", "https://api"]),
            c("Authorization: AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/2026, Signature=fe5f80", &["AKIAIO", "fe5f80"], &["AWS4-HMAC-SHA256"]),
            c("sent Basic dXNlcjpwYXNz along", &["dXNlcj"], &["along"]),
            c("curl -H 'x-api-key: v4lue99' https://api", &["v4lue99"], &["x-api-key: ", "https://api"]),
            c("X-Auth-Token: 8c1f0b7e5d", &["8c1f0"], &["X-Auth-Token: "]),
            c("Cookie: sid=a81bc81bdeadbeef4e5dabd3; theme=dark", &["a81bc"], &["sid=", "theme=dark"]),
            c("curl -u admin:s3cr3t https://api", &["s3cr3t"], &["-u admin:", "https://api"]),
            c("sshpass -p 'hunter two' ssh box", &["hunter two"], &["ssh box"]),
            c("mysql -h db -uroot -pTopSecret app", &["TopSecret"], &["-uroot", " app"]),
            // Connection strings
            c("postgres://app:p@ss/w0rd@db.internal:5432/main", &["p@ss", "w0rd"], &["postgres://app:", "@db.internal:5432/main"]),
            c("redis://:hunter2@cache:6379/0", &["hunter2"], &["@cache:6379/0"]),
            c("https://ghp_abcdefghijklmnopqrstuvwxyz12@github.com/a/b", &["ghp_"], &["github.com/a/b"]),
            c("Server=db;Password=Ab,c1;User Id=sa", &["Ab,c1"], &["Server=db", "User Id=sa"]),
            c("AccountName=x;AccountKey=Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MA==;EndpointSuffix=core", &["Zm9vY", "5MA=="], &["AccountName=x"]),
            // Providers
            c("key sk-ant-api03-abcdefghijklmnopqrstuv.", &["sk-ant", "qrstuv"], &["key "]),
            c(r"line\nsk-proj-abcdef12345678", &["sk-proj", "345678"], &["line"]),
            c("ghp_abcdefghijklmnopqrstuvwxyz12 github_pat_11ABCDEFG0abcdefghijkl", &["ghp_", "github_pat_"], &[]),
            c("AKIAABCDEFGHIJKLMNOP and sk_live_abcdefghij0123", &["AKIA", "sk_live"], &[" and "]),
            c("AIzaSyA1234567890abcdefghijklmnopqrstuv", &["AIza"], &[]),
            c("  AGE-SECRET-KEY-1QPZRY9X 8GF2TVDW 0S3JN54K HCE6MUA7 LQPZRY9X 8GF2TVDW 0S3JN54K HC9\n\nSaved?", &["QPZRY", "8GF2", "54K", "HC9"], &["Saved?"]),
            c("AGE-SECRET-KEY-1QPZRY9X 8GF2TVDW\n> 0S3JN54K HCE6MUA7 LQPZ", &["QPZRY", "8GF2", "HCE6", "LQPZ"], &[]),
            c("jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9P", &["eyJ", "dozjg"], &["jwt "]),
            c("https://hooks.slack.com/services/T0000/B0000/XXXXabcd1234", &["T0000", "abcd1234"], &["hooks.slack.com/services/"]),
            c("-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\nafter", &["MIIE", "BEGIN"], &["after"]),
            c("-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQ\\nEFAASCBKcwggSjAgEAAoIBAQ", &["MIIE", "EFAA"], &[]),
            // Code
            c("let token: String = \"abc123xyz\".into();", &["abc123xyz"], &["let token: String = "]),
            c("password: str = 'hunter2'", &["hunter2"], &["password: str = "]),
            c("var token string = \"abc123xyz\"", &["abc123xyz"], &["var token string"]),
            c("if password == \"hunter2\" {", &["hunter2"], &["if password == "]),
            c("client = Client(api_key='abcd', timeout=3)", &["abcd"], &["timeout=3"]),
            c("token = String::from(\"a1b2c3d4e5\")", &["a1b2c3"], &["String::from("]),
            c(":password => \"hunter\"", &["hunter"], &[":password => "]),
            c("config[\"token\"] = \"abc\"", &["\"abc\""], &["config[\"token\"]"]),
            c("<password>hunter</password>", &["hunter"], &["<password>", "</password>"]),
            c("client_secret=abc,def;ghi next", &["abc", "def", "ghi"], &["client_secret=", " next"]),
            c("AUTH_SECRET ?= abcdefgh", &["abcdefgh"], &["AUTH_SECRET ?= "]),
            c("  AUTH_SECRET: abcdefgh1", &["abcdefgh1"], &["AUTH_SECRET: "]),
            c("STRIPE_KEY=0123456789abcdef0123456789abcdef", &["012345", "abcdef"], &["STRIPE_KEY="]),
            c("-H 'x-api-key: abcdefg'", &["abcdefg"], &["x-api-key: "]),
            c("X-API-KEY: 1234567890\nAccept: */*", &["1234567890"], &["X-API-KEY: ", "Accept: */*"]),
            // The name in one field, the value in the next
            c("- name: DB_PASSWORD\n  value: hunter2abc\n- name: PORT\n  value: 80", &["hunter2abc"], &["name: DB_PASSWORD", "value: 80"]),
            c(r#"{"key":"AUTH_SECRET","value":"hunter2abc","type":"plain"}"#, &["hunter2abc"], &["AUTH_SECRET", "\"type\":\"plain\""]),
            c(r#"{"out":"- name: AUTH_SECRET\n  value: hunter2abc\n"}"#, &["hunter2abc"], &["name: AUTH_SECRET"]),
            c("token: |\n  {HEX}\nnext: 1", &["{HEX}"], &["token: |", "next: 1"]),
            c(r#"["deploy", "--token", "abcdef", "--verbose"]"#, &["abcdef"], &["--token", "--verbose"]),
            c(r#"{\"command\":[\"x\",\"--password\",\"two words\"]}"#, &["two words"], &["--password"]),
            c("monkeypatch.setenv(\"AUTH_SECRET\", \"hunter2abc\")", &["hunter2abc"], &["setenv(\"AUTH_SECRET\""]),
            c("gh secret set AUTH_SECRET --body hunterabc", &["hunterabc"], &["AUTH_SECRET --body "]),
            c("setx AUTH_TOKEN abcdefg", &["abcdefg"], &["setx AUTH_TOKEN "]),
            c("docker login -u me -p hunterabc ghcr.io", &["hunterabc"], &["-u me -p ", " ghcr.io"]),
            c("redis-cli -h db -a hunterabc ping", &["hunterabc"], &["-h db -a ", " ping"]),
            c("curl -uadmin:hunterabc https://api", &["hunterabc"], &["-uadmin:", "https://api"]),
            c("I set AUTH_SECRET to {HEX}.", &["{HEX}"], &["AUTH_SECRET to "]),
            c("AUTH_SECRET → {HEX}", &["{HEX}"], &["AUTH_SECRET → "]),
            c("AUTH_SECRET ({HEX})", &["{HEX}"], &["AUTH_SECRET ("]),
            c("AUTH_SECRET 的值是 {HEX}", &["{HEX}"], &["AUTH_SECRET 的值是 "]),
            c("把数据库密码改成 hunter2abc，再重启", &["hunter2abc"], &["密码改成 ", "，再重启"]),
            c("//registry.npmjs.org/:_authToken=abcd-ef01", &["abcd-ef01"], &["_authToken="]),
            // Prose, Markdown, Chinese
            c("**Password:** hunter2", &["hunter2"], &["**Password:** "]),
            c("`AUTH_SECRET`: `abcd1234`", &["abcd1234"], &["`AUTH_SECRET`: `"]),
            c("| AUTH_SECRET | abcd1234efgh |", &["abcd1234"], &["| AUTH_SECRET | "]),
            c("the password is hunter2, ok?", &["hunter2"], &["the password is ", ", ok?"]),
            c("Access key: Zm9vYmFyYmF6", &["Zm9v"], &["Access key: "]),
            c("数据库密码：hunter2，然后重启", &["hunter2"], &["数据库密码：", "，然后重启"]),
            c("密码是 hunter2。", &["hunter2"], &["密码是 ", "。"]),
            c("把 AUTH_SECRET=abcd1234 写进 .env", &["abcd1234"], &["把 AUTH_SECRET=", " 写进 .env"]),
            c("密钥: \"带空格 abc\"", &["带空格", "abc"], &["密钥: "]),
            c("token：abc123def456，已过期", &["abc123"], &["token：", "，已过期"]),
            // An account and its password
            c("密码 Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["密码 "]),
            c("账号 admin 密码 Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["账号 admin 密码 "]),
            c("用户名 admin 密码 kiwi2026，先登录", &["kiwi2026"], &["用户名 admin 密码 ", "，先登录"]),
            c("用户名：admin，密码 kiwi2026", &["kiwi2026"], &["用户名：admin，密码 "]),
            c("账号密码：admin / Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["账号密码：admin / "]),
            c("账号密码 admin/kiwi2026", &["kiwi2026"], &["账号密码 admin/"]),
            c("账号/密码：admin，kiwi2026", &["kiwi2026"], &["账号/密码：admin，"]),
            c("账密：admin/Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["账密：admin/"]),
            c("管理员账号: root@example.com / `Kiwiwiwi#2026Abcd`", &["Kiwiwiwi", "2026Abcd"], &["管理员账号: root@example.com / `"]),
            c("测试账号 test@example.com / Kiwiwiwi#2026Abcd，直接登录", &["Kiwiwiwi", "2026Abcd"], &["测试账号 test@example.com / ", "，直接登录"]),
            c("用 `test@example.com` / `Kiwi@2026x` 登录", &["Kiwi@2026x"], &["用 `test@example.com` / `", "` 登录"]),
            c("login: root@example.com / Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["login: root@example.com / "]),
            c("log in as admin / Kiwi2026!", &["Kiwi2026"], &["log in as admin / "]),
            c("user/pass: admin/Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["user/pass: admin/"]),
            c("account password: admin / kiwi2026", &["kiwi2026"], &["account password: admin / "]),
            c("username admin password kiwi2026", &["kiwi2026"], &["username admin password "]),
            c("Test account test@example.com Kiwiwiwi#2026Abcd", &["Kiwiwiwi", "2026Abcd"], &["Test account test@example.com "]),
            c("账号密码：admin / Kiwi#2026x,echo99;quoll", &["Kiwi#2026x", "echo99", "quoll"], &["账号密码：admin / "]),
            c(r#"{"a":"x\"y","password":" kiwi horse"}"#, &["kiwi", "horse"], &["password"]),
            c("the password Kx7mPq29Lw does not work", &["Kx7mPq29Lw"], &["the password ", " does not work"]),
            c("| test@example.com | Kiwi$2026x | admin |", &["Kiwi$2026x"], &["| test@example.com | ", " | admin |"]),
        ]
    }

    /// Text that must come out exactly as it went in.
    fn harmless() -> Vec<&'static str> {
        vec![
            "AGE-SECRET-KEY-1\n\nREAD THE DOCS",
            "the token is short", "password: required", "Password is required.", "token = parse(x)", "let token = lexer.next_token();", "max_tokens: 4096", "\"max_tokens\": 4096", "tokens: 1234", "input_tokens=1200",
            "primary_key: id", "key: value", "keyboard=us", "cache_key = foo()", "cache_key = \"user-profile-cache-v2-2024\"", "token: String", "secret: Option<String>", "pub token: &'a str,", "token: string;", "password?: string",
            "AUTH_SECRET=$AUTH_SECRET", "AUTH_SECRET=${AUTH_SECRET}", "token: process.env.TOKEN", "TOKEN=process.env.TOKEN", "password=\"${DB_PASSWORD}\"", "Authorization: `Bearer ${token}`", "Authorization: Bearer <token>",
            "AUTH_SECRET=<your-secret>", "password=***", "AUTH_SECRET=***", "api_key: \"your-api-key\"", "api_key_env = \"OPENAI_API_KEY\"", "os.environ[\"AUTH_SECRET\"]", "env::var(\"AUTH_SECRET\")", "password = input.value",
            "token=self.token", "password=args.password", "login(user=user, password=password)", "f(token=token)", "id-token: write", "secrets: inherit", "credentials: 'include'", "Token::new(3)", "secret::Secret", "src/token.rs:12: error",
            "use the --token flag", "usage: x [--token TOKEN] [--password PASSWORD]", "PWD=/Users/me/app", "SSH_PRIVATE_KEY=/run/secrets/key", "key_path: ~/.ssh/id_ed25519", "sk-toggleable__content-arrow", "task-management-system-2024",
            "Bearer authentication", "Basic Authentication", "basic TypeScript", "https://example.com:8080/a@b", "redis://localhost:6379/0?tag=a@b", "git@github.com:a/b.git", "SameSite=None; Secure", "PRAGMA busy_timeout=5000",
            "session_id: 2c81d0e4-1111-4222-8333-944455556666", "key: claude:2c81d0e4-1111-4222-8333-944455556666", "eos_token: \"</s>\"", "password_hash: string", "token_count = 12", "tokenizer = load()", "`token`, `secret` and `key`",
            "AUTH_SECRET 轮换之后要重启", "密码是必填的", "密钥管理", "这个 token 是一次性的", "密码：必填", "令牌刷新逻辑", "AUTH_SECRET", "docker run -u 1000:1000 app", "mkdir -p src/token", "password: 8 characters", "the key is sha256 hashed",
            "MONKEY=banana", "turkey: sandwich", "public_key: MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE", "token: TokenKind,", "secret = load_secret()", "password = getpass()", "pass: 45 tests", "tokens = tokenize(text)", "const token = await getToken();",
            "starts with \"-----BEGIN CERTIFICATE-----\"", "[\"AUTH_SECRET\", \"S3_BUCKET\"]", "[\"--token\", \"--verbose\"]", "add the token to user1234profile", "- name: AUTH_SECRET\n  valueFrom:\n    secretKeyRef: x1",
            "secret:\n  enabled2: true", "token (see v2docs)", "把 token 改为 JWT", "client_secret=a,f(x)", "x-api-key: see the docs", "curl -u https://example.com",
            // A name in quotes that ends in `=`
            "`password=` are read", "use `--token=`, then go", "`token=`: not needed", "GET /x?client_run_token=` → `{state: 1}`", "line.starts_with(\"password=\") && done(\"x1\")", "split on 'token=' and 'id='", "`AUTH_SECRET=`", "去掉 `token=`，再试 `id=1`",
            "password=\" → \"", "token: `→`",
            // Accounts without a password
            "login / logout", "login / OAuth2Callback", "login page v2.3.1 / 2026-12-01", "login: admin / editor", "log in with GitHub / Google", "login with OAuth2/OpenID", "login failed: HTTP/1.1 401", "user: admin / role: owner2",
            "username and password", "username and password are required", "username/password: string", "username/password login, v2.10.3+ only", "user/pass: see docs/setup2.md", "the user and pass2 fields", "user and password field2",
            "account: acme / us-east-1", "account 4821 / 2026-12-31", "Account ID 12345678 / prod", "account a81bc81b-dead-4eef-8e5d-abd300000000", "accounts/page2.tsx", "docs/user-guide/file-tree.md:19:##", "login-page / Kiwi#2026x", "user id 42, name x86_64", "account balance US$12345678",
            "credentials: same-origin / include", "sign in as admin, then open Settings2",
            "账号密码登录", "账号密码：必填", "账号密码见 wiki/page2", "账号 / 密码", "账号、密码都要校验", "用户名和密码不能为空", "账号密码错误 E1001", "账号 admin 已停用", "账号：admin / 管理员", "账号 admin 2026-12-31 创建", "账号 admin / 角色 owner",
            "账户 acme / cn-hangzhou-2", "登录 / 注册", "登录名 user_2026", "用户名长度 6-20 位", "用户名 admin 的密码忘了", "用户名 user2026 已存在",
            "密码 8 位以上", "密码 SHA256 加盐", "密码 PBKDF2-HMAC-SHA256", "密码 Base64Encoded", "密码 v2.3.1 起必填", "密码 field2", "密码 需要包含大小写字母和数字", "密码 MIN_LENGTH_8", "忘记密码 /reset-password2", "口令 TOTP2 验证", "密码 A1",
            "password field", "password reset link", "password Office365", "password SHA256Hash", "password must be 8+ characters", "password v2.0.1", "password utf8mb4_bin", "password page2.tsx:120", "password Bug#4521", "password $PASSWORD1", "password react@18.2.0",
            "password policy: 8-64 chars, 1 digit", "the password input1 and input2", "reset password for user2026",
            // Addresses with something behind them
            "me@example.com 2026-12-31", "me@example.com / 2026Q4", "me@example.com 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b", "me@example.com https://example.com/a?b=C3#d", "Author: Me <me@example.com> Fix1234", "me@example.com, you@example.com",
            "git@github.com:acme/app2.git", "ssh://git@github.com/Acme/App2#v1", "me@example.com 改成 you2@example.com", "react@18.2.0 vite@^5.2.0", "me@example.com PR#1234567", "me@example.com iPhone15", "me@example.com UTC+08:00", "发给 me@example.com（v2.1.0）",
            "me@example.com x86_64-apple-darwin", "me@example.com Hello%20World%202026",
        ]
    }

    #[test]
    fn secrets_go_and_names_stay() {
        let mut wrong = vec![];
        for (text, gone, stay) in secrets() {
            // Also when it sits in Chinese text or in the middle of a line.
            for t in [text.clone(), format!("先看一下：\n{text}\n然后继续"), format!("see this:\n{text}\nand go on")] {
                let m = mask(&t);
                let left = gone.iter().any(|g| m.contains(g.as_str()));
                let lost = stay.iter().any(|s| !m.contains(s));
                if left || lost || !m.contains(MASK) || mask(&m) != m {
                    wrong.push(format!("{t:?}\n  → {m:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn ordinary_text_stays() {
        let mut wrong = vec![];
        for text in harmless() {
            for t in [text.to_string(), format!("看这里：{text}"), format!("// {text}\n下一行")] {
                if mask(&t) != t {
                    wrong.push(format!("{t:?}\n  → {:?}", mask(&t)));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Every text cut at every place, then masked: nothing of a secret is left.
    #[test]
    fn a_cut_never_leaves_part_of_a_secret() {
        let mut wrong = vec![];
        for (text, gone, _) in secrets() {
            // Punctuation and short words alone don't give anything away.
            let gone: Vec<_> = gone.iter().filter(|g| g.len() >= 5).collect();
            for n in 1..text.chars().count() {
                let cut = clip(&text, n);
                let m = mask(&cut);
                for g in &gone {
                    // Its first letters are as telling as the rest.
                    let start: String = g.chars().take(4).collect();
                    if m.contains(start.as_str()) {
                        wrong.push(format!("{start:?} of {g:?} left cutting {text:?} at {n}: {m:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        let long = format!("{} AUTH_SECRET={HEX}{HEX} tail", "word ".repeat(100));
        assert_eq!(clip(&long, 530), format!("{} AUTH_SECRET=…", "word ".repeat(100)));
        assert_eq!(clip(&long, 13), "word word wor…");
        assert_eq!(clip("  short ", 13), "short");
    }

    /// The same for the end of a text.
    #[test]
    fn an_end_never_begins_with_part_of_a_secret() {
        let mut wrong = vec![];
        for (text, gone, _) in secrets() {
            let gone: Vec<_> = gone.iter().filter(|g| g.len() >= 5).collect();
            for (at, _) in text.char_indices() {
                let m = mask(cut_from(&text, at));
                for g in &gone {
                    let end: String = g.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                    if m.contains(end.as_str()) {
                        wrong.push(format!("{end:?} of {g:?} left cutting {text:?} at {at}: {m:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        assert_eq!(cut_from("nothing to hide", 8), "to hide");
        let blob = format!("{} done", "Ab1+".repeat(500));
        assert_eq!(cut_from(&blob, 1800), " done");
    }

    #[test]
    fn headlines() {
        assert_eq!(headline("fix\n AUTH_SECRET=abcdef0123456789 please", 24), "fix AUTH_SECRET=*** plea…");
        assert_eq!(headline("登录 修复", 40), "登录 修复");
    }

    #[test]
    fn blobs() {
        crate::i18n::set("zh");
        let s = format!("看图 data:image/png;base64,{} 完", "A".repeat(2000));
        assert_eq!(strip_blobs(&s), "看图 [已省略二进制内容] 完");
        assert_eq!(strip_blobs(&format!("→ data:image/png;base64,{}…", "Ab1+".repeat(140))), "→ [已省略二进制内容]…");
        let s = format!("x {} y {} z", "Ab1+".repeat(200), "Ab1+".repeat(100));
        assert_eq!(sanitize_indexed(&s), format!("x [binary content omitted] y {} z", "Ab1+".repeat(100)));
        assert_eq!(sanitize_indexed(&sanitize_indexed(&format!("TOKEN={}", "a".repeat(900)))), "TOKEN=[binary content omitted]");
    }

    /// Random mixes of the pieces above: no panics, and masking twice is masking once.
    #[test]
    fn any_text() {
        use rand::{rngs::StdRng, Rng, SeedableRng};
        let mut r = StdRng::seed_from_u64(7);
        let mut wrong = vec![];
        let mut bits: Vec<String> = secrets().into_iter().map(|s| s.0).chain(harmless().into_iter().map(String::from)).collect();
        bits.extend(["\"", "'", "\\", "\\\"", "`", "=", ": ", "\n", " ", "密", "：", "[", "{", "}", "***", "://", "@", "é", "\u{212A}"].map(String::from));
        for _ in 0..20_000 {
            let mut t = String::new();
            for _ in 0..r.gen_range(1..5) {
                let b = &bits[r.gen_range(0..bits.len())];
                let mut cut = r.gen_range(0..=b.len());
                while !b.is_char_boundary(cut) {
                    cut -= 1;
                }
                t.push_str(if r.gen_bool(0.5) { b } else { &b[..cut] });
            }
            let m = mask(&t);
            if mask(&m) != m {
                wrong.push(format!("{t:?}\n  → {m:?}\n  → {:?}", mask(&m)));
            }
            clip(&t, r.gen_range(0..40));
        }
        assert!(wrong.is_empty(), "{} change twice\n{}", wrong.len(), wrong[..wrong.len().min(12)].join("\n"));
    }

    #[test]
    fn a_long_list_of_accounts() {
        let list: String = (0..500).map(|i| format!("me{i}@example.com/Ab{i}!cdef,")).collect();
        let m = mask(&list);
        assert!(!m.contains("!cdef"), "{m}");
        // Also where the first value takes the name of the next account with it.
        for (between, after) in [(" / ", ","), (" ", ";"), ("|", ","), (",", ","), ("/", ";"), ("|", " | "), (" / ", "\n")] {
            for name in ["me@example.com", "login: me", "账号：me@example.com"] {
                let pw = |i: usize| format!("Ab{i}!cdef");
                for n in [2, 3, 40] {
                    let m = mask(&(0..n).map(|i| format!("{name}{between}{}", pw(i))).collect::<Vec<_>>().join(after));
                    assert!((0..n).all(|i| !m.contains(&pw(i))), "{name:?} {between:?} {after:?} {n}: {m}");
                }
            }
        }
        assert!(mask("账号 me@example.com 密码 Ab1!cdef,然后点登录").ends_with(",然后点登录"));
    }

    /// Time grows with the size, also for text made to be slow.
    #[test]
    fn long_text_is_quick() {
        let unit = "fn next_token(&mut self) -> Token { self.key = cache_key(path); } // 读取 token 并写入缓存\nAUTH_SECRET=abcdef0123456789 \"password\": \"hunter2\" max_tokens: 4096\nplain words about nothing in particular, with a link https://example.com/a?b=c\n";
        // A debug build is some thirty times slower.
        let mb = if cfg!(debug_assertions) { 1 << 18 } else { 1 << 20 };
        let normal = unit.repeat(10 * mb / unit.len());
        let t0 = std::time::Instant::now();
        let m = mask(&normal);
        let took = t0.elapsed();
        assert!(!m.contains("hunter2") && !m.contains("abcdef0123"));
        let limit = std::time::Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 5 });
        assert!(took < limit, "{took:?}");
        for bad in ["token", "token=\"", "xsk-", "-----BEGIN PRIVATE KEY-----", "://a:", "password: '", "key[", "curl -u ", "secret=a,", "\\", "a@b.cc ", "me@example.com/Ab1!cdef,", "me@example.com,Ab1!cdef,", "login a/Ab1!cdef,", "login a/", "password a1 ", "\"token=\"", "token:a:b:", "cookie:a;", "cookie: a=b; ", "authorization:", "authorization: x ", "key: “a", "key:\n a", "\"KEY\",\"a\""] {
            let t0 = std::time::Instant::now();
            mask(&bad.repeat(mb / bad.len()));
            assert!(t0.elapsed() < limit, "{bad:?} took {:?}", t0.elapsed());
        }
    }
}
