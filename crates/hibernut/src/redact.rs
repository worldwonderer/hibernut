//! Masking secrets before session text is handed to an AI (MCP) or exported.

use regex::Regex;
use std::sync::OnceLock;

fn patterns() -> &'static Vec<Regex> {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        [
            // Private key blocks
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
            // Vendor tokens
            r"\bsk-(?:(?:ant|proj|live|test)-[A-Za-z0-9_\-]{10,}|[A-Za-z0-9_\-]{16,})",
            r"\bgh[pousr]_[A-Za-z0-9]{12,}",
            r"\bgithub_pat_[A-Za-z0-9_]{16,}",
            r"\bxox[abpors]-[A-Za-z0-9-]{10,}",
            r"\bAKIA[0-9A-Z]{16}\b",
            r"\bAIza[0-9A-Za-z_\-]{24,}",
            r"\bya29\.[0-9A-Za-z_\-]{16,}",
            r"\bglpat-[A-Za-z0-9_\-]{12,}",
            r"(?i)\bAGE-SECRET-KEY-1[0-9A-Z]{16,}",
            r"\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
            // Authorization headers
            r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=\-]{12,}",
            // key = value style secrets
            r#"(?i)\b(api[_-]?key|secret|token|passwd|password|access[_-]?key|private[_-]?key|client[_-]?secret)\b(["']?\s*[:=]\s*["']?)[^\s"',;]{6,}"#,
            // URLs with credentials
            r"(?i)\b([a-z][a-z0-9+.\-]*://)[^\s/:@]+:[^\s/@]+@",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("valid regex"))
        .collect()
    })
}

/// Replace likely secrets with `***`.
pub fn mask(text: &str) -> String {
    let p = patterns();
    let mut out = text.to_string();
    for (i, re) in p.iter().enumerate() {
        out = match i {
            11 => re.replace_all(&out, "$1 ***").into_owned(),
            12 => re.replace_all(&out, "$1$2***").into_owned(),
            13 => re.replace_all(&out, "$1***@").into_owned(),
            _ => re.replace_all(&out, "***").into_owned(),
        };
    }
    out
}

/// Remove inline base64 images and other huge blobs.
pub fn strip_blobs(text: &str) -> String {
    strip_blobs_with(text, crate::i18n::s("[已省略二进制内容]", "[binary content omitted]"))
}

/// Locale-independent blob stripping + secret masking for deterministic indexing.
pub fn sanitize_memory(text: &str) -> String {
    mask(&strip_blobs_with(text, "[binary content omitted]"))
}

fn strip_blobs_with(text: &str, placeholder: &str) -> String {
    static B64: OnceLock<Regex> = OnceLock::new();
    let re = B64.get_or_init(|| Regex::new(r"(data:[a-z]+/[a-z0-9.+\-]+;base64,)?[A-Za-z0-9+/=]{800,}").unwrap());
    re.replace_all(text, placeholder).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masks() {
        let t = "key sk-ant-api03-abcdefghijklmnopqrstuv and ghp_abcdefghijklmnopqrstuvwxyz12 and password=hunter2hunter \
                 Authorization: Bearer abcdefghijklmnopqrstuvwxyz https://u:p4ss@host/x AKIAABCDEFGHIJKLMNOP";
        let m = mask(t);
        assert!(!m.contains("sk-ant-api03"));
        assert!(!m.contains("ghp_abc"));
        assert!(!m.contains("hunter2"));
        assert!(!m.contains("abcdefghijklmnopqrstuvwxyz"));
        assert!(!m.contains("p4ss"));
        assert!(!m.contains("AKIAABCD"));
        assert!(m.contains("password=***"));
        assert!(mask("普通的一句话").contains("普通"));
    }
    #[test]
    fn blobs() {
        crate::i18n::set("zh");
        let s = format!("看图 data:image/png;base64,{} 完", "A".repeat(2000));
        assert_eq!(strip_blobs(&s), "看图 [已省略二进制内容] 完");
    }
}
