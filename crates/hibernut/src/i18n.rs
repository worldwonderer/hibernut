//! Chinese or English for everything hibernut says.
//!
//! The choice comes from the `language` setting ("auto", "zh", "en"); "auto"
//! follows `HIBERNUT_LANG`, then the usual locale variables, then the system
//! language. Use `t!("中文 {x}", "English {x}")` for messages and `s()` for
//! fixed labels.

use std::sync::atomic::{AtomicU8, Ordering};

static LANG: AtomicU8 = AtomicU8::new(0); // 0 = not decided yet, 1 = zh, 2 = en

/// Apply the `language` setting.
pub fn set(pref: &str) {
    let zh = match pref.to_ascii_lowercase().as_str() {
        p if p.starts_with("zh") => true,
        p if p.starts_with("en") => false,
        _ => detect(),
    };
    LANG.store(if zh { 1 } else { 2 }, Ordering::Relaxed);
}

/// Should we speak Chinese?
pub fn zh() -> bool {
    match LANG.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => {
            let z = detect();
            LANG.store(if z { 1 } else { 2 }, Ordering::Relaxed);
            z
        }
    }
}

/// "zh" or "en", for the web page.
pub fn code() -> &'static str {
    if zh() {
        "zh"
    } else {
        "en"
    }
}

/// Pick a fixed label.
pub fn s(zh_text: &'static str, en_text: &'static str) -> &'static str {
    if zh() {
        zh_text
    } else {
        en_text
    }
}

fn detect() -> bool {
    // Unit tests run in parallel and share this setting: always Chinese there.
    if cfg!(test) {
        return true;
    }
    for var in ["HIBERNUT_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            let v = v.to_ascii_lowercase();
            if !v.is_empty() && v != "c" && v != "posix" && !v.starts_with("c.") {
                return v.starts_with("zh");
            }
        }
    }
    sys_locale::get_locale().map(|l| l.to_ascii_lowercase().starts_with("zh")).unwrap_or(false)
}

/// `t!("中文 {n}", "English {n}", n = 3)` → a String in the current language.
#[macro_export]
macro_rules! t {
    ($zh:literal, $en:literal $(,)?) => {
        if $crate::i18n::zh() { format!($zh) } else { format!($en) }
    };
    ($zh:literal, $en:literal, $($arg:tt)*) => {
        if $crate::i18n::zh() { format!($zh, $($arg)*) } else { format!($en, $($arg)*) }
    };
}
