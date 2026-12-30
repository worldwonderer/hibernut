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
