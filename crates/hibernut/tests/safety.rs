//! What must never happen to the only copy of a session: backups that land
//! somewhere else than thought, originals removed before their backup is safely
//! on the disk, and limits that turn into "everything".


use hibernut::backend::{Backend, LocalBackend};
use hibernut::config::{Config, Destination, DestinationKind, Paths};
use hibernut::engine::{no_progress, ArchiveMode, Engine, RestoreOpts};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use std::time::{Duration, SystemTime};

const ID: &str = "2c81d0e4-1111-4222-8333-944455556666";

fn engine(base: &Path) -> Engine {
    std::env::set_var("HIBERNUT_LANG", "en");
    let paths = Paths { config_file: base.join("home/config.toml"), data_dir: base.join("home/data") };
    let mut cfg = Config::load_or_init(&paths).unwrap();
    cfg.agents.claude_dir = Some(base.join("claude/projects"));
    cfg.agents.codex_dir = Some(base.join("codex"));
    cfg.agents.agy_cli_dir = Some(base.join("agy-cli"));
    cfg.agents.agy_ide_dir = Some(base.join("agy-ide"));
    cfg.compression_level = 3;
    cfg.save(&paths).unwrap();
    let mut e = Engine::open_at(paths).unwrap();
    e.confirm_recovery_key().unwrap();
    e
}

/// A session that wasn't opened for 45 days.
fn session(base: &Path) -> PathBuf {
    let p = base.join(format!("claude/projects/-w-demo/{ID}.jsonl"));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let line = json!({"type":"user","cwd":"/w/demo","sessionId":ID,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":"why is that"}});
    std::fs::write(&p, format!("{line}\n")).unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(45 * 86_400)).unwrap();
    p
}

/// A drive that is unplugged between adding it and the first backup: nothing is
/// started in the empty folder that is left in its place.
#[test]
fn a_new_drive_that_is_gone_is_not_started_over() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let file = session(base);
    let mut e = engine(base);
    let usb = base.join("usb");
    std::fs::create_dir_all(&usb).unwrap();
    e.add_destination(Destination { name: "usb".into(), kind: DestinationKind::Folder { path: usb.clone() } }, Some("correct horse battery")).unwrap();
    std::fs::rename(&usb, base.join("drawer")).unwrap();
    std::fs::create_dir_all(&usb).unwrap();

    assert_eq!(e.not_connected().unwrap(), ["usb"]);
    e.backup(None, "auto", &no_progress).unwrap();
    let error = e.sync(&no_progress).unwrap()[0].error.clone().unwrap_or_default();
    assert!(error.contains("gone") && !usb.join("hibernut-store").exists(), "{error:?}");
    let r = e.archive(&[format!("claude:{ID}")], ArchiveMode::Move, false, &no_progress);
    assert!(r.map_or(true, |r| r.archived.is_empty()) && file.exists() && !usb.join("hibernut-store").exists());

    // Plugged in again, it goes on.
    std::fs::remove_dir_all(&usb).unwrap();
    std::fs::rename(base.join("drawer"), &usb).unwrap();
    assert!(e.not_connected().unwrap().is_empty());
    assert_eq!(e.sync(&no_progress).unwrap()[0].error, None);
    let r = e.archive(&[format!("claude:{ID}")], ArchiveMode::Move, false, &no_progress).unwrap();
    assert!(r.archived.len() == 1 && !file.exists(), "{:?}", r.failed);
}

/// A limit too large to count with is refused, not turned into "everything".
#[test]
fn an_absurd_age_is_no_age() {
    use hibernut::util::{days_ms, parse_duration_ms};
    for s in ["106751991168d", "9223372036854775807", "9223372036854775807w"] {
        assert!(parse_duration_ms(s).is_err(), "{s}");
    }
    assert_eq!((parse_duration_ms("7d").unwrap(), days_ms(7), days_ms(-3)), (604_800_000, 604_800_000, 0));
    assert!(days_ms(106_751_991_168) > days_ms(100_000) && days_ms(i64::MAX) > 0);

    let tmp = tempfile::tempdir().unwrap();
    session(tmp.path());
    let mut e = engine(tmp.path());
    e.scan(&no_progress).unwrap();
    for (days, found) in [(json!(30), true), (json!(106_751_991_168i64), false), (json!(i64::MAX), false)] {
        let r = hibernut::mcp::call(&mut e, "archive_sessions", &json!({ "older_than_days": days })).unwrap();
        assert_eq!(!r.contains("No sessions"), found, "{days}: {r}");
    }
    for days in [json!(30), json!(i64::MAX)] {
        let r = hibernut::mcp::call(&mut e, "search_sessions", &json!({ "since_days": days })).unwrap();
        assert_eq!(r.contains(ID), days != json!(30), "{days}: {r}");
    }
    let mut cfg = Config::load_or_init(&e.paths).unwrap();
    cfg.set_key("auto-archive", "4294967300d").unwrap();
    assert!(cfg.old_after_days > 100_000, "{}", cfg.old_after_days);
}

/// A disk that takes everything, but can't keep it: it fills up or breaks while
/// the data is still in memory.
struct Forgetful {
    disk: LocalBackend,
    fails: bool,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Backend for Forgetful {
    fn label(&self) -> String {
        self.disk.label()
    }
    fn put(&self, key: &str, data: &[u8]) -> anyhow::Result<()> {
        self.disk.put(key, data)
    }
    fn get(&self, key: &str) -> anyhow::Result<Vec<u8>> {
        self.disk.get(key)
    }
    fn exists(&self, key: &str) -> anyhow::Result<bool> {
        self.disk.exists(key)
    }
    fn list(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        self.disk.list(prefix)
    }
    fn delete(&self, key: &str) -> anyhow::Result<()> {
        self.disk.delete(key)
    }
    fn persist(&self, key: &str) -> anyhow::Result<()> {
        self.asked.lock().unwrap().push(key.to_string());
        if self.fails {
            return Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into());
        }
        self.disk.persist(key)
    }
}

/// An original only goes once everything it can be restored from is on the disk itself.
#[test]
fn originals_go_after_the_backup_is_on_the_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let key = format!("claude:{ID}");
    for mode in [ArchiveMode::Keep, ArchiveMode::Move] {
        let base = base.join(format!("{mode:?}"));
        let file = session(&base);
        let mut e = engine(&base);
        e.add_destination(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: base.join("nas") } }, Some("correct horse battery")).unwrap();
        let dir = if mode == ArchiveMode::Keep { e.paths.store_dir() } else { base.join("nas/hibernut-store") };
        for fails in [true, false] {
            let asked = Arc::default();
            let disk = Box::new(Forgetful { disk: LocalBackend::new(dir.clone(), "nas"), fails, asked: Arc::clone(&asked) });
            if mode == ArchiveMode::Keep { e.store.local = disk } else { e.store.remotes[0] = disk }
            let r = e.archive(std::slice::from_ref(&key), mode, false, &no_progress).unwrap();
            assert_eq!((r.archived.len(), r.failed.len(), file.exists()), if fails { (0, 1, true) } else { (1, 0, false) }, "{mode:?} {:?}", r.failed);
            if !fails {
                let asked = asked.lock().unwrap();
                for kind in ["packs/", "index/", "snapshots/"] {
                    assert!(asked.iter().any(|k| k.starts_with(kind)), "{mode:?}: {asked:?}");
                }
            }
        }
        let opts = RestoreOpts { project_dir: Some(base.to_string_lossy().into()), ..Default::default() };
        assert_eq!(e.restore(&key, &opts).unwrap().files, 1);
    }
}

/// Put a file there that wasn't touched for 45 days.
fn old(p: PathBuf, text: &str) -> PathBuf {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(45 * 86_400)).unwrap();
    p
}

/// A conversation of Antigravity, and the key it's listed under.
fn conversation(base: &Path, id: &str) -> String {
    old(base.join(format!("agy-ide/conversations/{id}.db")), &format!("steps of {id}"));
    old(base.join(format!("agy-ide/brain/{id}/.system_generated/logs/transcript.jsonl")), &format!("{{\"type\":\"USER_INPUT\",\"content\":\"question of {id}\"}}\n"));
    format!("agy-ide:{id}")
}

fn restore(e: &mut Engine, base: &Path, key: &str) -> hibernut::engine::RestoreReport {
    let project_dir = key.starts_with("claude").then(|| base.to_string_lossy().into_owned());
    e.restore(key, &RestoreOpts { project_dir, ..Default::default() }).unwrap()
}

/// What a link to a folder leads to isn't the session's: it's neither saved nor
/// removed, only the link is.
#[test]
fn folders_behind_a_link_are_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    session(base);
    let agy = conversation(base, ID);
    let mut e = engine(base);
    let outside = [old(base.join("work/docs/plan.md"), "the plan"), old(base.join("work/docs/sub/more.md"), "more of it")];
    let links = [base.join(format!("claude/projects/-w-demo/{ID}/docs")), base.join(format!("agy-ide/brain/{ID}/docs"))];
    old(links[0].with_file_name("notes.txt"), "notes");
    for link in &links {
        hibernut::agents::make_link(base.join("work/docs").to_str().unwrap(), link, true).unwrap();
    }
    for (key, link) in [format!("claude:{ID}"), agy].iter().zip(&links) {
        let r = e.archive(std::slice::from_ref(key), ArchiveMode::Keep, false, &no_progress).unwrap();
        assert_eq!(r.archived, std::slice::from_ref(key), "{:?}", r.failed);
        assert!(!link.parent().unwrap().exists(), "nothing is left behind");
        assert!(outside.iter().all(|f| f.exists()), "{key}");
        let snap = e.index.session(key).unwrap().unwrap().snapshot;
        assert!(e.manifest(&snap).unwrap().files.iter().all(|f| !f.stat.rel.contains("docs/")), "nor is any of it saved");

        assert!(restore(&mut e, base, key).verified);
        // Claude's folder is named after the project that was given.
        let link = match key.starts_with("claude") {
            true => PathBuf::from(e.already_here(&e.index.session(key).unwrap().unwrap(), None).unwrap().unwrap().path).with_extension("").join("docs"),
            false => link.clone(),
        };
        assert!(hibernut::agents::is_link(&link) && std::fs::read_to_string(link.join("plan.md")).unwrap() == "the plan");
        let r = e.delete(std::slice::from_ref(key), &no_progress).unwrap();
        assert_eq!(r.deleted.len(), 1, "{:?}", r.skipped_other);
        assert!(!hibernut::agents::is_link(&link) && outside.iter().all(|f| f.exists()), "{key}");
    }
}

/// Every kind of link: a session with them goes, and comes back as it was.
#[cfg(unix)]
#[test]
fn sessions_with_links_come_back_as_they_were() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    // Without a link on the way: the paths below are compared.
    let base = &tmp.path().canonicalize().unwrap();
    let key = conversation(base, ID);
    let brain = base.join(format!("agy-ide/brain/{ID}"));
    old(brain.join("scratch/node_modules/tool/index.js"), "the tool");
    let elsewhere = old(base.join("elsewhere.txt"), "from elsewhere");
    std::fs::create_dir_all(brain.join("scratch/node_modules/.bin")).unwrap();
    let links = [
        // To a file and to a folder in the session, also the long way round.
        ("scratch/node_modules/.bin/tool", "../tool/index.js".to_string(), "../tool/index.js"),
        ("a-tool", "scratch/node_modules/tool".into(), "scratch/node_modules/tool"),
        ("from-the-top", brain.join("scratch/node_modules").to_string_lossy().into(), "scratch/node_modules"),
        // To itself, in a circle, and to nothing.
        ("scratch/itself", "..".into(), ".."),
        ("one", "two".into(), "two"),
        ("two", "one".into(), "one"),
        ("nothing", "gone/for/good".into(), "gone/for/good"),
    ];
    for (at, to, _) in &links {
        symlink(to, brain.join(at)).unwrap();
    }
    symlink(&elsewhere, brain.join("a-file")).unwrap();
    let mut e = engine(base);
    e.scan(&no_progress).unwrap();
    let row = e.index.session(&key).unwrap().unwrap();
    let files = [base.join(format!("agy-ide/conversations/{ID}.db")), brain.join(".system_generated/logs/transcript.jsonl"), brain.join("scratch/node_modules/tool/index.js"), elsewhere.clone()];
    let size: u64 = files.iter().map(|f| f.metadata().unwrap().len()).sum();
    assert_eq!((row.size, row.files as usize), (size, files.len() + links.len()), "each file counts once");

    for round in 0..2 {
        let r = e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
        assert_eq!(r.archived, std::slice::from_ref(&key), "{round} {:?} {:?}", r.failed, r.skipped_in_use);
        assert!(!brain.exists() && elsewhere.exists());
        assert!(e.transcript(&key, None).unwrap().1.iter().any(|t| t.text.contains("question of")));
        assert!(e.verify(true, &no_progress).unwrap().problems.is_empty());

        assert!(restore(&mut e, base, &key).verified);
        for (at, _, to) in &links {
            assert_eq!(std::fs::read_link(brain.join(at)).unwrap(), Path::new(to), "{at}");
        }
        assert_eq!(std::fs::read_to_string(brain.join("scratch/node_modules/.bin/tool")).unwrap(), "the tool");
        // Its content belongs to the session, so that one is a file now.
        assert_eq!(std::fs::read_to_string(brain.join("a-file")).unwrap(), "from elsewhere");
        assert!(!hibernut::agents::is_link(&brain.join("a-file")));
        assert!(restore(&mut e, base, &key).already_local);
        // It is still the same session to a backup.
        assert_eq!(e.backup(Some(std::slice::from_ref(&key)), "auto", &no_progress).unwrap().unchanged, 1);
    }
    let r = e.delete(std::slice::from_ref(&key), &no_progress).unwrap();
    assert!(r.deleted.len() == 1 && !brain.exists() && elsewhere.exists(), "{:?}", r.skipped_other);
}

/// The session's own folder is somewhere else: it's read, but what is there
/// isn't removed, and nothing is written there.
#[cfg(unix)]
#[test]
fn a_session_whose_folder_is_a_link_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let key = conversation(base, ID);
    let (brain, away) = (base.join(format!("agy-ide/brain/{ID}")), base.join("other-drive"));
    let mut e = engine(base);
    let r = e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.failed);
    restore(&mut e, base, &key);
    std::fs::rename(&brain, &away).unwrap();
    std::os::unix::fs::symlink(&away, &brain).unwrap();
    old(away.join("later.md"), "written later");
    let log = away.join(".system_generated/logs/transcript.jsonl");

    assert!(e.transcript(&key, None).unwrap().1.iter().any(|t| t.text.contains("question of")));
    // Not by size: encryption adds a random number of bytes to each file.
    let stored = |e: &Engine| ["packs", "index", "snapshots"].map(|p| e.store.local.list(p).unwrap());
    let before = stored(&e);
    let r = e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(r.failed.len() == 1 && r.failed[0].reason.contains("is a link to a folder somewhere else"), "{r:?}");
    assert_eq!(stored(&e), before, "no copy is left behind");
    let r = e.delete(std::slice::from_ref(&key), &no_progress).unwrap();
    assert!(r.deleted.is_empty() && r.skipped_other[0].1.contains("is a link to a folder"), "{:?}", r.skipped_other);
    assert!(log.exists() && away.join("later.md").exists());

    std::fs::write(&log, "something else").unwrap();
    let snapshot = Some(e.index.session(&key).unwrap().unwrap().snapshot);
    let refused = e.restore(&key, &RestoreOpts { snapshot, force: true, ..Default::default() }).unwrap_err().to_string();
    assert!(refused.contains("is a link to another folder now"), "{refused}");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "something else");
}

/// A folder in a session that can't be read must not be left out quietly.
#[cfg(unix)]
#[test]
fn a_session_with_an_unreadable_folder_stays_whole() {
    use std::os::unix::fs::PermissionsExt;
    let chmod = |p: &Path, mode| std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let main = session(base);
    let results = main.with_extension("").join("tool-results");
    let result = old(results.join("a.txt"), "a result");
    let mut e = engine(base);
    let key = format!("claude:{ID}");
    // The second one may be listed, but not looked into.
    for mode in [0o000, 0o400] {
        chmod(&results, mode);
        let r = e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
        assert!(r.archived.is_empty() && r.failed[0].reason.contains("folder can't be read (permission denied)") && r.failed[0].reason.contains("tool-results"), "{r:?}");
        let r = e.delete(std::slice::from_ref(&key), &no_progress).unwrap();
        assert!(r.deleted.is_empty() && r.skipped_other[0].1.contains("tool-results"), "{:?}", r.skipped_other);
        chmod(&results, 0o700);
        assert!(main.exists() && result.exists());
    }
    let r = e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(r.archived.len() == 1 && !main.with_extension("").exists(), "{:?}", r.failed);
}

/// Two runs at once, as when the app archives while somebody uses the command
/// line: the one that comes second finds the work done.
#[test]
fn archived_by_another_run_is_no_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    session(base);
    let key = format!("claude:{ID}");
    let (mut first, other) = (engine(base), engine(base));
    let other = Mutex::new(other);
    let r = first
        .archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &|stage, done, total, _| {
            // Right after it was picked and backed up.
            if stage == "backup" && done == total {
                other.lock().unwrap().archive(&[format!("claude:{ID}")], ArchiveMode::Keep, false, &no_progress).unwrap();
            }
        })
        .unwrap();
    assert!(r.archived.is_empty() && r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!((r.skipped[0].code, r.skipped[0].reason.as_str()), ("already_archived", "Already archived"));
}

/// Threads that a conversation of Antigravity started, and those that they
/// started, go and come back with it.
#[test]
fn threads_go_with_the_conversation_that_started_them() {
    // The threads come first by name.
    let ids = [3, 1, 2, 4].map(|n| format!("5a5a5a5a-1111-4222-8333-00000000000{n}"));
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let mut keys = ids.iter().map(|id| conversation(base, id));
    let (key, alone) = (keys.next().unwrap(), keys.nth(2).unwrap());
    for (by, thread) in [(0, 1), (1, 2)] {
        old(base.join(format!("agy-ide/brain/{}/.system_generated/subagents/{}.json", ids[by], ids[thread])), "{}");
    }
    // Started by one that isn't here any more.
    let db = rusqlite::Connection::open(base.join("agy-ide/conversation_summaries.db")).unwrap();
    db.execute_batch(&format!("CREATE TABLE conversation_summaries(conversation_id, parent_conversation_id); INSERT INTO conversation_summaries VALUES('{}', 'gone');", ids[3])).unwrap();
    let files = |id: &str| [base.join(format!("agy-ide/conversations/{id}.db")), base.join(format!("agy-ide/brain/{id}"))];
    let there = |id: &str| files(id).iter().all(|f| f.exists());

    let mut e = engine(base);
    e.scan(&no_progress).unwrap();
    let listed = |e: &Engine| {
        let mut keys: Vec<String> = e.index.list_sessions(&Default::default()).unwrap().0.into_iter().map(|r| r.key).collect();
        keys.sort();
        keys
    };
    assert_eq!(listed(&e), [key.clone(), alone.clone()]);
    let r = e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.failed);
    assert!(ids[..3].iter().flat_map(|id| files(id)).all(|f| !f.exists()) && there(&ids[3]));
    // What it says is what was said in it, not in a thread.
    let said = |e: &Engine| e.transcript(&key, None).unwrap().1.into_iter().map(|t| t.text).collect::<String>();
    assert!(said(&e).contains(&ids[0]), "{}", said(&e));

    // What was left of a thread's log would be taken into its database.
    let log = old(base.join(format!("agy-ide/conversations/{}.db-wal", ids[1])), "a newer log");
    let refused = e.restore(&key, &RestoreOpts::default()).unwrap_err().to_string();
    assert!(refused.contains(".db-wal") && log.exists(), "{refused}");
    std::fs::remove_file(&log).unwrap();

    assert!(restore(&mut e, base, &key).verified);
    e.scan(&no_progress).unwrap();
    assert!(ids.iter().all(|id| there(id)) && said(&e).contains(&ids[0]));
    assert_eq!(listed(&e), [key.clone(), alone]);
    e.delete(&[key], &no_progress).unwrap();
    assert!(ids[..3].iter().flat_map(|id| files(id)).all(|f| !f.exists()) && there(&ids[3]));
}

/// It becomes known only later who started a thread: when that one is archived
/// already, the thread stays what it is. Else it moves there, with what it used.
#[test]
fn a_thread_that_is_noted_late() {
    let ids = [1, 2, 3, 4].map(|n| format!("5a5a5a5a-1111-4222-8333-00000000000{n}"));
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let keys = ids.clone().map(|id| conversation(base, &id));
    let db = rusqlite::Connection::open(base.join("agy-ide/conversation_summaries.db")).unwrap();
    db.execute_batch("CREATE TABLE conversation_summaries(conversation_id, parent_conversation_id)").unwrap();
    std::fs::create_dir_all(base.join(format!("agy-ide/brain/{}/.tempmediaStorage", ids[0]))).unwrap();
    let step = json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-12-01T10:00:00Z","model":"gemini-4-neon-high","input_tokens":700,"output_tokens":9});
    let log = base.join(format!("agy-ide/brain/{}/.system_generated/logs/transcript_full.jsonl", ids[3]));
    old(log, &format!("{step}\n"));

    let mut e = engine(base);
    e.scan(&no_progress).unwrap();
    e.scan_usage(&no_progress).unwrap();
    assert_eq!(e.archive(&keys[..1], ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 1);
    assert!(!base.join(format!("agy-ide/brain/{}", ids[0])).exists(), "no empty folders stay");
    // As older versions left it.
    std::fs::create_dir_all(base.join(format!("agy-ide/brain/{}/.tempmediaStorage", ids[0]))).unwrap();
    for (by, thread) in [(0, 1), (2, 3)] {
        db.execute("INSERT INTO conversation_summaries VALUES(?, ?)", [&ids[thread], &ids[by]]).unwrap();
    }
    e.scan(&no_progress).unwrap();
    let states: Vec<_> = keys.iter().map(|k| e.index.session_state(k).unwrap()).collect();
    use hibernut::index::State::{Archived, Local};
    assert_eq!(states, [Some(Archived), Some(Local), Some(Local), None]);
    assert_eq!(e.index.usage_times(&keys[2]).unwrap().iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), ["subagent"]);
    assert!(e.index.usage_times(&keys[3]).unwrap().is_empty());

    e.delete(&keys[..1], &no_progress).unwrap();
    assert!(base.join(format!("agy-ide/conversations/{}.db", ids[1])).exists());
}

/// A record that `verify` writes again says that its version must stay, too.
#[test]
fn a_protected_version_stays_protected() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    session(base);
    let key = format!("claude:{ID}");
    let mut e = engine(base);
    e.backup(None, "manual", &no_progress).unwrap();
    assert_eq!(e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 1);
    let version = e.index.all_snapshots().unwrap().remove(0);
    assert!(version.pinned);
    let record = base.join(format!("home/data/store/snapshots/{}/{}", version.device, version.id));
    std::fs::write(&record, b"cut short").unwrap();
    assert_eq!(e.verify(false, &no_progress).unwrap().mended, 1);
    drop(e);
    std::fs::remove_file(base.join("home/data/index.db")).unwrap();
    let mut e = engine(base);
    e.reindex(&no_progress).unwrap();
    e.scan(&no_progress).unwrap();
    assert!(e.index.all_snapshots().unwrap()[0].pinned);
    assert_eq!(e.index.session_state(&key).unwrap(), Some(hibernut::index::State::Archived));
}

/// A conversation where nothing was said yet isn't one without a backup.
#[test]
fn an_empty_conversation_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    old(base.join(format!("agy-ide/conversations/{ID}.db")), "no steps");
    let key = format!("agy-ide:{ID}");
    let mut e = engine(base);
    e.scan(&no_progress).unwrap();
    let said = |e: &Engine| e.transcript(&key, None).unwrap_err().to_string();
    assert_eq!(said(&e), "There are no messages in this session");
    assert_eq!(e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 1);
    assert_eq!(said(&e), "There are no messages in this session");
}

/// One where nothing was said is no session that can't be read: no warning, and
/// it isn't tried again and again. One that lost the file with its messages is.
#[test]
fn an_empty_conversation_is_not_an_unreadable_one() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let id = |n: u32| format!("2c81d0e4-1111-4222-8333-00000000000{n}");
    let db = |n: u32, steps: u32| {
        let p = base.join(format!("agy-ide/conversations/{}.db", id(n)));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let c = rusqlite::Connection::open(&p).unwrap();
        c.execute_batch("CREATE TABLE steps(idx INTEGER PRIMARY KEY)").unwrap();
        (0..steps).for_each(|i| assert_eq!(c.execute("INSERT INTO steps VALUES(?)", [i]).unwrap(), 1));
        drop(c);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(45 * 86_400)).unwrap();
    };
    // Empty; with steps of its own; with steps only Antigravity's list knows of.
    for (n, steps) in [(1, 0), (2, 3), (3, 0)] {
        db(n, steps);
    }
    let list = rusqlite::Connection::open(base.join("agy-ide/conversation_summaries.db")).unwrap();
    list.execute_batch(&format!(
        "CREATE TABLE conversation_summaries(conversation_id TEXT, title TEXT, preview TEXT, step_count INTEGER, workspace_uris TEXT);
         INSERT INTO conversation_summaries VALUES('{}','','',0,''),('{}','','',5,'')",
        id(1),
        id(3)
    ))
    .unwrap();
    drop(list);
    let mut e = engine(base);
    e.scan(&no_progress).unwrap();
    let unreadable = |e: &Engine| {
        let mut st = e.index.conn.prepare("SELECT key FROM memory_sources WHERE unreadable ORDER BY key").unwrap();
        let keys = st.query_map([], |r| r.get::<_, String>(0)).unwrap();
        keys.map(Result::unwrap).collect::<Vec<_>>()
    };
    let key = |n: u32| format!("agy-ide:{}", id(n));
    let rep = hibernut::memory::read_texts(&mut e, &no_progress).unwrap();
    assert_eq!((rep.failed.len(), unreadable(&e)), (2, vec![key(2), key(3)]));
    let c = hibernut::memory::engine_coverage(&e).unwrap();
    assert_eq!((c.discovered_sessions, c.unreadable_sessions, c.complete), (3, 2, true));
    let said = |e: &Engine, n: u32| e.transcript(&key(n), None).unwrap_err().to_string();
    assert_eq!(said(&e, 1), "There are no messages in this session");
    assert!(said(&e, 2).contains("is missing") && said(&e, 3).contains("is missing"), "{} {}", said(&e, 2), said(&e, 3));

    // Their archives are what they were.
    assert_eq!(e.archive(&[key(1), key(2), key(3)], ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 3);
    hibernut::memory::read_texts(&mut e, &no_progress).unwrap();
    assert_eq!((said(&e, 1).as_str(), unreadable(&e)), ("There are no messages in this session", vec![key(2), key(3)]));
    assert!(said(&e, 2).contains("is missing") && said(&e, 3).contains("is missing"), "{} {}", said(&e, 2), said(&e, 3));
}

/// Something was said only after the first backup: that version is still empty.
#[test]
fn a_version_from_before_the_first_message_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let p = base.join(format!("agy-ide/conversations/{ID}.db"));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    rusqlite::Connection::open(&p).unwrap().execute_batch("CREATE TABLE steps(idx INTEGER PRIMARY KEY)").unwrap();
    let key = format!("agy-ide:{ID}");
    let mut e = engine(base);
    e.backup(None, "manual", &no_progress).unwrap();
    let first = e.index.all_snapshots().unwrap().remove(0).id;
    conversation(base, ID);
    e.scan(&no_progress).unwrap();
    e.backup(None, "manual", &no_progress).unwrap();
    assert_eq!(e.index.all_snapshots().unwrap().len(), 2);
    assert!(e.transcript(&key, None).unwrap().1[0].text.contains("question of"));
    assert_eq!(e.transcript(&key, Some(&first)).unwrap_err().to_string(), "There are no messages in this session");
}

/// Whichever of Claude's two folders is set, now or when a session was
/// archived, it goes where Claude looks for it.
#[test]
fn either_of_claudes_folders_may_be_set() {
    for (then, now) in [("outer", "outer"), ("outer", "outer/projects"), ("outer/projects", "outer"), (".claude", ".claude")] {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let mut e = engine(base);
        let top = base.join(then.trim_end_matches("/projects"));
        old(top.join(format!("projects/-w-demo/{ID}.jsonl")), "{\"type\":\"user\",\"cwd\":\"/w/demo\",\"message\":{\"role\":\"user\",\"content\":\"why\"}}\n");
        let key = format!("claude:{ID}");
        e.cfg.agents.claude_dir = Some(base.join(then));
        assert_eq!(e.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 1);
        e.cfg.agents.claude_dir = Some(base.join(now));
        if then == ".claude" {
            // As on a new computer.
            std::fs::remove_dir_all(&top).unwrap();
        }
        let r = restore(&mut e, base, &key);
        let dir = Path::new(&r.path).parent().unwrap().parent().unwrap();
        assert_eq!(dir, top.join("projects"), "{then}, {now}");
        e.scan(&no_progress).unwrap();
        assert_eq!(e.index.session(&key).unwrap().unwrap().state, hibernut::index::State::Local);
    }
}
