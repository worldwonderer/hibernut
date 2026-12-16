//! Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl[.zst]` and
//! `~/.codex/archived_sessions/`. Thread names live in `session_index.jsonl`.

use super::{stat, Found, Meta, Root};
use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    let mut out = vec![];
    for sub in ["sessions", "archived_sessions"] {
        let dir = root.path.join(sub);
        if !dir.is_dir() {
            continue;
        }
        for entry in walkdir::WalkDir::new(&dir).max_depth(5).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !name.starts_with("rollout-") {
                continue;
            }
            let Some(id) = id_from_name(&name) else { continue };
            if let Some(s) = stat(&root.path, entry.path()) {
                out.push(Found { agent: root.agent, root: root.label.clone(), id, files: vec![s] });
            }
        }
    }
    Ok(out)
}

/// `rollout-2026-12-11T06-09-59-01a26570-7a00-7bc2-8cec-53bd8be7a328.jsonl` → the uuid.
pub fn id_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let stem = stem.strip_suffix(".jsonl")?;
    if stem.len() < 36 {
        return None;
    }
    let id = &stem[stem.len() - 36..];
    (id.chars().filter(|c| *c == '-').count() == 4).then(|| id.to_string())
}

/// id → latest thread name.
pub fn thread_names(root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(root.join("session_index.jsonl")) {
        for line in text.lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                if let (Some(id), Some(name)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                    if !name.is_empty() {
                        map.insert(id.to_string(), name.to_string());
                    }
                }
            }
        }
    }
    map
}

pub fn describe(root: &Root, found: &Found) -> Result<(Meta, String)> {
    let f = found.files.first().ok_or_else(|| anyhow::anyhow!("empty"))?;
    let mut parsed = crate::transcript::parse_file(root.agent, &root.path.join(&f.rel), crate::transcript::SUMMARY_BUDGET)?;
    if let Some(name) = thread_names(&root.path).remove(&found.id) {
        parsed.meta.title = name;
    }
    let text = crate::transcript::search_text(&parsed.turns, 200_000);
    Ok((parsed.meta, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids() {
        assert_eq!(
            id_from_name("rollout-2026-12-11T06-09-59-01a26570-7a00-7bc2-8cec-53bd8be7a328.jsonl").as_deref(),
            Some("01a26570-7a00-7bc2-8cec-53bd8be7a328")
        );
        assert!(id_from_name("rollout-x.jsonl.zst").is_none());
        assert!(id_from_name("rollout-2026-11-13T14-25-53-01a1d704-6ce0-70a1-9b5b-6a85ee986a04.jsonl.zst").is_some());
    }
}
