//! Antigravity (CLI `~/.gemini/antigravity-cli` and app `~/.gemini/antigravity`):
//! a session is `conversations/<id>.db` (SQLite, plus -wal/-shm while open;
//! older versions wrote `<id>.pb`, which only they can read), its
//! `brain/<id>/` folder and any `annotations/<id>*`. Titles come from
//! `conversation_summaries.db`, which we only ever open read-only.
//!
//! A thread that a conversation started has files of the same kind. It is noted
//! in `brain/<id>/.system_generated/subagents/<thread>.json` of the one that
//! started it, and in the database.

use super::{stat, walk_files, Found, Meta, Names, Root};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Everything that has files here, threads started by others too.
fn conversations(root: &Root) -> Result<Vec<String>> {
    let conv = root.path.join("conversations");
    let mut ids: Vec<String> = vec![];
    let mut have: HashSet<String> = HashSet::new();
    if conv.is_dir() {
        for e in std::fs::read_dir(&conv)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(id) = name.strip_suffix(".db").or(name.strip_suffix(".pb")) {
                if have.insert(id.to_string()) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    // Sessions that only have a brain folder (older versions) still count, but
    // not what is left of one that was archived.
    let brain = root.path.join("brain");
    if brain.is_dir() {
        for e in std::fs::read_dir(&brain)?.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let id = e.file_name().to_string_lossy().to_string();
                if id.len() >= 32 && !have.contains(&id) && has_files(&e.path()) {
                    ids.push(id);
                }
            }
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

fn has_files(dir: &Path) -> bool {
    walkdir::WalkDir::new(dir).into_iter().flatten().any(|e| !e.file_type().is_dir())
}

pub fn discover(root: &Root) -> Result<Vec<Found>> {
    discover_all(root, &Names::default())
}

pub fn discover_all(root: &Root, names: &Names) -> Result<Vec<Found>> {
    let ids = conversations(root)?;
    let mut threads: HashMap<String, Vec<String>> = HashMap::new();
    let started = started_by(root, &ids);
    for id in &ids {
        if let Some(by) = started.get(id) {
            threads.entry(by.clone()).or_default().push(id.clone());
        }
    }
    let annotations = annotation_paths(root);
    let own: Vec<String> = ids.into_iter().filter(|id| !started.contains_key(id)).collect();
    let found = crate::util::par_map(own, crate::util::io_threads(), |id| {
        let threads = threads.get(&id).map(Vec::as_slice).unwrap_or_default();
        session(root, &annotations, names, id, threads)
    });
    Ok(found.into_iter().flatten().collect())
}

/// Of these conversations, those that are threads of another one of them, and
/// the one it all began with. If that isn't here, a thread stands on its own.
/// So does one that is noted by two that have nothing to do with each other, as
/// after a folder was copied: it must not go when one of them is deleted.
fn started_by(root: &Root, ids: &[String]) -> HashMap<String, String> {
    let mut parents = known_parents(&root.path);
    let threads = crate::util::par_map(ids.iter().collect(), crate::util::io_threads(), |id: &String| threads_of(root, id));
    let here: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let known: HashSet<String> = parents.keys().cloned().collect();
    let mut twice: Vec<(String, &String)> = vec![];
    for (id, threads) in ids.iter().zip(threads) {
        for t in threads.into_iter().filter(|t| !known.contains(t)) {
            let by = parents.entry(t.clone()).or_insert_with(|| id.clone());
            if by != id {
                twice.push((t, id));
            }
        }
    }
    let top = |id: &str| began_with(&parents, &|p| here.contains(p), id).unwrap_or_else(|| id.to_string());
    let unclear: Vec<String> = twice.into_iter().filter(|(t, by)| top(&parents[t]) != top(by)).map(|(t, _)| t).collect();
    parents.retain(|t, _| !unclear.contains(t));
    let began = |id: &String| began_with(&parents, &|p| here.contains(p), id).map(|by| (id.clone(), by));
    ids.iter().filter_map(began).collect()
}

/// The same for every conversation in this root, to count their tokens.
pub fn all_started_by(root: &Root) -> HashMap<String, String> {
    started_by(root, &conversations(root).unwrap_or_default())
}

fn began_with(parents: &HashMap<String, String>, here: &dyn Fn(&str) -> bool, id: &str) -> Option<String> {
    let (mut by, mut at) = (None, id);
    // Not in circles.
    for _ in 0..=parents.len() {
        let Some(p) = parents.get(at) else { return by };
        if p == id {
            return None;
        }
        if here(p) {
            by = Some(p.clone());
        }
        at = p;
    }
    None
}

/// The threads that a conversation started, from its own notes.
fn threads_of(root: &Root, id: &str) -> Vec<String> {
    let notes = std::fs::read_dir(root.path.join("brain").join(id).join(".system_generated/subagents"));
    let names = notes.into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    names.filter_map(|n| n.strip_suffix(".json").filter(|t| !t.is_empty()).map(str::to_string)).collect()
}

/// Which conversation started which, from the database: thread → conversation.
fn known_parents(root: &Path) -> HashMap<String, String> {
    let Some(conn) = open_summaries(root) else { return HashMap::new() };
    let Ok(mut stmt) = conn.prepare("SELECT conversation_id, parent_conversation_id FROM conversation_summaries WHERE parent_conversation_id<>''") else {
        return HashMap::new();
    };
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
    rows.map(|rows| rows.flatten().collect()).unwrap_or_default()
}

fn annotation_paths(root: &Root) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(root.path.join("annotations")).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

/// One session, without walking the others.
pub fn discover_one(root: &Root, id: &str) -> Option<Found> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    let conv = |end: &str| root.path.join("conversations").join(format!("{id}{end}")).exists();
    let here = conv(".db") || conv(".pb") || (id.len() >= 32 && has_files(&root.path.join("brain").join(id)));
    if !here {
        return None;
    }
    // Going by its own notes and those of its threads, which is quick. Most
    // have none. Only the notes of all others tell whose they really are.
    let mut parents = known_parents(&root.path);
    let threads = |of: &[String]| -> Option<Vec<String>> {
        let ids = conversations(root).ok()?;
        let started = started_by(root, &ids);
        (!started.contains_key(id)).then(|| ids.into_iter().filter(|t| of.contains(t) && started.get(t).is_some_and(|by| by == id)).collect())
    };
    let mut all = vec![id.to_string()];
    let mut next = 0;
    while let Some(at) = all.get(next).cloned() {
        for t in threads_of(root, &at) {
            parents.entry(t).or_insert_with(|| at.clone());
        }
        let more: Vec<String> = parents.iter().filter(|(t, by)| **by == at && !all.contains(t)).map(|(t, _)| t.clone()).collect();
        all.extend(more);
        next += 1;
    }
    let started = all.split_off(1);
    let threads = if started.is_empty() && !parents.contains_key(id) { vec![] } else { threads(&started)? };
    session(root, &annotation_paths(root), &Names::default(), id.to_string(), &threads)
}

/// `threads`: those it started, whose files go with it.
fn session(root: &Root, annotations: &[std::path::PathBuf], names: &Names, id: String, threads: &[String]) -> Option<Found> {
    let conv = root.path.join("conversations");
    let brain = root.path.join("brain");
    let mut files = vec![];
    for id in std::iter::once(&id).chain(threads) {
        for suffix in [".db", ".db-wal", ".db-shm", ".pb"] {
            if let Some(s) = stat(&root.path, &conv.join(format!("{id}{suffix}"))) {
                files.push(s);
            }
        }
        let b = brain.join(id);
        if b.is_dir() {
            walk_files(&root.path, &b, names, &mut files);
        }
        for a in annotations.iter().filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with(id)).unwrap_or(false)) {
            if a.is_dir() {
                walk_files(&root.path, a, names, &mut files);
            } else if let Some(s) = stat(&root.path, a) {
                files.push(s);
            }
        }
    }
    (!files.is_empty()).then(|| Found { agent: root.agent, root: root.label.clone(), id, files })
}

/// Whether all there is of a conversation is in the old format (given the names
/// of its files), so that its text can't be read.
pub fn only_old_format(id: &str, files: &[String]) -> bool {
    let conversation = |end: &str| files.contains(&format!("conversations/{id}{end}"));
    super::primary_file(super::AgentKind::Agy, id, files).is_none() && conversation(".pb") && !conversation(".db")
}

#[derive(Debug, Default, Clone)]
pub struct Summary {
    pub title: String,
    pub preview: String,
    pub steps: u32,
    pub workspace: String,
}

fn open_summaries(root: &Path) -> Option<rusqlite::Connection> {
    open_read_only(&root.join("conversation_summaries.db"))
}

/// One of Antigravity's databases, without taking any lock.
fn open_read_only(db: &Path) -> Option<rusqlite::Connection> {
    if !db.exists() {
        return None;
    }
    let uri = format!("file:{}?mode=ro&immutable=1", db.display());
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    rusqlite::Connection::open_with_flags(uri, flags).ok()
}

/// How many steps a conversation has, by Antigravity's list and by its own
/// database; the greater, as either may lag behind. None if neither says.
pub fn steps(root: &Path, id: &str) -> Option<u32> {
    let listed = open_summaries(root)
        .and_then(|c| c.query_row("SELECT step_count FROM conversation_summaries WHERE conversation_id=?", [id], |r| r.get::<_, i64>(0)).ok());
    let own = open_read_only(&root.join(format!("conversations/{id}.db")))
        .and_then(|c| c.query_row("SELECT COUNT(*) FROM steps", [], |r| r.get::<_, i64>(0)).ok());
    listed.max(own).map(|n| n.clamp(0, u32::MAX as i64) as u32)
}

/// Read titles from conversation_summaries.db.
pub fn summaries(root: &Path) -> HashMap<String, Summary> {
    let mut map = HashMap::new();
    let Some(conn) = open_summaries(root) else { return map };
    let Ok(mut stmt) = conn.prepare("SELECT conversation_id, title, preview, step_count, workspace_uris FROM conversation_summaries")
    else {
        return map;
    };
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Summary {
                title: r.get::<_, String>(1).unwrap_or_default(),
                preview: r.get::<_, String>(2).unwrap_or_default(),
                steps: r.get::<_, i64>(3).unwrap_or(0) as u32,
                workspace: r.get::<_, String>(4).unwrap_or_default(),
            },
        ))
    });
    if let Ok(rows) = rows {
        for (id, s) in rows.flatten() {
            map.insert(id, s);
        }
    }
    map
}

pub fn describe(root: &Root, found: &Found, summaries: &HashMap<String, Summary>) -> Result<(Meta, String)> {
    let mut meta = Meta::default();
    let mut text = String::new();
    let main = super::primary_file(root.agent, &found.id, &found.rels());
    let has_text = main.is_some();
    if let Some(t) = main {
        let parsed = crate::transcript::parse_file(root.agent, &root.path.join(&t), crate::transcript::FULL_BUDGET)?;
        text = crate::transcript::search_text(&parsed.turns);
        meta = parsed.meta;
    }
    if let Some(s) = summaries.get(&found.id) {
        if !s.title.is_empty() {
            meta.title = s.title.clone();
            meta.title_derived = false;
        }
        if meta.first_user.is_empty() {
            meta.first_user = crate::redact::headline(&s.preview, 200);
        }
        if !s.workspace.is_empty() {
            meta.project = workspace_path(&s.workspace);
        }
        if meta.turns == 0 {
            meta.turns = s.steps;
        }
    }
    if !has_text {
        // Tells an empty conversation from one whose text is missing, also once
        // it is only in a backup.
        meta.turns = steps(&root.path, &found.id).unwrap_or(0);
    }
    meta.origin = if root.label == "agy-ide" { crate::t!("Antigravity 应用", "Antigravity app") } else { "agy".into() };
    if meta.title.is_empty() {
        meta.title_derived = true;
        meta.title = crate::t!("Antigravity 会话 {}", "Antigravity session {}", super::short_id(&found.id));
    }
    Ok((meta, text))
}

/// workspace_uris is a list like `["file:///Users/me/app"]` (or a bare string).
fn workspace_path(raw: &str) -> String {
    let first = serde_json::from_str::<Vec<String>>(raw)
        .ok()
        .and_then(|v| v.into_iter().next())
        .unwrap_or_else(|| raw.split(',').next().unwrap_or("").to_string());
    first.trim().trim_start_matches("file://").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ws() {
        assert_eq!(workspace_path(r#"["file:///Users/me/app"]"#), "/Users/me/app");
        assert_eq!(workspace_path("file:///x"), "/x");
    }
}
