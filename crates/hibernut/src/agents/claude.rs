//! Claude Code: `~/.claude/projects/<project-dir>/<session>.jsonl`, plus an
//! optional `<session>/` folder next to it (subagents, tool results, title).

use super::{stat, walk_files, Found, Meta, Root};
use anyhow::Result;
use std::borrow::Cow;
use std::path::Path;

/// Accept either `~/.claude/projects` (default) or outer `~/.claude` containing `projects/`.
fn projects_base(root: &Path) -> Cow<'_, Path> {
    let sub = root.join("projects");
    if sub.is_dir() {
        Cow::Owned(sub)
    } else {
        Cow::Borrowed(root)
    }
}

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    let mut out = vec![];
    let base = projects_base(&root.path);
    for proj in std::fs::read_dir(&base)?.flatten() {
        let proj_path = proj.path();
        if !proj_path.is_dir() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&proj_path) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            if id.starts_with(super::ASIDE) {
                continue;
            }
            let mut files = vec![];
            if let Some(s) = stat(&root.path, &path) {
                files.push(s);
            }
            let dir = proj_path.join(&id);
            if dir.is_dir() {
                walk_files(&root.path, &dir, &mut files);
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
            walk_files(&root.path, &dir, &mut files);
        }
        return Some(Found { agent: root.agent, root: root.label.clone(), id: id.to_string(), files });
    }
    None
}

pub fn describe(root: &Root, found: &Found) -> Result<(Meta, String)> {
    let main = found
        .files
        .iter()
        .find(|f| f.rel.ends_with(".jsonl") && !f.rel.contains(&format!("{}/", found.id)))
        .ok_or_else(|| anyhow::anyhow!("no transcript"))?;
    let mut parsed = crate::transcript::parse_file(root.agent, &root.path.join(&main.rel), crate::transcript::SUMMARY_BUDGET)?;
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
    let text = crate::transcript::search_text(&parsed.turns, 200_000);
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
