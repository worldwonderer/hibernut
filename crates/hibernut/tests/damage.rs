//! Things that break on their own: a damaged or missing search index, tool
//! folders that can't be read, and Claude Code's own cleanup. The real binary
//! with its own folders; nothing here touches those of this computer.

use hibernut::config::{Config, Destination, DestinationKind, Paths};
use hibernut::engine::{no_progress, ArchiveMode, Engine};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

const A: &str = "aaaaaaaa-1111-4222-8333-000000000001";
const B: &str = "bbbbbbbb-1111-4222-8333-000000000002";
const C: &str = "cccccccc-1111-4222-8333-000000000003";
const X: &str = "019a0000-1111-7222-8333-000000000004";
const REBUILT: &str = "The search index was damaged and has been rebuilt. Your archived sessions are intact.";

struct Pc {
    tmp: tempfile::TempDir,
}

impl Pc {
    fn new() -> Pc {
        let pc = Pc { tmp: tempfile::tempdir().unwrap() };
        for d in ["dot-claude/projects", "codex", "agy-cli", "agy-ide", "models", "home"] {
            std::fs::create_dir_all(pc.dir(d)).unwrap();
        }
        pc.configure(|cfg| {
            cfg.check_updates = false;
            cfg.agents.claude_dir = Some(pc.dir("dot-claude/projects"));
            cfg.agents.codex_dir = Some(pc.dir("codex"));
            cfg.agents.agy_cli_dir = Some(pc.dir("agy-cli"));
            cfg.agents.agy_ide_dir = Some(pc.dir("agy-ide"));
        });
        pc
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn paths(&self) -> Paths {
        Paths { config_file: self.dir("home/config.toml"), data_dir: self.dir("home/data") }
    }

    fn configure(&self, f: impl FnOnce(&mut Config)) {
        let mut cfg = Config::load_or_init(&self.paths()).unwrap();
        f(&mut cfg);
        cfg.save(&self.paths()).unwrap();
    }

    fn engine(&self) -> Engine {
        std::env::set_var("HIBERNUT_LANG", "en");
        let mut e = Engine::open_at(self.paths()).unwrap();
        e.confirm_recovery_key().unwrap();
        e
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
        c.args(args)
            .env("HIBERNUT_HOME", self.dir("home"))
            .env("HIBERNUT_AGY_CLI_DIR", self.dir("agy-cli"))
            .env("HIBERNUT_AGY_IDE_DIR", self.dir("agy-ide"))
            .env("HIBERNUT_MODEL_DIR", self.dir("models"))
            .env("HIBERNUT_LANG", "en")
            .env_remove("HIBERNUT_CLAUDE_DIR")
            .env_remove("HIBERNUT_CODEX_DIR")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> (Output, String) {
        let out = self.command(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        (out, err)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (out, err) = self.run(args);
        assert!(out.status.success(), "{args:?}\n{}\n{err}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(&[args, &["--json"]].concat())).unwrap()
    }

    /// Every session, archived or not: its id and state, sorted.
    fn states(&self) -> Vec<(String, String)> {
        let v = self.json(&["sessions", "--all"]);
        let mut out: Vec<_> = v["items"].as_array().unwrap().iter().map(|i| (text(&i["session_id"]), text(&i["state"]))).collect();
        out.sort();
        out
    }

    fn claude(&self, id: &str, project: &str, days: u64) -> PathBuf {
        let at = |s: u32| format!("2026-11-01T10:00:{s:02}Z");
        let cwd = self.dir("work").join(project);
        std::fs::create_dir_all(&cwd).unwrap();
        let lines = [
            json!({"type":"user","cwd":cwd,"sessionId":id,"timestamp":at(0),"message":{"role":"user","content":format!("why is {project} slow")}}),
            json!({"type":"assistant","cwd":cwd,"sessionId":id,"timestamp":at(5),"requestId":format!("r{id}"),"message":{"id":format!("m{id}"),"model":"claude-sonnet-4-6",
                "usage":{"input_tokens":1000,"output_tokens":50},"content":[{"type":"text","text":"compressible ".repeat(400)}]}}),
        ];
        put(&self.dir("dot-claude/projects").join(format!("-w-{project}/{id}.jsonl")), &lines, days)
    }

    fn codex(&self, id: &str, days: u64) -> PathBuf {
        let lines = [
            json!({"timestamp":"2026-11-02T09:00:00Z","type":"session_meta","payload":{"id":id,"cwd":"/w/demo","model_provider":"openai"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"delta question"}]}}),
        ];
        put(&self.dir(&format!("codex/sessions/2026/11/02/rollout-2026-11-02T09-00-00-{id}.jsonl")), &lines, days)
    }

    fn db(&self) -> PathBuf {
        self.paths().index_db()
    }

    fn aside(&self) -> PathBuf {
        self.dir("home/data/index.db.damaged")
    }
}

fn put(p: &Path, lines: &[Value], days: u64) -> PathBuf {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    let t = SystemTime::now() - Duration::from_secs(days * 86_400 + 60);
    std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
    p.to_path_buf()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn state(id: &str, state: &str) -> (String, String) {
    (id.to_string(), state.to_string())
}

/// A and B archived without a backup location, C only here; the token counts of
/// all three, and of one that was deleted since.
fn library() -> Pc {
    let pc = Pc::new();
    pc.claude(A, "demo", 40);
    pc.claude(B, "demo", 50);
    pc.claude(C, "demo", 7);
    pc.claude("dddddddd-1111-4222-8333-000000000005", "demo", 60);
    {
        let mut e = pc.engine();
        e.scan(&no_progress).unwrap();
        e.scan_usage(&no_progress).unwrap();
        e.archive(&[format!("claude:{A}"), format!("claude:{B}")], ArchiveMode::Keep, false, &no_progress).unwrap();
        e.delete(&["claude:dddddddd-1111-4222-8333-000000000005".into()], &no_progress).unwrap();
        e.cfg.set_key("auto-archive", "off").unwrap();
        e.save_config().unwrap();
        // All of it in the file itself.
        e.index.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    }
    pc
}

/// Overwrite a part of a file.
fn scribble(path: &Path, at: u64, len: usize) {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::File::options().write(true).open(path).unwrap();
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(&vec![0xa5; len]).unwrap();
}

/// The first page of a table, so that anything that reads it fails.
fn break_table(pc: &Pc, table: &str) {
    let db = rusqlite::Connection::open(pc.db()).unwrap();
    let (page, size): (u64, u64) =
        db.query_row("SELECT rootpage, (SELECT page_size FROM pragma_page_size) FROM sqlite_schema WHERE name=?", [table], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    drop(db);
    assert!(page > 1);
    scribble(&pc.db(), (page - 1) * size, size as usize);
}

fn tokens(pc: &Pc) -> i64 {
    pc.json(&["usage", "--range", "all"])["total"]["input"].as_i64().unwrap()
}

fn check_library(pc: &Pc) {
    assert_eq!(pc.states(), [state(A, "archived"), state(B, "archived"), state(C, "local")]);
    pc.ok(&["restore", A]);
    assert!(pc.dir("dot-claude/projects").join(format!("-w-demo/{A}.jsonl")).exists());
    assert_eq!(pc.states()[0], state(A, "local"));
}

/// Whatever command comes first after the damage does its work, says one line
/// about it, and nothing is lost.
#[test]
fn a_damaged_index_is_made_again() {
    let commands: [&[&str]; 6] = [&["status"], &["sessions"], &["reindex"], &["verify"], &["show", A], &["devices"]];
    for (i, args) in commands.into_iter().enumerate() {
        for header in [true, false] {
            let pc = library();
            assert_eq!(tokens(&pc), 4000);
            match header {
                true => scribble(&pc.db(), 0, 100),
                // Whichever of these a command reads first.
                false => ["sessions", "snapshots", "chunks", "packs", "devices"].into_iter().for_each(|t| break_table(&pc, t)),
            }
            let damaged = std::fs::read(pc.db()).unwrap();
            let (out, err) = pc.run(args);
            assert!(out.status.success(), "{args:?} {header}: {err}");
            assert_eq!(err.matches(REBUILT).count(), 1, "{args:?} {header}: {err}");
            assert_eq!(std::fs::read(pc.aside()).unwrap(), damaged, "the damaged one is kept");
            let (_, err) = pc.run(args);
            assert!(!err.contains("rebuilt"), "only once: {err}");
            // Those of the deleted session are only in the index.
            assert_eq!(tokens(&pc), if header { 3000 } else { 4000 });
            if i == 0 {
                check_library(&pc);
            }
        }
    }
}

/// index.db was deleted or emptied; with or without what SQLite keeps beside it.
#[test]
fn a_missing_index_is_made_again() {
    for how in ["all", "main", "empty"] {
        let pc = library();
        // With a log that isn't in the file yet.
        let e = pc.engine();
        e.index.kv_set("x", "y").unwrap();
        let keep = |end: &str| (pc.dir(&format!("home/data/index.db{end}")), std::fs::read(pc.dir(&format!("home/data/index.db{end}"))).unwrap());
        let logs = [keep("-wal"), keep("-shm")];
        drop(e);
        if how == "empty" {
            std::fs::write(pc.db(), b"").unwrap();
        } else {
            std::fs::remove_file(pc.db()).unwrap();
        }
        for (path, bytes) in logs.iter().filter(|_| how != "all") {
            std::fs::write(path, bytes).unwrap();
        }
        let (out, err) = pc.run(&["sessions"]);
        assert!(out.status.success(), "{how}: {err}");
        assert!(err.contains("The search index was missing and has been rebuilt. Your archived sessions are intact."), "{how}: {err}");
        check_library(&pc);
        assert!(!pc.aside().exists());
    }
}

/// Nothing is said on a first run, and with nothing archived nothing is claimed.
#[test]
fn a_first_run_is_no_accident() {
    let pc = Pc::new();
    pc.claude(A, "demo", 40);
    let (out, err) = pc.run(&["sessions"]);
    assert!(out.status.success() && !err.contains("index"), "{err}");
    scribble(&pc.db(), 0, 100);
    let (_, err) = pc.run(&["sessions"]);
    assert!(err.contains("was damaged and has been rebuilt.") && !err.contains("intact"), "{err}");
}

/// A version that can't be read either is not called intact.
#[test]
fn what_cant_be_read_is_said() {
    let pc = library();
    let list = walk(&pc.dir("home/data/store/snapshots")).remove(0);
    std::fs::write(list, b"not a list").unwrap();
    std::fs::remove_file(pc.db()).unwrap();
    let (_, err) = pc.run(&["sessions"]);
    assert!(err.contains("But 1 saved version(s) can't be read") && !err.contains("intact"), "{err}");
}

/// The list of the versions is there, but not what is in them.
#[test]
fn archives_without_content_are_not_intact() {
    let pc = library();
    std::fs::remove_dir_all(pc.dir("home/data/store/packs")).unwrap();
    std::fs::remove_file(pc.db()).unwrap();
    let (_, err) = pc.run(&["sessions"]);
    assert!(err.contains("But 2 saved version(s) can't be read") && !err.contains("intact"), "{err}");
}

/// The list of one pack is damaged as well: only what is in that one is lost.
#[test]
fn a_damaged_pack_list_costs_only_its_pack() {
    for (backed_up, gone) in [(false, false), (false, true), (true, false)] {
        let pc = Pc::new();
        let all = [(A, "one"), (B, "two"), (C, "three")];
        let mut e = pc.engine();
        for (id, project) in all {
            pc.claude(id, project, 40);
            // So that each is in a pack of its own.
            e.archive(&[format!("claude:{id}")], ArchiveMode::Keep, false, &no_progress).unwrap();
        }
        let kind = |dir: &str| DestinationKind::Folder { path: pc.dir(dir) };
        if backed_up {
            e.add_destination(Destination { name: "nas".into(), kind: kind("nas") }, Some("correct horse battery")).unwrap();
            assert!(e.sync(&no_progress).unwrap()[0].error.is_none());
        }
        drop(e);
        let lists = walk(&pc.dir("home/data/store/index"));
        assert_eq!(lists.len(), 3);
        std::fs::write(&lists[0], b"not a list").unwrap();
        // One of the versions that can't even be opened doesn't stop it either.
        let version = walk(&pc.dir("home/data/store/snapshots")).remove(0);
        let whole = std::fs::read(&version).unwrap();
        if gone {
            #[cfg(unix)]
            chmod(&version, 0o000);
            #[cfg(not(unix))]
            std::fs::write(&version, b"not a version").unwrap();
        }
        std::fs::remove_file(pc.db()).unwrap();
        let (out, err) = pc.run(&["sessions"]);
        assert!(out.status.success(), "{err}");
        let archived = pc.states().into_iter().filter(|s| s.1 == "archived").count();
        if backed_up {
            assert!(archived == 3 && err.contains("intact"), "{err}");
            continue;
        }
        assert!(err.contains("saved version(s) can't be read"), "{err}");
        assert!(if gone { archived >= 1 } else { archived == 2 && err.contains("But 1 ") }, "{archived} {err}");
        // Nor does it get in the way of a backup later on.
        if gone {
            #[cfg(unix)]
            chmod(&version, 0o600);
            std::fs::write(&version, whole).unwrap();
        }
        let mut e = pc.engine();
        e.add_destination(Destination { name: "nas".into(), kind: kind("nas") }, Some("correct horse battery")).unwrap();
        for _ in 0..2 {
            let rep = e.sync(&no_progress).unwrap();
            assert!(rep[0].error.is_none(), "{:?}", rep[0].error);
        }
    }
}

/// The only copy is on a drive that isn't connected while the index is made
/// again. It still counts as moved out, so the drive can't be forgotten.
#[test]
fn moved_out_sessions_stay_so_without_their_drive() {
    let pc = Pc::new();
    pc.claude(A, "one", 40);
    let key = format!("claude:{A}");
    let mut e = pc.engine();
    let kind = DestinationKind::Folder { path: pc.dir("drive") };
    e.add_destination(Destination { name: "drive".into(), kind }, Some("correct horse battery")).unwrap();
    assert_eq!(e.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    drop(e);
    std::fs::rename(pc.dir("drive"), pc.dir("unplugged")).unwrap();
    std::fs::remove_file(pc.db()).unwrap();

    let mut e = pc.engine();
    let row = e.index.session(&key).unwrap().unwrap();
    assert!(row.state.as_str() == "moved" && row.archived_at > 0, "{row:?}");
    let refused = e.remove_destination("drive").unwrap_err().to_string();
    assert!(refused.contains("Archived sessions that exist only in “drive”: 1"), "{refused}");

    std::fs::rename(pc.dir("unplugged"), pc.dir("drive")).unwrap();
    assert!(e.sync(&no_progress).unwrap()[0].error.is_none());
    assert_eq!(pc.states(), [state(A, "moved")]);
    pc.ok(&["restore", A]);
    assert_eq!(pc.states(), [state(A, "local")]);
}

/// Until the drive is back nobody can say that they are intact, only where they
/// are. Then they can be read right away, also without a sync before.
#[test]
fn moved_out_sessions_wait_for_their_drive() {
    let pc = Pc::new();
    let files = [pc.claude(A, "one", 40), pc.claude(B, "two", 40)];
    let mut e = pc.engine();
    let kind = DestinationKind::Folder { path: pc.dir("drive") };
    e.add_destination(Destination { name: "drive".into(), kind }, Some("correct horse battery")).unwrap();
    let keys = [format!("claude:{A}"), format!("claude:{B}")];
    assert_eq!(e.archive(&keys, ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 2);
    drop(e);
    std::fs::rename(pc.dir("drive"), pc.dir("unplugged")).unwrap();
    std::fs::remove_file(pc.db()).unwrap();

    let (_, err) = pc.run(&["sessions"]);
    assert!(err.contains("rebuilt. 2 archived session(s) couldn't be checked, because a backup location isn't connected."), "{err}");
    for cmd in ["show", "restore"] {
        let (out, err) = pc.run(&[cmd, A]);
        assert!(!out.status.success() && err.contains("stored only in the backup location “drive”"), "{cmd}: {err}");
    }
    let status = pc.ok(&["status"]);
    assert!(!status.contains("nothing backed up yet"), "{status}");

    std::fs::rename(pc.dir("unplugged"), pc.dir("drive")).unwrap();
    pc.ok(&["restore", A]);
    assert!(files[0].exists());

    // The same if it's read first, or archived on this computer instead.
    for read in [true, false] {
        std::fs::rename(pc.dir("drive"), pc.dir("unplugged")).unwrap();
        std::fs::remove_file(pc.db()).unwrap();
        let mut e = pc.engine();
        std::fs::rename(pc.dir("unplugged"), pc.dir("drive")).unwrap();
        if read {
            assert!(pc.ok(&["show", B]).contains("why is two slow"));
            continue;
        }
        let rep = e.archive(&keys[1..], ArchiveMode::Keep, false, &no_progress).unwrap();
        assert_eq!(rep.archived, keys[1..], "{rep:?}");
    }
}

/// What it needs isn't known here, so it doesn't count as being here.
#[test]
fn a_drive_is_kept_for_what_isnt_known_to_be_here() {
    let pc = Pc::new();
    pc.claude(A, "one", 40);
    let mut e = pc.engine();
    let kind = DestinationKind::Folder { path: pc.dir("drive") };
    e.add_destination(Destination { name: "drive".into(), kind }, Some("correct horse battery")).unwrap();
    e.archive(&[format!("claude:{A}")], ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(e.sync(&no_progress).unwrap()[0].error.is_none());
    e.index.conn.execute("DELETE FROM chunks", []).unwrap();
    let refused = e.remove_destination("drive");
    assert!(refused.is_err());
    assert_eq!(pc.states(), [state(A, "archived")]);
}

/// An unplugged drive's empty folder isn't started anew, also if making the
/// index again was cut short.
#[test]
fn an_empty_folder_is_no_backup_after_all() {
    for cut_short in [false, true] {
        let pc = Pc::new();
        pc.claude(A, "one", 40);
        let mut e = pc.engine();
        let kind = DestinationKind::Folder { path: pc.dir("drive") };
        e.add_destination(Destination { name: "drive".into(), kind }, Some("correct horse battery")).unwrap();
        e.archive(&[format!("claude:{A}")], ArchiveMode::Keep, false, &no_progress).unwrap();
        assert!(e.sync(&no_progress).unwrap()[0].error.is_none());
        drop(e);
        std::fs::rename(pc.dir("drive"), pc.dir("unplugged")).unwrap();
        std::fs::create_dir(pc.dir("drive")).unwrap();
        std::fs::remove_file(pc.db()).unwrap();
        let mut e = pc.engine();
        if cut_short {
            // Up to the packs, and nothing after that.
            e.index.conn.execute("DELETE FROM kv", []).unwrap();
            e.index.conn.execute("DELETE FROM sessions", []).unwrap();
            e.index.conn.execute("DELETE FROM snapshots", []).unwrap();
            e.index.kv_set("new", "1").unwrap();
            drop(e);
            e = pc.engine();
            assert_eq!(pc.states(), [state(A, "archived")]);
        }
        let rep = e.sync(&no_progress).unwrap();
        assert!(rep[0].error.as_ref().is_some_and(|e| e.contains("are gone")), "{cut_short}: {:?}", rep[0]);
        assert!(walk(&pc.dir("drive")).is_empty());
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).unwrap().flatten().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] }).collect()
}

/// Several programs run into the damage at once: one makes the new index, and
/// none puts that one aside again.
#[test]
fn only_one_makes_the_new_index() {
    for header in [true, false] {
        let pc = library();
        if header { scribble(&pc.db(), 0, 100) } else { break_table(&pc, "sessions") }
        let damaged = std::fs::read(pc.db()).unwrap();
        // The page that was broken; one that makes the damage out last may have
        // written to others before.
        let page = damaged.chunks(4096).position(|p| p[..100].iter().all(|b| *b == 0xa5)).unwrap() * 4096;
        let runs: Vec<_> = (0..6)
            .map(|i| pc.command(&[if i % 2 == 0 { "sessions" } else { "status" }, "--json"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap())
            .collect();
        let mut said = 0;
        for r in runs {
            let out = r.wait_with_output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr).to_string();
            assert!(out.status.success(), "{err}");
            said += err.matches(REBUILT).count();
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert!(v["put_away_sessions"] == 2 || v["items"].as_array().is_some_and(|i| !i.is_empty()), "{v}");
        }
        assert_eq!(said, 1);
        // The damaged one is put aside, and not the one that took its place.
        assert_eq!(std::fs::read(pc.aside()).unwrap()[page..page + 100], damaged[page..page + 100]);
        check_library(&pc);
    }
}

/// Only what SQLite calls damage, and only if it's so.
#[test]
fn a_whole_index_stays() {
    use hibernut::index::is_damaged;
    let sqlite = |code| anyhow::Error::from(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)).context("while reading");
    for (code, yes) in [(rusqlite::ffi::SQLITE_CORRUPT, true), (rusqlite::ffi::SQLITE_NOTADB, true), (rusqlite::ffi::SQLITE_BUSY, false),
        (rusqlite::ffi::SQLITE_LOCKED, false), (rusqlite::ffi::SQLITE_CANTOPEN, false), (rusqlite::ffi::SQLITE_READONLY, false),
        (rusqlite::ffi::SQLITE_PERM, false), (rusqlite::ffi::SQLITE_FULL, false), (rusqlite::ffi::SQLITE_IOERR, false)] {
        assert_eq!(is_damaged(&sqlite(code)), yes, "{code}");
    }
    assert!(!is_damaged(&anyhow::anyhow!("database disk image is malformed")));

    // Another process was faster, and this error is from before.
    let pc = library();
    assert!(Engine::mended(&pc.paths(), &sqlite(rusqlite::ffi::SQLITE_CORRUPT)).unwrap());
    assert!(!pc.aside().exists());
    assert!(!Engine::mended(&pc.paths(), &sqlite(rusqlite::ffi::SQLITE_BUSY)).unwrap());
    check_library(&pc);
}

#[test]
#[cfg(unix)]
fn an_index_that_may_not_be_read_stays() {
    use std::os::unix::fs::PermissionsExt;
    let pc = library();
    std::fs::set_permissions(pc.db(), std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root may read everything.
    if std::fs::File::open(pc.db()).is_ok() {
        return;
    }
    let (out, _) = pc.run(&["sessions"]);
    assert!(!out.status.success() && !pc.aside().exists());
    std::fs::set_permissions(pc.db(), std::fs::Permissions::from_mode(0o600)).unwrap();
    check_library(&pc);
}

/// Notes that only the index has: what was being done with a session's files.
#[test]
fn notes_are_saved_from_a_damaged_index() {
    let pc = library();
    pc.engine().index.kv_set("title:claude:x", "its own title").unwrap();
    {
        let e = pc.engine();
        e.index.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    }
    break_table(&pc, "sessions");
    let e = {
        pc.ok(&["sessions"]);
        pc.engine()
    };
    assert_eq!(e.index.kv_get("title:claude:x").unwrap().as_deref(), Some("its own title"));
    assert!(e.overview().unwrap().index_rebuilt.is_some_and(|r| r.damaged && r.stored && r.unreadable == 0));
}

struct Web {
    child: std::process::Child,
    port: u16,
    token: String,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Web {
    fn start(pc: &Pc) -> Web {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        pc.configure(|c| c.web.port = port);
        let token = hibernut::web::load_token(&pc.paths()).unwrap();
        let child = pc.command(&["web", "--no-open"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        Web { child, port, token }
    }

    /// Ask until the answer is right.
    fn wait(&self, path: &str, right: impl Fn(&Value) -> bool) -> Value {
        use std::io::{Read, Write};
        let mut last = String::new();
        for _ in 0..600 {
            let req = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nx-hibernut-token: {}\r\n\r\n", self.port, self.token);
            let mut resp = String::new();
            let _ = std::net::TcpStream::connect(("127.0.0.1", self.port)).and_then(|mut s| s.write_all(req.as_bytes()).and_then(|()| s.read_to_string(&mut resp)));
            if let Some(v) = resp.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str::<Value>(b).ok()) {
                if right(&v) {
                    return v;
                }
            }
            last = resp;
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("{path}: {last}");
    }
}

/// The app starts with a damaged index, and goes on when the index is damaged,
/// deleted or replaced by another process while it runs.
#[test]
fn the_app_gets_over_it() {
    let pc = library();
    scribble(&pc.db(), 0, 100);
    let web = Web::start(&pc);
    let whole = |v: &Value| v["put_away_sessions"] == 2 && v["here"] == 1 && v["scanning"]["running"] == false;
    let o = web.wait("/api/overview", whole);
    assert_eq!((o["index_rebuilt"]["damaged"].clone(), o["index_rebuilt"]["stored"].clone()), (json!(true), json!(true)));

    // Windows doesn't let anyone touch a database that is open.
    if cfg!(windows) {
        return;
    }
    let first = o["index_rebuilt"]["at"].clone();
    let again = |v: &Value| whole(v) && v["index_rebuilt"]["at"] != first;
    // The app notices by itself.
    std::fs::remove_file(pc.db()).unwrap();
    let o = web.wait("/api/overview", again);
    assert_eq!(o["index_rebuilt"]["damaged"], json!(true), "the copy of the damaged one is still there");
    let second = o["index_rebuilt"]["at"].clone();
    // The command line replaces it.
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        std::fs::remove_file(pc.dir("home/data").join(f)).unwrap();
    }
    check_library(&pc);
    web.wait("/api/overview", |v| v["here"] == 2 && v["index_rebuilt"]["at"] != second);
}

/// A conversation with pictures is open while the index is gone and another
/// program has the lock: nothing waits for that.
#[test]
#[cfg(unix)]
fn a_picture_doesnt_hold_up_the_app() {
    let pc = library();
    let web = Web::start(&pc);
    web.wait("/api/overview", |v| v["put_away_sessions"] == 2 && v["scanning"]["running"] == false);
    let lock = hibernut::lock::FileLock::acquire(&pc.paths().lock_file()).unwrap();
    std::fs::remove_file(pc.db()).unwrap();
    let t0 = std::time::Instant::now();
    web.wait(&format!("/api/session/claude:{A}/picture/0/0"), |v| v["code"].is_string());
    web.wait("/api/overview", |v| v["put_away_sessions"] == 0);
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    drop(lock);
    web.wait("/api/overview", |v| v["put_away_sessions"] == 2);
}

// ------------------------------------------------ folders that can't be read

#[cfg(unix)]
fn chmod(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// All of a tool's folder, one project in it, or a part of Codex's.
#[test]
#[cfg(unix)]
fn sessions_in_a_folder_that_cant_be_read_stay() {
    for dir in ["dot-claude/projects", "dot-claude/projects/-w-one", "codex", "codex/sessions/2026/11"] {
        for backed_up in [false, true] {
            let pc = Pc::new();
            pc.claude(A, "one", 5);
            pc.codex(X, 5);
            let mut e = pc.engine();
            if backed_up {
                let kind = DestinationKind::Folder { path: pc.dir("nas") };
                e.add_destination(Destination { name: "nas".into(), kind }, Some("correct horse battery")).unwrap();
                e.backup(None, "manual", &no_progress).unwrap();
            }
            e.scan(&no_progress).unwrap();
            chmod(&pc.dir(dir), 0o000);
            if std::fs::read_dir(pc.dir(dir)).is_ok() {
                return; // root may read everything
            }
            // One that comes meanwhile is found all the same.
            let other = if dir.starts_with("codex") { pc.claude(B, "two", 5) } else { pc.codex("019a0000-1111-7222-8333-000000000005", 5) };
            let there = e.scan(&no_progress);
            let key = if dir.starts_with("codex") { format!("codex:{X}") } else { format!("claude:{A}") };
            let deleted = e.delete(std::slice::from_ref(&key), &no_progress);
            let status = pc.ok(&["status"]);
            let (shown, why) = pc.run(&["show", &key]);
            chmod(&pc.dir(dir), 0o755);

            let rep = there.unwrap();
            assert_eq!((rep.gone, rep.found, rep.unread.len()), (0, 2, 1), "{dir}");
            assert!(other.exists());
            let row = e.index.session(&key).unwrap().unwrap();
            assert_eq!((row.state.as_str(), e.index.has_text(&key).unwrap()), ("local", true), "{dir} {backed_up}");
            let rep = deleted.unwrap();
            assert!(rep.deleted.is_empty() && rep.skipped_other[0].1.contains("permission denied"), "{:?}", rep.skipped_other);
            let line = format!("{}: folder can't be read (permission denied): ", if dir.starts_with("codex") { "Codex" } else { "Claude Code" });
            assert!(status.contains(&line) && status.contains(&*pc.dir(dir).to_string_lossy()), "{status}");
            assert_eq!(e.overview().unwrap().unread.len(), 1);
            assert_eq!((shown.status.success(), why.contains(&line)), (backed_up, !backed_up), "{why}");

            // Readable again: nothing is left of it.
            let rep = e.scan(&no_progress).unwrap();
            assert_eq!((rep.changed, rep.gone, rep.unread.len()), (0, 0, 0), "{dir}");
            assert!(!pc.ok(&["status"]).contains("can't be read"));
        }
    }
}

/// The index is made again meanwhile: what only a backup tells of is still here,
/// until a scan can see that it isn't.
#[test]
#[cfg(unix)]
fn a_new_index_doesnt_call_them_gone() {
    let pc = Pc::new();
    let (a, b) = (pc.claude(A, "one", 5), pc.claude(B, "two", 5));
    let mut e = pc.engine();
    let kind = DestinationKind::Folder { path: pc.dir("nas") };
    e.add_destination(Destination { name: "nas".into(), kind }, Some("correct horse battery")).unwrap();
    e.backup(None, "manual", &no_progress).unwrap();
    drop(e);
    // One really is gone.
    std::fs::remove_file(b).unwrap();
    let dir = a.parent().unwrap();
    chmod(dir, 0o000);
    if std::fs::read_dir(dir).is_ok() {
        return; // root may read everything
    }
    std::fs::remove_file(pc.db()).unwrap();
    let states = pc.states();
    chmod(dir, 0o755);
    assert_eq!(states, [state(A, "local"), state(B, "gone")]);
    std::fs::remove_file(a).unwrap();
    pc.engine().scan(&no_progress).unwrap();
    assert_eq!(pc.states()[0], state(A, "gone"));
}

/// A tool whose folder isn't there is not installed (any more).
#[test]
fn a_folder_that_is_gone_is_no_problem() {
    let pc = Pc::new();
    pc.claude(A, "one", 5);
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    std::fs::remove_dir_all(pc.dir("dot-claude")).unwrap();
    let rep = e.scan(&no_progress).unwrap();
    assert!(rep.unread.is_empty() && e.index.session(&format!("claude:{A}")).unwrap().is_none());
    assert!(e.claude_cleanup().is_none());
}

/// A terminal has CODEX_HOME and CLAUDE_CONFIG_DIR, the background service
/// doesn't: both use the folders that were found first.
#[test]
fn every_process_uses_the_same_folders() {
    let pc = Pc::new();
    pc.configure(|c| (c.agents.claude_dir, c.agents.codex_dir) = (None, None));
    pc.claude(A, "one", 5);
    pc.codex(X, 5);
    let both = |c: &mut Command| {
        let v: Value = serde_json::from_slice(&c.output().unwrap().stdout).unwrap();
        v["items"].as_array().unwrap().len()
    };
    let list = ["sessions", "--json"];
    assert_eq!(both(pc.command(&list).env("CODEX_HOME", pc.dir("codex")).env("CLAUDE_CONFIG_DIR", pc.dir("dot-claude"))), 2);
    assert_eq!(both(&mut pc.command(&list)), 2);
    assert_eq!(both(pc.command(&list).env("CODEX_HOME", pc.dir("agy-ide")).env("CLAUDE_CONFIG_DIR", pc.dir("agy-ide"))), 2);

    // Changed on purpose.
    let elsewhere = pc.dir("codex2");
    assert!(!pc.run(&["settings", "codex-dir", &elsewhere.to_string_lossy()]).0.status.success());
    std::fs::create_dir_all(&elsewhere).unwrap();
    pc.ok(&["settings", "codex-dir", &elsewhere.to_string_lossy()]);
    assert!(pc.ok(&["settings", "codex-dir"]).contains(&*elsewhere.to_string_lossy()));
    assert_eq!(both(&mut pc.command(&list)), 1);
    assert!(pc.command(&["settings", "codex-dir", "auto"]).env("CODEX_HOME", pc.dir("codex")).status().unwrap().success());
    assert_eq!(both(&mut pc.command(&list)), 2);
}

// -------------------------------------------------- Claude Code's own cleanup

/// Said only while Claude Code may be faster than hibernut.
#[test]
fn a_gap_before_claudes_cleanup() {
    let pc = Pc::new();
    pc.claude(A, "one", 5);
    let mut e = pc.engine();
    let settings = pc.dir("dot-claude/settings.json");
    let gap = |e: &Engine| e.claude_cleanup().map(|c| (c.days, c.gap, c.archive_days)).unwrap();
    // Not chosen yet, off, or no sooner than Claude Code.
    assert_eq!(gap(&e), (30, true, Some(14)));
    e.cfg.set_key("auto-archive", "off").unwrap();
    assert!(gap(&e).1);
    e.cfg.set_key("auto-archive", "30").unwrap();
    assert!(gap(&e).1);
    e.save_config().unwrap();
    let status = pc.ok(&["status"]);
    assert!(status.contains("Claude Code itself deletes sessions not modified for 30 days") && status.contains("auto-archive 14"), "{status}");

    e.cfg.set_key("auto-archive", "29").unwrap();
    assert!(!gap(&e).1);
    e.save_config().unwrap();
    assert!(!pc.ok(&["status"]).contains("Claude Code itself"));
    // Early enough, but nothing gets archived like this.
    let held = |e: &Engine| e.claude_cleanup().map(|c| (c.gap, c.held_by)).unwrap();
    e.cfg.recovery_key_saved = false;
    assert_eq!(held(&e), (true, Some("recovery_key")));
    e.save_config().unwrap();
    let status = pc.ok(&["status"]);
    assert!(status.contains("once you have saved your recovery key") && !status.contains("auto-archive 14"), "{status}");
    (e.cfg.recovery_key_saved, e.cfg.paused) = (true, true);
    assert_eq!(held(&e), (true, Some("paused")));
    e.save_config().unwrap();
    assert!(pc.ok(&["status"]).contains("hibernut is paused"));
    e.cfg.paused = false;
    assert_eq!(held(&e), (false, None));

    std::fs::write(&settings, r#"{"cleanupPeriodDays": 10}"#).unwrap();
    assert_eq!(gap(&e), (10, true, Some(7)));
    e.cfg.set_key("auto-archive", "off").unwrap();
    std::fs::write(&settings, r#"{"cleanupPeriodDays": 99999}"#).unwrap();
    assert!(e.claude_cleanup().is_none(), "the user has raised it");
    std::fs::write(&settings, r#"{"cleanupPeriodDays": 10}"#).unwrap();
    // Backed up every few minutes: that is a copy too.
    e.save_config().unwrap();
    let kind = DestinationKind::Folder { path: pc.dir("nas") };
    e.add_destination(Destination { name: "nas".into(), kind }, Some("correct horse battery")).unwrap();
    assert!(!gap(&e).1);
    // Backing up doesn't need the recovery key, but it does stop for a pause.
    e.cfg.recovery_key_saved = false;
    assert_eq!(held(&e), (false, None));
    e.cfg.paused = true;
    assert_eq!(held(&e), (true, Some("paused")));
    e.cfg.paused = false;
    e.cfg.auto_backup = false;
    assert!(gap(&e).1);
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), r#"{"cleanupPeriodDays": 10}"#);
}

/// The receipt of a session that Claude Code would soon delete again says so.
#[test]
fn an_old_session_is_restored() {
    let pc = library();
    let (old, new) = (pc.json(&["restore", A]), pc.ok(&["restore", B]));
    assert_eq!(old["cleanup_days"], 30);
    assert!(new.contains("Continue it soon: Claude Code deletes sessions unused for 30 days. The archived copy stays."), "{new}");

    let pc = library();
    std::fs::write(pc.dir("dot-claude/settings.json"), r#"{"cleanupPeriodDays": 45}"#).unwrap();
    assert!(!pc.ok(&["restore", A]).contains("Continue it soon"));
    assert!(pc.ok(&["restore", B]).contains("unused for 45 days"));
}

/// Without `--deep` packs aren't read, but one that is gone, empty or cut short
/// is noticed.
#[test]
fn a_quick_check_looks_for_the_packs() {
    let pc = library();
    let out = pc.ok(&["verify"]);
    assert!(out.contains("The records of all 2 versions can be read") && out.contains("hibernut verify --deep"), "{out}");
    let deep = pc.ok(&["verify", "--deep"]);
    assert!(deep.contains("All 2 versions and") && deep.contains("every chunk decrypted and checked"), "{deep}");

    let pack = walk(&pc.dir("home/data/store/packs")).remove(0);
    let whole = std::fs::read(&pack).unwrap();
    for (left, said) in [(Some(whole.len() / 3), "is incomplete"), (Some(0), "is incomplete"), (None, "is missing")] {
        match left {
            Some(n) => std::fs::write(&pack, &whole[..n]).unwrap(),
            None => std::fs::remove_file(&pack).unwrap(),
        }
        for how in [&["verify"][..], &["verify", "--deep"]] {
            let (out, _) = pc.run(how);
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            assert!(out.status.code() == Some(2) && text.contains(said) && text.contains("Found 1 issues"), "{left:?} {how:?}: {text}");
        }
    }
    // Only its content is wrong: that takes the full check.
    let mut bad = whole.clone();
    let mid = bad.len() / 2;
    bad[mid] ^= 1;
    std::fs::write(&pack, &bad).unwrap();
    pc.ok(&["verify"]);
    assert_eq!(pc.run(&["verify", "--deep"]).0.status.code(), Some(2));
    std::fs::write(&pack, whole).unwrap();
    pc.ok(&["verify", "--deep"]);
}

/// A backup location that isn't connected can't be checked, and that is said.
#[test]
fn a_check_without_the_drive_is_no_pass() {
    let pc = Pc::new();
    pc.claude(A, "one", 40);
    let mut e = pc.engine();
    let kind = DestinationKind::Folder { path: pc.dir("drive") };
    e.add_destination(Destination { name: "drive".into(), kind }, Some("correct horse battery")).unwrap();
    assert_eq!(e.archive(&[format!("claude:{A}")], ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    drop(e);
    pc.ok(&["verify"]);
    // One pack there is cut short.
    let pack = walk(&pc.dir("drive/hibernut-store/packs")).remove(0);
    let whole = std::fs::read(&pack).unwrap();
    std::fs::write(&pack, &whole[..10]).unwrap();
    let (out, _) = pc.run(&["verify"]);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.code() == Some(2) && text.contains("drive: backup pack"), "{text}");
    std::fs::write(&pack, whole).unwrap();
    std::fs::rename(pc.dir("drive"), pc.dir("unplugged")).unwrap();
    for how in [&["verify"][..], &["verify", "--deep"]] {
        let (out, _) = pc.run(how);
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.status.code() == Some(2) && text.contains("Couldn't connect to drive") && text.contains("1 backup pack(s) aren't on this computer"), "{text}");
    }
}

/// The record of a version is damaged or gone, but the index still has it: it's
/// written again, before the index is lost too.
#[test]
fn a_check_writes_damaged_records_again() {
    for deep in [false, true] {
        let pc = library();
        let lists = walk(&pc.dir("home/data/store/snapshots"));
        std::fs::write(&lists[0], b"cut short").unwrap();
        std::fs::remove_file(&lists[1]).unwrap();
        let how = if deep { &["verify", "--deep"][..] } else { &["verify"] };
        let out = pc.ok(how);
        assert!(out.contains("The record of 2 version(s) was damaged or missing and has been written again."), "{out}");
        assert!(!pc.ok(how).contains("written again"));
        std::fs::remove_file(pc.db()).unwrap();
        let (_, err) = pc.run(&["sessions"]);
        assert!(err.contains("Your archived sessions are intact."), "{err}");
        pc.ok(&["restore", A, "--project-dir", pc.tmp.path().to_str().unwrap()]);
    }
}

/// Nobody has it any more: then a check says so, and the count of what was
/// loaded doesn't include it.
#[test]
fn a_record_that_is_lost_is_counted_as_lost() {
    let pc = library();
    std::fs::write(walk(&pc.dir("home/data/store/snapshots")).remove(0), b"cut short").unwrap();
    std::fs::remove_file(pc.db()).unwrap();
    pc.run(&["sessions"]);
    let (out, _) = pc.run(&["verify"]);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.code() == Some(2) && text.contains("1 saved version(s) can't be restored"), "{text}");
    let out = pc.ok(&["reindex"]);
    assert!(out.contains("Loaded 1 versions") && out.contains("1 more can't be read"), "{out}");
}
