//! Who can open the backups: the wrapped key in backup locations, the backup
//! passphrase, the recovery key, and the permissions of what hibernut writes.

use hibernut::config::{Config, Destination, DestinationKind, Paths};
use hibernut::crypto::{KeyError, WrappedKey};
use hibernut::engine::{no_progress, ArchiveMode, Engine, RestoreOpts};
use hibernut::index::State;
use hibernut::memory::RecallQuery;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

const OLD: &str = "2c81d0e4-1111-4222-8333-944455556666";
const NEW: &str = "7d92e1f5-1111-4222-8333-944455556666";
const PASS: &str = "correct horse battery";

struct World {
    _tmp: tempfile::TempDir,
    base: PathBuf,
}

impl World {
    fn new() -> World {
        std::env::set_var("HIBERNUT_LANG", "en");
        let tmp = tempfile::tempdir().unwrap();
        World { base: tmp.path().to_path_buf(), _tmp: tmp }
    }

    fn paths(&self, who: &str) -> Paths {
        Paths { config_file: self.base.join(format!("{who}-home/config.toml")), data_dir: self.base.join(format!("{who}-home/data")) }
    }

    fn claude(&self, who: &str) -> PathBuf {
        self.base.join(who).join("claude/projects")
    }

    /// As on a new computer: nothing set, nothing confirmed.
    fn engine(&self, who: &str) -> Engine {
        let paths = self.paths(who);
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.agents.claude_dir = Some(self.claude(who));
        for (dir, name) in [(&mut cfg.agents.codex_dir, "codex"), (&mut cfg.agents.agy_cli_dir, "agy-cli"), (&mut cfg.agents.agy_ide_dir, "agy-ide")] {
            *dir = Some(self.base.join(who).join(name));
        }
        cfg.compression_level = 3;
        cfg.save(&paths).unwrap();
        Engine::open_at(paths).unwrap()
    }

    /// A session that wasn't opened for 45 days.
    fn session(&self, who: &str, id: &str, text: &str) -> PathBuf {
        let p = self.claude(who).join(format!("-w-demo/{id}.jsonl"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let cwd = self.base.join("work/demo");
        std::fs::create_dir_all(&cwd).unwrap();
        let body = [
            json!({"type":"user","cwd":cwd,"sessionId":id,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":text}}),
            json!({"type":"assistant","cwd":cwd,"sessionId":id,"timestamp":"2026-11-01T10:00:05Z","message":{"model":"claude-sonnet-4-6","content":[{"type":"text","text":format!("Answer: {}", "word ".repeat(2000))}]}}),
        ];
        std::fs::write(&p, body.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let t = SystemTime::now() - Duration::from_secs(45 * 86_400);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        p
    }

    fn folder(&self, name: &str) -> Destination {
        Destination { name: name.into(), kind: DestinationKind::Folder { path: self.base.join(name) } }
    }

    fn cli(&self, who: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
        self.isolate(&mut c, who);
        c
    }

    fn isolate(&self, c: &mut Command, who: &str) {
        c.env("HIBERNUT_HOME", self.base.join(format!("{who}-home")))
            .env("HIBERNUT_MODEL_DIR", self.base.join("no-models"))
            .env("HIBERNUT_CLAUDE_DIR", self.claude(who))
            .env("HIBERNUT_LANG", "en")
            .env_remove("HIBERNUT_PASSPHRASE");
        for (var, name) in [("HIBERNUT_CODEX_DIR", "codex"), ("HIBERNUT_AGY_CLI_DIR", "agy-cli"), ("HIBERNUT_AGY_IDE_DIR", "agy-ide")] {
            c.env(var, self.base.join(who).join(name));
        }
    }
}

fn code<T>(r: anyhow::Result<T>) -> Option<&'static str> {
    KeyError::of(&r.err().expect("an error")).map(KeyError::code)
}

fn blob(store: &Path) -> WrappedKey {
    WrappedKey::parse(&std::fs::read(store.join("hibernut-store/hibernut-key.age")).unwrap()).unwrap()
}

/// Every file and folder under `dir`, with the content of the files.
fn all_of(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let entries = walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().map(|e| e.unwrap());
    entries.map(|e| (e.path().to_path_buf(), e.file_type().is_file().then(|| std::fs::read(e.path()).unwrap()))).collect()
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.to_ascii_lowercase().windows(needle.len()).any(|w| w == needle.to_ascii_lowercase().as_bytes())
}

/// Computer "a" with one archived session in "nas", and one only backed up.
fn paired(w: &World) -> Engine {
    w.session("a", OLD, "Why was zebramarker chosen over giraffe?");
    w.session("a", NEW, "A second question about zebramarker");
    let mut a = w.engine("a");
    a.cfg.recovery_key_saved = true;
    a.save_config().unwrap();
    assert!(!a.add_destination(w.folder("nas"), Some(PASS)).unwrap());
    let mut a = w.engine("a");
    a.backup(None, "auto", &no_progress).unwrap();
    let r = a.archive(&[format!("claude:{OLD}")], ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.failed);
    synced(&mut a);
    a
}

fn synced(e: &mut Engine) {
    for r in e.sync(&no_progress).unwrap() {
        assert_eq!(r.error, None);
    }
}

#[test]
fn a_backup_location_doesnt_open_itself() {
    let w = World::new();
    let a = paired(&w);
    let key = a.store.keys().recovery_key();
    let (mut packs, mut memory) = (0, 0);
    for (p, content) in all_of(&w.base.join("nas")) {
        let Some(content) = content else { continue };
        for secret in ["AGE-SECRET-KEY", key.trim_start_matches("AGE-SECRET-KEY-"), PASS, "zebramarker"] {
            assert!(!contains(&content, secret), "{secret} is in {}", p.display());
        }
        let rel = p.strip_prefix(w.base.join("nas/hibernut-store")).unwrap().to_string_lossy().replace('\\', "/");
        packs += usize::from(rel.starts_with("packs/"));
        memory += usize::from(rel.starts_with("memory/"));
        if !rel.starts_with("hibernut") {
            assert!(content.starts_with(b"age-encryption.org/v1"), "{rel} isn't encrypted");
        }
    }
    assert!(packs > 0 && memory > 0);
    // The passphrase is nowhere here either, and the key only in its own file.
    for (p, content) in all_of(&w.base.join("a-home")) {
        let Some(content) = content else { continue };
        assert!(!contains(&content, PASS), "the passphrase is in {}", p.display());
        assert_eq!(contains(&content, &key), p.ends_with("identity.txt"), "{}", p.display());
    }
}

#[test]
fn a_second_computer_joins_with_the_passphrase() {
    let w = World::new();
    let mut a = paired(&w);
    let original = {
        a.restore(&format!("claude:{OLD}"), &RestoreOpts::default()).unwrap();
        std::fs::read(w.claude("a").join(format!("-w-demo/{OLD}.jsonl"))).unwrap()
    };

    let mut b = w.engine("b");
    let config = std::fs::read(&b.paths.config_file).unwrap();
    let identity = std::fs::read(b.paths.identity_file()).unwrap();
    let there = all_of(&w.base.join("nas"));
    let own = b.store.keys().public_key();
    for (pass, want) in [(None, "passphrase_existing"), (Some(""), "passphrase_existing"), (Some("\n"), "passphrase_existing"), (Some("wrong horse battery"), "passphrase_wrong"), (Some("short"), "passphrase_wrong")] {
        assert_eq!(code(b.add_destination(w.folder("nas"), pass)), Some(want), "{pass:?}");
        assert!(b.cfg.destinations.is_empty());
        assert_eq!(b.store.keys().public_key(), own);
        assert_eq!(std::fs::read(&b.paths.config_file).unwrap(), config);
        assert_eq!(std::fs::read(b.paths.identity_file()).unwrap(), identity);
        assert!(!b.paths.wrapped_key_file().exists() && b.paths.store_dir().join("hibernut.json").exists());
        assert!(all_of(&w.base.join("nas")) == there, "something changed in the backup location");
    }

    // Also with the line end that a pipe adds.
    assert!(b.add_destination(w.folder("nas"), Some(&format!("{PASS}\n"))).unwrap());
    assert_eq!(b.store.keys().public_key(), a.store.keys().public_key());
    assert!(all_of(&w.base.join("nas")) == there, "joining only reads");
    synced(&mut b);
    let key = format!("claude:{OLD}");
    assert_eq!(b.index.session(&key).unwrap().unwrap().state, State::Remote);
    let r = b.recall(&RecallQuery { query: "zebramarker giraffe".into(), ..Default::default() }).unwrap();
    assert_eq!(r.hits.first().map(|h| h.key.as_str()), Some(key.as_str()));
    b.restore(&key, &RestoreOpts::default()).unwrap();
    assert_eq!(std::fs::read(w.claude("b").join(format!("-w-demo/{OLD}.jsonl"))).unwrap(), original);

    // The passphrase is known here now, so another location needs none. A
    // different one doesn't go unnoticed.
    let mut b = w.engine("b");
    assert!(b.passphrase_set());
    assert_eq!(code(b.add_destination(w.folder("disk"), Some("wrong horse battery"))), Some("passphrase_wrong"));
    assert!(!w.base.join("disk").exists());
    assert!(!b.add_destination(w.folder("disk"), None).unwrap());
    assert_eq!(blob(&w.base.join("disk")), blob(&w.base.join("nas")));
    // This computer has another key now, which nobody confirmed as saved.
    assert!(!b.cfg.recovery_key_saved);
    let mut c = w.engine("c");
    assert!(c.add_destination(w.folder("disk"), Some(PASS)).unwrap());
}

/// Nothing is left of an attempt that failed.
#[test]
fn a_failed_attempt_leaves_nothing() {
    let w = World::new();
    let mut a = w.engine("a");
    assert_eq!(code(a.add_destination(w.folder("nas"), None)), Some("passphrase_new"));
    assert_eq!(code(a.add_destination(w.folder("nas"), Some("sevench"))), Some("passphrase_short"));
    assert!(!w.base.join("nas").exists() && a.cfg.destinations.is_empty() && !a.passphrase_set());
}

/// It fails at the very end: the settings can't be written.
#[cfg(unix)]
#[test]
fn a_late_failure_is_undone() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let a = paired(&w);
    let mut b = w.engine("b");
    let home = w.base.join("b-home");
    let mode = |m| std::fs::set_permissions(&home, std::fs::Permissions::from_mode(m)).unwrap();
    let (nas, config) = (all_of(&w.base.join("nas")), std::fs::read(&b.paths.config_file).unwrap());
    let own = b.store.keys().public_key();
    std::fs::create_dir(w.base.join("mine")).unwrap();
    mode(0o500);
    // New backups, in a folder that is there and in one that isn't; then others' backups.
    for (name, folder_was_there) in [("mine", true), ("deep/er", false), ("nas", true)] {
        let e = b.add_destination(w.folder(name), Some(PASS)).unwrap_err();
        assert_eq!(KeyError::of(&e), None, "{name}: {e:#}");
        assert_eq!(w.base.join(name).exists(), folder_was_there);
        assert!(b.cfg.destinations.is_empty() && !b.passphrase_set(), "{name}");
        assert_eq!(b.store.keys().public_key(), own);
        assert!(!b.cfg.recovery_key_saved);
    }
    assert!(!w.base.join("deep").exists());
    assert_eq!(std::fs::read_dir(w.base.join("mine")).unwrap().count(), 0);
    assert!(all_of(&w.base.join("nas")) == nas);
    mode(0o700);
    assert_eq!(std::fs::read(&b.paths.config_file).unwrap(), config);
    let mut b = Engine::open_at(b.paths.clone()).unwrap();
    assert_eq!(b.store.keys().public_key(), own);
    // Later still: what the old key made here can't be cleared away, so the
    // store can't be opened with the new one.
    let store = b.paths.store_dir();
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert!(b.add_destination(w.folder("nas"), Some(PASS)).is_err());
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(all_of(&w.base.join("nas")) == nas);
    assert_eq!(std::fs::read(&b.paths.config_file).unwrap(), config);
    let mut b = Engine::open_at(b.paths.clone()).unwrap();
    assert!(b.store.keys().public_key() == own && !b.passphrase_set());
    // And then it works.
    assert!(b.add_destination(w.folder("nas"), Some(PASS)).unwrap());
    assert_eq!(b.store.keys().public_key(), a.store.keys().public_key());
}

#[test]
fn backups_without_a_wrapped_key() {
    let w = World::new();
    let mut a = paired(&w);
    let file = w.base.join("nas/hibernut-store/hibernut-key.age");
    let good = blob(&w.base.join("nas"));
    let foreign = {
        let mut x = w.engine("x");
        x.set_passphrase(PASS).unwrap();
        std::fs::read(x.paths.wrapped_key_file()).unwrap()
    };
    let mut b = w.engine("b");
    for junk in [None, Some(b"junk".to_vec()), Some(foreign.clone())] {
        match &junk {
            None => std::fs::remove_file(&file).unwrap(),
            Some(j) => std::fs::write(&file, j).unwrap(),
        }
        assert_eq!(code(b.add_destination(w.folder("nas"), Some(PASS))), Some("no_wrapped_key"));
        // The computer that knows it puts it back, and doesn't take over what's there.
        synced(&mut a);
        assert_eq!(blob(&w.base.join("nas")), good);
    }
    let text = KeyError::NoWrappedKey.to_string();
    assert!(text.contains("hibernut key passphrase") && text.contains("hibernut key recover"), "{text}");
    // Or with the recovery key: then no passphrase is needed.
    drop(b);
    Engine::recover(&w.paths("b"), &a.store.keys().recovery_key()).unwrap();
    let mut b = w.engine("b");
    assert!(b.cfg.recovery_key_saved, "whoever types it in has it");
    assert!(!b.passphrase_set());
    assert!(!b.add_destination(w.folder("nas"), None).unwrap());
    assert!(b.passphrase_set(), "taken from the location");
    synced(&mut b);
    assert!(b.index.session(&format!("claude:{OLD}")).unwrap().is_some());
    // A computer with backups of its own can't be merged, whatever the passphrase.
    let mut c = w.engine("c");
    c.add_destination(w.folder("own"), Some(PASS)).unwrap();
    let e = c.add_destination(w.folder("nas"), Some(PASS)).unwrap_err();
    assert!(e.to_string().contains("can't be merged"), "{e:#}");
}

#[test]
fn a_changed_passphrase_gets_everywhere() {
    const NEXT: &str = "a much better one";
    let w = World::new();
    let mut a = paired(&w);
    a.add_destination(w.folder("disk"), None).unwrap();
    let mut a = w.engine("a");
    synced(&mut a);
    let mut b = w.engine("b");
    b.add_destination(w.folder("nas"), Some(PASS)).unwrap();
    synced(&mut b);
    let first = blob(&w.base.join("nas"));

    assert_eq!(code(a.set_passphrase("sevench")), Some("passphrase_short"));
    assert_eq!(blob(&w.base.join("nas")), first);
    // One of them is unplugged.
    let away = w.base.join("disk-away");
    std::fs::rename(w.base.join("disk"), &away).unwrap();
    let rep = a.set_passphrase(NEXT).unwrap();
    let ok: Vec<_> = rep.iter().map(|r| (r.destination.as_str(), r.error.is_none())).collect();
    assert_eq!(ok, [("nas", true), ("disk", false)]);
    assert!(!w.base.join("disk").exists(), "nothing is started over where the drive belongs");
    std::fs::rename(&away, w.base.join("disk")).unwrap();
    assert!(blob(&w.base.join("disk")).open(PASS).is_ok());
    synced(&mut a);
    let second = blob(&w.base.join("nas"));
    assert_eq!(blob(&w.base.join("disk")), second);
    assert!(second.newer_than(&first) && second.open(NEXT).is_ok());
    assert_eq!(code(second.open(PASS)), Some("passphrase_wrong"));

    // An older one that comes back doesn't stay, there or here.
    std::fs::write(w.base.join("disk/hibernut-store/hibernut-key.age"), first.to_bytes().unwrap()).unwrap();
    synced(&mut a);
    assert_eq!(blob(&w.base.join("disk")), second);

    // The other computer hears of it, and can change it for everyone. Its
    // clock doesn't matter.
    synced(&mut b);
    assert_eq!(WrappedKey::parse(&std::fs::read(b.paths.wrapped_key_file()).unwrap()).unwrap(), second);
    b.set_passphrase(PASS).unwrap();
    let third = blob(&w.base.join("nas"));
    assert!(third.newer_than(&second) && third.open(PASS).is_ok());
    for _ in 0..2 {
        synced(&mut a);
    }
    assert_eq!(blob(&w.base.join("disk")), third);
    assert!(Engine::open_at(w.paths("a")).unwrap().passphrase_set());

    // One made up by somebody who can write there is ignored, however new.
    let mut forged: Value = serde_json::from_slice(&third.to_bytes().unwrap()).unwrap();
    forged["updated"] = json!(i64::MAX);
    std::fs::write(w.base.join("nas/hibernut-store/hibernut-key.age"), forged.to_string()).unwrap();
    synced(&mut a);
    assert_eq!(blob(&w.base.join("nas")), third);
}

#[test]
fn originals_stay_until_the_recovery_key_is_saved() {
    let w = World::new();
    let file = w.session("a", OLD, "hi");
    let mut a = w.engine("a");
    let key = format!("claude:{OLD}");
    let keys = [key.clone()];
    a.scan(&no_progress).unwrap();
    // Looking is fine, and so is what removes nothing.
    assert_eq!(a.archive(&keys, ArchiveMode::Keep, true, &no_progress).unwrap().archived.len(), 1);
    assert!(a.archive(&["claude:nope".to_string()], ArchiveMode::Keep, false, &no_progress).unwrap().archived.is_empty());
    assert_eq!(code(a.archive(&keys, ArchiveMode::Keep, false, &no_progress)), Some("recovery_key_unconfirmed"));

    // The rest of the scheduled work goes on.
    a.add_destination(w.folder("nas"), Some(PASS)).unwrap();
    a.cfg.set_key("auto-archive", "on").unwrap();
    a.save_config().unwrap();
    let mut a = w.engine("a");
    let out = a.run_scheduled(true, &no_progress).unwrap();
    assert_eq!(out["archive_skipped"], "recovery_key_unconfirmed", "{out}");
    assert!(out.get("archive").is_none());
    assert_eq!(out["backup"]["snapshots"], 1);
    assert_eq!(out["sync"][0]["error"], Value::Null);
    assert!(file.exists());

    // An approved request of an AI can be approved again afterwards.
    hibernut::mcp::call(&mut a, "archive_sessions", &json!({})).unwrap();
    let id = a.index.requests(true).unwrap()[0].id.clone();
    assert_eq!(code(hibernut::mcp::execute_request(&mut a, &id)), Some("recovery_key_unconfirmed"));
    assert!(file.exists());
    a.cfg.recovery_key_saved = true;
    a.save_config().unwrap();
    hibernut::mcp::execute_request(&mut a, &id).unwrap();
    assert!(!file.exists());

    let file = w.session("a", NEW, "hi again");
    let out = a.run_scheduled(false, &no_progress).unwrap();
    assert!(out.get("archive_skipped").is_none());
    assert_eq!(out["archive"]["archived"][0], format!("claude:{NEW}"));
    assert!(!file.exists());
}

/// The settings say saved, but the data folder is gone and with it the key.
#[test]
fn a_new_key_isnt_saved_yet() {
    let w = World::new();
    let mut a = w.engine("a");
    a.confirm_recovery_key().unwrap();
    let paths = a.paths.clone();
    drop(a);
    assert!(Engine::open_at(paths.clone()).unwrap().cfg.recovery_key_saved);
    std::fs::remove_dir_all(&paths.data_dir).unwrap();
    assert!(!Engine::open_at(paths.clone()).unwrap().cfg.recovery_key_saved);
    assert!(!Config::load_or_init(&paths).unwrap().recovery_key_saved);
}

/// Somebody sits at a question while the settings change in the app.
#[test]
fn settings_changed_meanwhile_stay() {
    let w = World::new();
    let (mut asking, mut app) = (w.engine("a"), w.engine("a"));
    app.cfg.old_after_days = 77;
    app.save_config().unwrap();
    app.add_destination(w.folder("disk"), Some(PASS)).unwrap();
    asking.add_destination(w.folder("nas"), None).unwrap();
    let mut asking_too = w.engine("a");
    app.reload().unwrap();
    app.cfg.old_after_days = 78;
    app.save_config().unwrap();
    asking_too.confirm_recovery_key().unwrap();
    let cfg = Config::load_or_init(&w.paths("a")).unwrap();
    assert_eq!(cfg.destinations.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["disk", "nas"]);
    assert!(cfg.old_after_days == 78 && cfg.recovery_key_saved);
    // Nor is another key confirmed than the one that was shown.
    let other = w.engine("x").store.keys().recovery_key();
    let mut b = w.engine("b");
    Engine::recover(&b.paths, &other).unwrap();
    assert!(b.confirm_recovery_key().is_err() && b.add_destination(w.folder("more"), Some(PASS)).is_err());
    assert!(!w.base.join("more").exists());
}

/// `hibernut key recover` while the app runs with the key it replaces.
#[test]
fn a_replaced_key_isnt_used_any_more() {
    let w = World::new();
    w.session("a", OLD, "hi");
    let key = w.engine("x").store.keys().recovery_key();
    let mut a = w.engine("a");
    Engine::recover(&a.paths, &key).unwrap();
    assert!(a.backup(None, "auto", &no_progress).is_err(), "nothing is written with the old key");
    a.reload().unwrap();
    assert_eq!(a.store.keys().recovery_key(), key);
    a.backup(None, "auto", &no_progress).unwrap();
    // With backups here, only their own key is taken.
    let other = w.engine("y").store.keys().recovery_key();
    assert!(Engine::recover(&a.paths, &other).is_err());
    // Also when the key file was lost, and a new one made meanwhile.
    let paths = a.paths.clone();
    drop(a);
    std::fs::remove_file(paths.identity_file()).unwrap();
    assert!(Engine::open_at(paths.clone()).is_err());
    assert!(Engine::recover(&paths, &other).is_err());
    Engine::recover(&paths, &key).unwrap();
    let a = Engine::open_at(paths).unwrap();
    assert!(a.transcript(&format!("claude:{OLD}"), None).is_ok());
    assert!(a.verify(true, &no_progress).unwrap().problems.is_empty());
}

#[test]
fn many_writers_of_one_file() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("new/file.json");
    std::thread::scope(|s| {
        for n in 0..8u8 {
            let file = &file;
            s.spawn(move || {
                for _ in 0..50 {
                    // Windows doesn't replace a file that another thread is replacing.
                    let r = hibernut::util::write_atomic(file, &vec![n; 5000]);
                    assert!(r.is_ok() || cfg!(windows), "{r:?}");
                }
            });
        }
    });
    let b = std::fs::read(&file).unwrap();
    assert!(b.len() == 5000 && b.iter().all(|x| *x == b[0]));
    assert_eq!(all_of(tmp.path()).iter().filter(|e| e.1.is_some()).count(), 1, "nothing is left over");
}

// ----------------------------------------------------------- command line

fn text(o: &Output) -> String {
    format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn with_input(c: &mut Command, input: &str) -> Output {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn passphrases_on_the_command_line() {
    let w = World::new();
    w.session("a", OLD, "hi");
    let nas = w.base.join("nas");
    // Nobody to ask, and stdin stays open: it says what's missing and ends.
    let gdrive = vec!["dest", "add", "gdrive", "--client-id", "x", "--client-secret", "y"];
    for args in [vec!["dest", "add", "folder", nas.to_str().unwrap()], vec!["key", "passphrase"], gdrive] {
        let start = Instant::now();
        let mut child = w.cli("a").args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let _open = child.stdin.take();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(20) {
                child.kill().unwrap();
                panic!("{args:?} hangs");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().unwrap();
        assert!(!out.status.success());
        assert!(text(&out).contains("--passphrase-stdin") && text(&out).contains("HIBERNUT_PASSPHRASE"), "{}", text(&out));
        assert!(!nas.exists());
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let odd = std::ffi::OsStr::from_bytes(b"zebramarker\xff");
        let out = w.cli("a").args(["key", "passphrase"]).env("HIBERNUT_PASSPHRASE", odd).output().unwrap();
        assert!(!out.status.success() && text(&out).contains("HIBERNUT_PASSPHRASE") && !text(&out).contains("zebramarker"), "{}", text(&out));
    }
    let add = |who: &str, name: &str| {
        let mut c = w.cli(who);
        c.args(["dest", "add", "folder"]).arg(w.base.join(name));
        c
    };
    let out = with_input(add("a", "nas").arg("--passphrase-stdin"), "short\n");
    assert!(!out.status.success() && text(&out).contains("at least 8"), "{}", text(&out));
    let out = with_input(add("a", "nas").arg("--passphrase-stdin"), "");
    assert!(!out.status.success() && !nas.exists());
    let out = with_input(add("a", "nas").arg("--passphrase-stdin"), &format!("{PASS}\n"));
    assert!(out.status.success() && !text(&out).contains(PASS), "{}", text(&out));
    assert!(blob(&nas).open(PASS).is_ok());
    // It's set now.
    let out = add("a", "disk").stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));

    assert!(w.cli("a").arg("backup").output().unwrap().status.success());

    let out = add("b", "nas").stdin(Stdio::null()).output().unwrap();
    assert!(!out.status.success() && text(&out).contains("--passphrase-stdin"), "{}", text(&out));
    let out = add("b", "nas").env("HIBERNUT_PASSPHRASE", "wrong horse battery").output().unwrap();
    assert!(!out.status.success() && text(&out).contains("Wrong backup passphrase"), "{}", text(&out));
    let out = add("b", "nas").env("HIBERNUT_PASSPHRASE", PASS).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let out = w.cli("b").args(["sessions", "--json"]).output().unwrap();
    assert!(text(&out).contains(OLD));

    let away = w.base.join("away");
    std::fs::rename(w.base.join("disk"), &away).unwrap();
    let out = with_input(w.cli("a").args(["key", "passphrase", "--passphrase-stdin"]), "a much better one\r\n");
    assert!(!out.status.success(), "one location still has the old one");
    let t = text(&out);
    assert!(t.contains("✓ nas") && t.contains("✗ disk") && t.contains("next sync"), "{t}");
    std::fs::rename(&away, w.base.join("disk")).unwrap();
    assert!(w.cli("a").arg("sync").output().unwrap().status.success());
    assert!(blob(&w.base.join("disk")).open("a much better one").is_ok());
    let out = w.cli("a").args(["key", "passphrase"]).env("HIBERNUT_PASSPHRASE", PASS).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert!(blob(&w.base.join("disk")).open(PASS).is_ok());
}

#[test]
fn the_recovery_key_on_the_command_line() {
    let w = World::new();
    let saved = |who: &str| Config::load_or_init(&w.paths(who)).unwrap().recovery_key_saved;
    let shown = |t: &str| t.lines().find(|l| l.contains("AGE-SECRET-KEY-")).map(|l| l.trim().to_string());
    // Not for who has no terminal, such as an AI: it would end up in a log.
    for cmd in ["show", "saved"] {
        let out = w.cli("a").args(["key", cmd]).stdin(Stdio::null()).output().unwrap();
        assert!(!out.status.success() && shown(&text(&out)).is_none() && !saved("a"), "{}", text(&out));
    }
    let file = w.session("a", OLD, "hi");
    let out = w.cli("a").args(["archive", "--dry-run"]).output().unwrap();
    assert!(out.status.success() && shown(&text(&out)).is_none());
    for args in [&["archive"][..], &["archive", "--yes"], &["archive", "--yes", "--json"]] {
        let out = w.cli("a").args(args).stdin(Stdio::null()).output().unwrap();
        assert!(!out.status.success() && shown(&text(&out)).is_none() && file.exists() && !saved("a"), "{}", text(&out));
        assert!(!args.contains(&"--yes") || text(&out).contains("key export"), "{}", text(&out));
    }
    assert!(w.cli("a").args(["key", "export"]).arg(w.base.join("a.txt")).output().unwrap().status.success());
    let out = w.cli("a").args(["archive", "--yes"]).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success() && shown(&text(&out)).is_none() && !file.exists(), "{}", text(&out));

    let to = w.base.join("key.txt");
    std::fs::write(&to, "mine").unwrap();
    let export = |force: bool| w.cli("b").args(["key", "export"]).arg(&to).args(force.then_some("--force")).output().unwrap();
    let out = export(false);
    assert!(!out.status.success() && text(&out).contains("--force"), "{}", text(&out));
    assert!(std::fs::read_to_string(&to).unwrap() == "mine" && !saved("b"));
    assert!(export(true).status.success() && saved("b"));
    let exported = std::fs::read_to_string(&to).unwrap();
    assert!(exported.starts_with("AGE-SECRET-KEY-"));

    for bad in ["", "\n", "AGE-SECRET-KEY-1NOPE\n"] {
        assert!(!with_input(w.cli("c").args(["key", "recover"]), bad).status.success());
    }
    let out = with_input(w.cli("c").args(["key", "recover"]), &exported);
    assert!(out.status.success(), "{}", text(&out));
    assert!(saved("c"));
    let again = w.base.join("again.txt");
    assert!(w.cli("c").args(["key", "export"]).arg(&again).output().unwrap().status.success());
    assert_eq!(std::fs::read_to_string(&again).unwrap(), exported);
}

/// Run it at a terminal and type these answers, each once its question is there.
#[cfg(unix)]
fn answer(mut c: Command, answers: &[(&str, &str)]) -> (bool, String) {
    use std::io::Read;
    use std::os::fd::{FromRawFd, OwnedFd};
    let (mut main, mut side) = (0, 0);
    // SAFETY: openpty fills the two descriptors; each gets one owner below.
    let (main, side) = unsafe {
        assert_eq!(libc::openpty(&mut main, &mut side, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), 0);
        (OwnedFd::from_raw_fd(main), OwnedFd::from_raw_fd(side))
    };
    let mut child = c.stdin(side.try_clone().unwrap()).stdout(side.try_clone().unwrap()).stderr(side).spawn().unwrap();
    // It keeps copies of the terminal's end, which would never close then.
    drop(c);
    let mut term = std::fs::File::from(main);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut from = term.try_clone().unwrap();
    std::thread::spawn(move || {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = from.read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let (mut all, mut seen) = (vec![], 0);
    for (question, a) in answers {
        while !String::from_utf8_lossy(&all[seen..]).contains(question) {
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok(b) => all.extend(b),
                Err(_) => {
                    let _ = child.kill();
                    panic!("no {question:?} in {}", String::from_utf8_lossy(&all));
                }
            }
        }
        seen = all.len();
        term.write_all(format!("{a}\n").as_bytes()).unwrap();
    }
    while let Ok(b) = rx.recv_timeout(Duration::from_secs(30)) {
        all.extend(b);
    }
    (child.wait().unwrap().success(), String::from_utf8_lossy(&all).into_owned())
}

/// Someone at a terminal: asked twice, nothing shown.
#[cfg(unix)]
#[test]
fn typing_a_passphrase() {
    let w = World::new();
    let file = w.session("a", OLD, "hi");
    // Some AI tools can make a terminal.
    for args in [&["key", "show"][..], &["key", "saved"]] {
        let mut c = w.cli("a");
        c.args(args).env("AI_AGENT", "some-tool");
        let (ok, out) = answer(c, &[]);
        assert!(!ok && out.contains("Only the user") && !out.contains("AGE-SECRET-KEY-"), "{out}");
    }
    let add = |who: &str| {
        let mut c = w.cli(who);
        c.args(["dest", "add", "folder"]).arg(w.base.join("nas"));
        c
    };
    let (ok, out) = answer(add("a"), &[("New backup", "short"), ("New backup", PASS), ("again", "something else"), ("New backup", PASS), ("again", PASS)]);
    assert!(ok && out.contains("don't match") && !out.contains(PASS) && !out.contains("something else"), "{out}");
    assert!(blob(&w.base.join("nas")).open(PASS).is_ok());
    // A new one is asked for twice, also if stdin is said to have it.
    let mut c = w.cli("a");
    c.args(["key", "passphrase", "--passphrase-stdin"]);
    let (ok, out) = answer(c, &[("New backup", PASS), ("again", PASS)]);
    assert!(ok && !out.contains(PASS), "{out}");
    let (ok, out) = answer(add("b"), &[("passphrase: ", "wrong horse battery"), ("passphrase: ", PASS)]);
    assert!(ok && out.contains("Wrong backup passphrase") && !out.contains(PASS), "{out}");
    let (ok, out) = answer(add("c"), &[("passphrase: ", "wrong 1"), ("passphrase: ", "wrong 2"), ("passphrase: ", "wrong 3")]);
    assert!(!ok, "{out}");

    let archive = || {
        let mut c = w.cli("a");
        c.arg("archive");
        c
    };
    // No questions doesn't mean that the key is saved.
    let mut c = archive();
    c.arg("--yes");
    let (ok, out) = answer(c, &[("Have you saved", "n")]);
    assert!(ok && out.contains("AGE-SECRET-KEY-") && file.exists(), "{out}");
    assert_eq!(hibernut::redact::mask(&out).matches("AGE-SECRET-KEY-").count(), 0, "masked as it is shown");
    let (ok, out) = answer(archive(), &[("Continue?", "y"), ("Have you saved", "n")]);
    assert!(ok && out.contains("AGE-SECRET-KEY-") && file.exists(), "{out}");
    let (ok, out) = answer(archive(), &[("Continue?", "y"), ("Have you saved", "y")]);
    assert!(ok && !file.exists(), "{out}");

    let mut show = w.cli("a");
    show.args(["key", "show"]);
    assert!(answer(show, &[]).1.contains("AGE-SECRET-KEY-"));
    // What an AI asked for: only the user says yes.
    let id = "a1b2c3d4";
    let e = Engine::open_at(w.paths("a")).unwrap();
    let key = e.index.list_sessions(&Default::default()).unwrap().0[0].key.clone();
    e.index.add_request(id, "restore", &json!({"key": key}).to_string(), "Restore it").unwrap();
    drop(e);
    let approve = || {
        let mut c = w.cli("a");
        c.args(["approve", id]);
        c
    };
    let out = approve().stdin(Stdio::null()).output().unwrap();
    assert!(!out.status.success() && text(&out).contains("Only the user") && !file.exists(), "{}", text(&out));
    let (ok, out) = answer(approve(), &[("Approve?", "n")]);
    assert!(ok && !file.exists(), "{out}");
    let (ok, out) = answer(approve(), &[("Approve?", "y")]);
    assert!(ok && file.exists(), "{out}");
}

// ------------------------------------------------------------ permissions

#[cfg(unix)]
#[test]
fn only_this_user_can_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777;
    let w = World::new();
    // The usual umask, whatever this test runs with.
    let run = |who: &str, args: &[&str]| {
        let mut c = Command::new("/bin/sh");
        w.isolate(&mut c, who);
        let out = c.args(["-c", "umask 022; exec \"$0\" \"$@\"", env!("CARGO_BIN_EXE_hibernut")]).args(args).env("HIBERNUT_PASSPHRASE", PASS).stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", text(&out));
        out
    };
    let file = w.session("a", OLD, "hi");
    let shared = w.session("a", NEW, "hi");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o644)).unwrap();
    let project = file.parent().unwrap();
    std::fs::set_permissions(project, std::fs::Permissions::from_mode(0o755)).unwrap();
    // One folder the user made, one that `dest add` makes.
    let (nas, disk) = (w.base.join("nas"), w.base.join("disk"));
    std::fs::create_dir(&nas).unwrap();
    std::fs::set_permissions(&nas, std::fs::Permissions::from_mode(0o775)).unwrap();
    run("a", &["dest", "add", "folder", nas.to_str().unwrap()]);
    run("a", &["dest", "add", "folder", disk.to_str().unwrap()]);
    run("a", &["backup"]);
    run("a", &["key", "export", w.base.join("saved.txt").to_str().unwrap()]);
    run("a", &["archive", "--yes"]);
    assert!(!file.exists());
    run("a", &["restore", OLD]);
    run("a", &["restore", NEW]);
    assert_eq!((mode(&file), mode(&shared), mode(project)), (0o640, 0o644, 0o755), "restored as they were");
    run("a", &["prune"]);
    run("b", &["dest", "add", "folder", nas.to_str().unwrap()]);
    let exported = w.base.join("key.txt");
    run("a", &["key", "export", exported.to_str().unwrap()]);
    assert_eq!(mode(&exported), 0o600);

    // While it runs there are more: SQLite's -wal and -shm, the lock, the token.
    let a = Engine::open_at(w.paths("a")).unwrap();
    let _lock = a.lock().unwrap();
    hibernut::web::load_token(&a.paths).unwrap();
    a.index.kv_set("x", "y").unwrap();
    let names: Vec<String> = all_of(&a.paths.data_dir).iter().map(|e| e.0.file_name().unwrap().to_string_lossy().into_owned()).collect();
    for n in ["index.db", "index.db-wal", "index.db-shm", "hibernut.lock", "hibernut.lock-owner", "web-token", "identity.txt", "hibernut-key.age", "hibernut.json"] {
        assert!(names.iter().any(|x| x == n), "no {n} in {names:?}");
    }
    assert_eq!((mode(&nas), mode(&disk)), (0o775, 0o755), "the user's own folders");
    let mut seen = 0;
    for dir in [w.base.join("a-home"), w.base.join("b-home"), nas.join("hibernut-store"), disk.join("hibernut-store")] {
        for (p, content) in all_of(&dir) {
            seen += 1;
            assert_eq!(format!("{:o}", mode(&p)), if content.is_some() { "600" } else { "700" }, "{}", p.display());
        }
    }
    assert!(seen > 40, "{seen}");
}

// -------------------------------------------------------------------- web

struct Server {
    child: std::process::Child,
    port: u16,
    token: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(w: &World, who: &str) -> Server {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let paths = w.paths(who);
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.web.port = port;
        cfg.save(&paths).unwrap();
        let token = hibernut::web::load_token(&paths).unwrap();
        let child = w.cli(who).args(["web", "--no-open"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let s = Server { child, port, token };
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the server didn't start");
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        use std::io::Read;
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nCookie: hibernut={}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.port,
            self.token,
            body.len()
        );
        for _ in 0..4 {
            let mut resp = String::new();
            let sent = std::net::TcpStream::connect(("127.0.0.1", self.port)).and_then(|mut s| {
                s.write_all(req.as_bytes())?;
                s.read_to_string(&mut resp)
            });
            if sent.is_err() {
                // macOS resets loopback connections now and then.
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            let (head, body) = resp.split_once("\r\n\r\n").unwrap();
            return (head.split_whitespace().nth(1).unwrap().parse().unwrap(), serde_json::from_str(body).unwrap_or(json!(body)));
        }
        panic!("no answer to {method} {path}");
    }

    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.call("POST", path, Some(body))
    }

    fn job(&self) -> Value {
        for _ in 0..600 {
            let (_, j) = self.call("GET", "/api/job", None);
            if j["running"] == false {
                return j;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the job takes too long");
    }
}

#[test]
fn over_the_web() {
    let w = World::new();
    let file = w.session("a", OLD, "hi");
    drop(w.engine("a"));
    let a = Server::start(&w, "a");
    let nas = json!({"type": "folder", "path": w.base.join("nas")});
    let with = |p: &str| {
        let mut b = nas.clone();
        b["passphrase"] = json!(p);
        b
    };
    let is = |(status, body): (u16, Value), code: &str| {
        assert_eq!((status, body["code"].as_str()), (400, Some(code)), "{body}");
        assert!(!body["error"].as_str().unwrap().is_empty());
    };
    assert_eq!(a.call("GET", "/api/key/passphrase", None), (200, json!({"set": false})));
    is(a.post("/api/destinations", nas.clone()), "passphrase_new");
    is(a.post("/api/destinations", with("short")), "passphrase_short");
    assert!(!w.base.join("nas").exists());
    let (status, body) = a.post("/api/destinations", with(PASS));
    assert_eq!((status, &body["joined"]), (200, &json!(false)), "{body}");
    assert_eq!(a.call("GET", "/api/key/passphrase", None), (200, json!({"set": true})));
    // Other errors have no code.
    let (status, body) = a.post("/api/destinations", nas.clone());
    assert!(status == 400 && body.get("code").is_none() && body["error"].is_string(), "{body}");

    a.call("GET", "/api/overview", None);
    for _ in 0..200 {
        if a.call("GET", "/api/overview?scan=0", None).1["sessions"] == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Said at once, not by a job.
    is(a.post("/api/archive", json!({})), "recovery_key_unconfirmed");
    assert_eq!(a.job()["kind"], "");
    assert!(file.exists());
    let request = {
        let mut e = Engine::open_at(w.paths("a")).unwrap();
        hibernut::mcp::call(&mut e, "archive_sessions", &json!({})).unwrap();
        e.index.requests(true).unwrap()[0].id.clone()
    };
    is(a.post(&format!("/api/requests/{request}/approve"), json!({})), "recovery_key_unconfirmed");
    let (_, key) = a.call("GET", "/api/key", None);
    assert!(key["key"].as_str().unwrap().starts_with("AGE-SECRET-KEY-") && key["saved"] == false, "{key}");
    // As a file it's what `key recover` takes, and downloading it confirms nothing.
    let (status, text) = a.call("GET", "/api/key/file", None);
    let want = key["key"].as_str().unwrap().replace(' ', "") + "\n";
    assert_eq!((status, text.as_str()), (200, Some(want.as_str())));
    assert_eq!(a.call("GET", "/api/key", None).1["saved"], false);
    assert_eq!(a.post("/api/key/saved", json!({})).0, 200);
    assert_eq!(a.post(&format!("/api/requests/{request}/approve"), json!({})).0, 200);
    let j = a.job();
    assert_eq!((&j["error"], &j["code"]), (&json!(""), &json!("")), "{j}");
    assert!(!file.exists());
    assert_eq!(a.post("/api/sync", json!({})).0, 200);
    assert_eq!(a.job()["error"], "");

    drop(w.engine("b"));
    let b = Server::start(&w, "b");
    is(b.post("/api/destinations", nas.clone()), "passphrase_existing");
    is(b.post("/api/destinations", with("wrong horse battery")), "passphrase_wrong");
    assert_eq!(b.call("GET", "/api/destinations", None).1, json!([]));
    let (status, body) = b.post("/api/destinations", with(PASS));
    assert_eq!((status, &body["joined"]), (200, &json!(true)), "{body}");
    let (_, joined) = b.call("GET", "/api/key", None);
    assert_eq!((&joined["key"], &joined["saved"]), (&key["key"], &json!(false)));

    is(a.post("/api/key/passphrase", json!({"passphrase": "short"})), "passphrase_short");
    let (status, body) = a.post("/api/key/passphrase", json!({"passphrase": "a much better one"}));
    assert_eq!((status, body), (200, json!({"ok": true, "destinations": [{"destination": "nas", "error": null}]})));
    std::fs::remove_file(w.base.join("nas/hibernut-store/hibernut-key.age")).unwrap();
    drop(w.engine("c"));
    let c = Server::start(&w, "c");
    is(c.post("/api/destinations", with(PASS)), "no_wrapped_key");
    // The passphrase isn't in what the page can read.
    assert!(!a.call("GET", "/api/settings", None).1.to_string().contains(PASS));
}
