//! Claude Code: `~/.claude/projects/<project-dir>/<session>.jsonl`, plus an
//! optional `<session>/` folder next to it (subagents, tool results, title).

use super::{denied, list, stat, walk_files, Found, Meta, Names, Root};
use anyhow::Result;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// Accept either `~/.claude/projects` (default) or outer `~/.claude` containing `projects/`.
fn projects_base(root: &Path) -> Cow<'_, Path> {
    let sub = root.join("projects");
    if sub.is_dir() {
        Cow::Owned(sub)
    } else {
        Cow::Borrowed(root)
    }
}

/// The folder with the projects in it, for whichever of the two is set.
pub fn projects_dir(set: &Path) -> PathBuf {
    // A new computer may only have the outer one, or not even that.
    if set.ends_with(".claude") {
        set.join("projects")
    } else if set.ends_with("projects") {
        set.to_path_buf()
    } else {
        projects_base(set).into_owned()
    }
}

/// Claude Code deletes sessions whose file wasn't changed for a while: after
/// how many days, and the file where that is set. 30 if nothing (valid) is.
pub fn cleanup(root: &Path) -> (u32, PathBuf) {
    let file = projects_base(root).parent().unwrap_or(root).join("settings.json");
    let set = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let days = set.and_then(|v| v["cleanupPeriodDays"].as_f64()).filter(|d| *d >= 1.0);
    (days.map_or(30, |d| d as u32), file)
}

/// The sessions Claude Code has open right now. Every running one keeps a
/// record, `sessions/<pid>.json`. That isn't documented, so whatever is missing
/// or looks different there only means that nothing is known to be open.
pub fn open_sessions(root: &Path) -> Vec<String> {
    let dir = projects_base(root).parent().unwrap_or(root).join("sessions");
    let mut open: Vec<(u32, i64, String)> = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(v) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
        let pid = v["pid"].as_u64().and_then(|p| u32::try_from(p).ok()).filter(|p| *p > 0);
        if let (Some(pid), Some(id)) = (pid, v["sessionId"].as_str()) {
            open.push((pid, v["startedAt"].as_i64().unwrap_or(i64::MAX), id.to_string()));
        }
    }
    if open.is_empty() {
        return vec![];
    }
    let running = crate::util::running_since(&open.iter().map(|o| o.0).collect::<Vec<_>>());
    // After a crash the record stays, and its number may be another program's by
    // now: one that started later. Well later, as the clock may have been set in
    // between, or have gone on while a virtual machine stood still.
    const SLACK: i64 = 86_400_000;
    open.retain(|(pid, started, _)| running.get(pid).is_some_and(|since| *since <= started.saturating_add(SLACK)));
    open.into_iter().map(|o| o.2).collect()
}

/// What CLAUDE_CONFIG_DIR has to be for Claude to use `root`. None if its
/// sessions aren't in a folder `projects`: Claude can't be told of that one.
pub fn config_dir(root: &Path) -> Option<&Path> {
    if root.join("projects").is_dir() {
        Some(root)
    } else {
        root.parent().filter(|_| root.ends_with("projects"))
    }
}

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    discover_all(root, &Names::default(), &mut vec![])
}

/// Also hands back the folders that are there but can't be read.
pub fn discover_all(root: &Root, names: &Names, unread: &mut Vec<(PathBuf, std::io::Error)>) -> Result<Vec<Found>> {
    let mut out = vec![];
    let base = projects_base(&root.path);
    for proj_path in list(&base, unread) {
        if !proj_path.is_dir() {
            denied(&proj_path, unread);
            continue;
        }
        for path in list(&proj_path, unread) {
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            if id.starts_with(super::ASIDE) {
                continue;
            }
            let mut files = vec![];
            match stat(&root.path, &path) {
                Some(s) => files.push(s),
                None => denied(&path, unread),
            }
            let dir = proj_path.join(&id);
            if dir.is_dir() {
                walk_files(&root.path, &dir, names, &mut files);
            }
            if !files.is_empty() {
                out.push(Found { agent: root.agent, root: root.label.clone(), id, files });
            }
        }
    }
    Ok(out)
}

/// One session, without walking the others.
pub fn discover_one(root: &Root, id: &str) -> Option<Found> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    let base = projects_base(&root.path);
    for proj in std::fs::read_dir(&base).ok()?.flatten() {
        let proj_path = proj.path();
        if !proj_path.is_dir() {
            continue;
        }
        let path = proj_path.join(format!("{id}.jsonl"));
        let Some(s) = stat(&root.path, &path) else { continue };
        let mut files = vec![s];
        let dir = proj_path.join(id);
        if dir.is_dir() {
            walk_files(&root.path, &dir, &Names::default(), &mut files);
        }
        return Some(Found { agent: root.agent, root: root.label.clone(), id: id.to_string(), files });
    }
    None
}

pub fn describe(root: &Root, found: &Found) -> Result<(Meta, String)> {
    let main = found
        .files
        .iter()
        .find(|f| f.link.is_none() && f.rel.ends_with(".jsonl") && !f.rel.contains(&format!("{}/", found.id)))
        .ok_or_else(|| anyhow::anyhow!("no transcript"))?;
    let mut parsed = crate::transcript::parse_file(root.agent, &root.path.join(&main.rel), crate::transcript::FULL_BUDGET)?;
    // The desktop app keeps the title it shows in <session>/custom-title.json.
    if let Some(t) = found.files.iter().find(|f| f.rel.ends_with("/custom-title.json")) {
        if let Ok(text) = std::fs::read_to_string(root.path.join(&t.rel)) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(title) = v["customTitle"].as_str().filter(|s| !s.is_empty()) {
                    parsed.meta.title = title.to_string();
                    parsed.meta.title_derived = false;
                }
            }
        }
    }
    let text = crate::transcript::search_text(&parsed.turns, usize::MAX);
    Ok((parsed.meta, text))
}

/// Claude names a project's folder after its path: every character that is
/// not a letter, digit or '-' becomes '-'.
pub fn project_dir_name(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dir_name() {
        assert_eq!(
            project_dir_name("/Users/me/code/muses/.claude/worktrees/a1"),
            "-Users-me-code-muses--claude-worktrees-a1"
        );
    }

    #[test]
    fn only_a_running_claude_has_a_session_open() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let dir = tmp.path().join("sessions");
        std::fs::create_dir_all(&root).unwrap();
        assert!(open_sessions(&root).is_empty(), "no records");
        std::fs::create_dir_all(&dir).unwrap();
        let (me, now) = (std::process::id(), crate::util::now_ms());
        let put = |name: &str, text: String| std::fs::write(dir.join(name), text).unwrap();
        put("1.json", format!(r#"{{"pid":{me},"sessionId":"open","startedAt":{now}}}"#));
        put("2.json", format!(r#"{{"pid":{me},"sessionId":"no-time"}}"#));
        put("3.json", format!(r#"{{"pid":{me},"sessionId":"number-used-again","startedAt":{}}}"#, now - 3 * 86_400_000));
        put("4.json", format!(r#"{{"pid":999999999,"sessionId":"gone","startedAt":{now}}}"#));
        put("5.json", format!(r#"{{"pid":0,"sessionId":"zero","startedAt":{now}}}"#));
        put("6.json", "{\"pid\":".into());
        put("7.json", r#"["another format"]"#.into());
        put("8.key", format!(r#"{{"pid":{me},"sessionId":"no-record","startedAt":{now}}}"#));
        for r in [&root, &tmp.path().to_path_buf()] {
            let mut open = open_sessions(r);
            open.sort();
            assert_eq!(open, ["no-time", "open"]);
        }
    }

    #[test]
    fn days_until_claude_deletes() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let file = tmp.path().join("settings.json");
        // The outer folder finds the same file.
        assert_eq!((cleanup(&projects), cleanup(tmp.path())), ((30, file.clone()), (30, file.clone())));
        for (text, days) in [
            (r#"{"cleanupPeriodDays": 99999, "model": "x"}"#, 99999),
            (r#"{"cleanupPeriodDays": 7}"#, 7),
            (r#"{"cleanupPeriodDays": "7"}"#, 30),
            (r#"{"cleanupPeriodDays": -1}"#, 30),
            (r#"{"model": "x"}"#, 30),
            ("[]", 30),
            ("{not json", 30),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(cleanup(&projects).0, days, "{text}");
        }
    }

    #[test]
    fn outer_claude_dir_with_projects_child_discovers_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let outer = tmp.path().join(".claude");
        let p = outer.join("projects/-w-app/sess-42.jsonl");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n").unwrap();
        // Unrelated `.claude/sessions` metadata dir must not shadow `projects/`.
        std::fs::create_dir_all(outer.join("sessions")).unwrap();

        let root = Root { label: "claude".into(), agent: crate::agents::AgentKind::Claude, path: outer };
        let found = discover(&root).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "sess-42");
        assert_eq!(discover_one(&root, "sess-42").map(|f| f.id), Some("sess-42".into()));
    }
}
