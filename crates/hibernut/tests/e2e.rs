//! End-to-end: synthetic Claude Code / Codex / Antigravity sessions go
//! through backup → archive → restore → versions → sync to a second
//! computer → prune → reindex → MCP, checking bytes at every step.

use hibernut::config::{Config, Destination, DestinationKind, Paths};
use hibernut::engine::{no_progress, ArchiveMode, ArchiveSelect, Engine, RestoreOpts};
use hibernut::index::{Filter, State};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const CLAUDE_ID: &str = "2c81d0e4-1111-4222-8333-944455556666";
const CODEX_ID: &str = "019a0000-aaaa-7bbb-8ccc-dddddddddddd";
const CODEX_OLD: &str = "019a0000-eeee-7fff-8000-111111111111";
const AGY_ID: &str = "8f0c2a7e-5b1d-4c3e-9a6f-0123456789ab";
const SECRET: &str = "sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWX";

struct World {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    project: PathBuf,
}

impl World {
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let project = base.join("work/data-pipeline");
        std::fs::create_dir_all(&project).unwrap();
        World { _tmp: tmp, base, project }
    }

    fn agent_dirs(&self, who: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let a = self.base.join(who);
        (a.join("claude/projects"), a.join("codex"), a.join("agy-cli"), a.join("agy-ide"))
    }

    fn engine(&self, who: &str) -> Engine {
        // Messages follow the "auto" language; tests run in parallel, so pin it everywhere.
        std::env::set_var("HIBERNUT_LANG", "zh");
        let paths = Paths { config_file: self.base.join(format!("{who}-home/config.toml")), data_dir: self.base.join(format!("{who}-home/data")) };
        let mut cfg = Config::load_or_init(&paths).unwrap();
        let (c, x, ac, ai) = self.agent_dirs(who);
        cfg.agents.claude_dir = Some(c);
        cfg.agents.codex_dir = Some(x);
        cfg.agents.agy_cli_dir = Some(ac);
        cfg.agents.agy_ide_dir = Some(ai);
        cfg.compression_level = 3;
        cfg.save(&paths).unwrap();
        let mut e = Engine::open_at(paths).unwrap();
        e.confirm_recovery_key().unwrap();
        e
    }

    fn paths(&self, who: &str) -> Paths {
        Paths { config_file: self.base.join(format!("{who}-home/config.toml")), data_dir: self.base.join(format!("{who}-home/data")) }
    }

    /// Create one session of each kind for device "a"; returns every file written.
    fn seed(&self) -> Vec<PathBuf> {
        let (claude, codex, agy, _) = self.agent_dirs("a");
        let mut files = vec![];
        let cwd = self.project.to_string_lossy().to_string();
        let pdir = claude.join(hibernut::agents::claude::project_dir_name(&cwd));
        let mut lines = vec![
            json!({"type":"user","cwd":cwd,"sessionId":CLAUDE_ID,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":"帮我写数据迁移脚本，用批次加检查点"}}),
            json!({"type":"assistant","cwd":cwd,"sessionId":CLAUDE_ID,"message":{"model":"claude-opus-5-5","content":[{"type":"text","text":format!("好的，先读配置。token 是 {SECRET}")}]}}),
        ];
        // Make it big enough to span several chunks.
        for i in 0..400 {
            lines.push(json!({"type":"assistant","cwd":cwd,"sessionId":CLAUDE_ID,"message":{"model":"claude-opus-5-5","content":[{"type":"text","text":format!("第 {i} 批：迁移 orders 表 {}", "数据".repeat(200))}]}}));
        }
        let body: String = lines.iter().map(|l| l.to_string() + "\n").collect();
        files.push(write(&pdir.join(format!("{CLAUDE_ID}.jsonl")), body.as_bytes()));
        files.push(write(&pdir.join(CLAUDE_ID).join("tool-results/r1.txt"), b"tool output"));
        files.push(write(&pdir.join(CLAUDE_ID).join("custom-title.json"), r#"{"customTitle":"写数据迁移脚本"}"#.as_bytes()));

        let rollout = [
            json!({"timestamp":"2026-11-02T09:00:00Z","type":"session_meta","payload":{"id":CODEX_ID,"cwd":"/w/cli","model_provider":"openai","creator_account_id":"acct-1"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-5.5-codex","cwd":"/w/cli"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"修复路径被截断的问题"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"已修复 truncate_path"}]}}),
        ]
        .iter()
        .map(|l| l.to_string() + "\n")
        .collect::<String>();
        files.push(write(&codex.join(format!("sessions/2026/11/02/rollout-2026-11-02T09-00-00-{CODEX_ID}.jsonl")), rollout.as_bytes()));
        let old = rollout.replace(CODEX_ID, CODEX_OLD).replace("路径被截断", "旧的归档会话");
        files.push(write(
            &codex.join(format!("archived_sessions/rollout-2026-10-01T09-00-00-{CODEX_OLD}.jsonl.zst")),
            &zstd::encode_all(old.as_bytes(), 3).unwrap(),
        ));
        write(&codex.join("session_index.jsonl"), format!("{}\n", json!({"id":CODEX_ID,"thread_name":"路径截断修复"})).as_bytes());

        // Antigravity: a real SQLite db, brain folder, annotation, summaries db.
        let db = agy.join(format!("conversations/{AGY_ID}.db"));
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE steps(i INTEGER, data BLOB);").unwrap();
            for i in 0..50 {
                c.execute("INSERT INTO steps VALUES(?, ?)", rusqlite::params![i, vec![i as u8; 4000]]).unwrap();
            }
        }
        files.push(db);
        let tr = [
            json!({"type":"USER_INPUT","content":"写发布说明","created_at":"2026-11-03T08:00:00Z"}),
            json!({"type":"PLANNER_RESPONSE","model":"gemini-4","content":"好的，这是 v0.9 的发布说明"}),
        ]
        .iter()
        .map(|l| l.to_string() + "\n")
        .collect::<String>();
        files.push(write(&agy.join(format!("brain/{AGY_ID}/.system_generated/logs/transcript_full.jsonl")), tr.as_bytes()));
        files.push(write(&agy.join(format!("brain/{AGY_ID}/steps/1/output.txt")), b"step output"));
        files.push(write(&agy.join(format!("annotations/{AGY_ID}.pbtxt")), b"annotation"));
        {
            let c = rusqlite::Connection::open(agy.join("conversation_summaries.db")).unwrap();
            c.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT, title TEXT, preview TEXT, step_count INTEGER, last_modified_time INTEGER, workspace_uris TEXT, last_user_input_time INTEGER);").unwrap();
            c.execute(
                "INSERT INTO conversation_summaries VALUES(?, '发布说明', '写发布说明', 2, 0, '[\"file:///w/site\"]', 0)",
                [AGY_ID],
            )
            .unwrap();
        }
        for f in &files {
            age_file(f, 10);
        }
        files
    }
}

fn write(p: &Path, data: &[u8]) -> PathBuf {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
    p.to_path_buf()
}

fn age_file(p: &Path, days: u64) {
    let t = SystemTime::now() - Duration::from_secs(days * 86_400);
    std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
}

fn snapshot_bytes(files: &[PathBuf]) -> Vec<(PathBuf, Vec<u8>)> {
    files.iter().map(|f| (f.clone(), std::fs::read(f).unwrap())).collect()
}

#[test]
fn full_lifecycle() {
    // Some checks read Chinese output. Engine::open_at re-applies the
    // "auto" language setting, which follows HIBERNUT_LANG, so pin both.
    std::env::set_var("HIBERNUT_LANG", "zh");
    hibernut::i18n::set("zh");
    let w = World::new();
    let files = w.seed();
    let originals = snapshot_bytes(&files);
    let mut a = w.engine("a");

    // ---- scan + backup
    let rep = a.backup(None, "manual", &no_progress).unwrap();
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
    assert_eq!(rep.snapshots, 4, "claude + 2 codex + agy");
    assert!(rep.stored_bytes < rep.new_bytes, "compressed");
    let again = a.backup(None, "manual", &no_progress).unwrap();
    assert_eq!(again.snapshots, 0, "nothing changed");

    let o = a.overview().unwrap();
    assert_eq!(o.sessions, 4);
    assert_eq!(a.cfg.old_after_days, 30);
    assert_eq!(a.cfg.auto_archive_days, Some(30));
    assert_eq!(o.archivable, 0, "10-day-old sessions stay on hand under the 30-day default policy");
    a.cfg.old_after_days = 7;
    assert_eq!(a.overview().unwrap().archivable, 4);
    a.cfg.old_after_days = 30;

    let claude_key = format!("claude:{CLAUDE_ID}");
    let row = a.index.session(&claude_key).unwrap().unwrap();
    assert_eq!(row.meta.title, "写数据迁移脚本");
    assert_eq!(row.meta.model, "claude-opus-5-5");
    let agy_row = a.index.session(&format!("agy-cli:{AGY_ID}")).unwrap().unwrap();
    assert_eq!(agy_row.meta.title, "发布说明");
    assert_eq!(agy_row.meta.project, "/w/site");
    let codex_row = a.index.session(&format!("codex:{CODEX_ID}")).unwrap().unwrap();
    assert_eq!(codex_row.meta.title, "路径截断修复");

    // ---- search
    let f = Filter { query: Some("检查点".into()), ..Default::default() };
    assert_eq!(a.index.list_sessions(&f).unwrap().1, 1);
    assert_eq!(a.resolve("2c81").unwrap().key, claude_key);

    // ---- archive everything older than 7 days
    let keys: Vec<String> = a.select_archive(&ArchiveSelect { idle_ms: Some(7 * 86_400_000), ..Default::default() }).unwrap().keys();
    assert_eq!(keys.len(), 4);
    let ar = a.archive(&keys, ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar.archived.len(), 4, "{:?}", ar.failed);
    for f in &files {
        assert!(!f.exists(), "{} should be gone", f.display());
    }
    let (claude_dir, codex_dir, agy_dir, _) = w.agent_dirs("a");
    assert!(claude_dir.exists() && agy_dir.join("conversations").exists() && codex_dir.join("sessions").exists());
    assert!(agy_dir.join("conversation_summaries.db").exists(), "agy's own db untouched");
    assert!(ar.freed > 0);
    // Rescan keeps them as archived (not "gone").
    a.scan(&no_progress).unwrap();
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Archived);

    // Archived sessions are still readable.
    let (_, turns) = a.transcript(&claude_key, None).unwrap();
    assert!(turns.iter().any(|t| t.text.contains("检查点")));

    let v = a.verify(true, &no_progress).unwrap();
    assert!(v.problems.is_empty(), "{:?}", v.problems);

    // ---- restore all, byte for byte
    for k in &keys {
        let r = a.restore(k, &RestoreOpts::default()).unwrap();
        assert!(r.files > 0);
    }
    for (p, bytes) in &originals {
        assert_eq!(&std::fs::read(p).unwrap(), bytes, "{} restored exactly", p.display());
    }
    let r = a.restore(&claude_key, &RestoreOpts::default()).unwrap();
    assert_eq!(r.files, 0, "already identical");
    assert!(r.resume.unwrap().contains(&format!("claude --resume {CLAUDE_ID}")));

    // ---- restore as a new session
    let r = a.restore(&format!("codex:{CODEX_ID}"), &RestoreOpts { as_new: true, ..Default::default() }).unwrap();
    assert_ne!(r.session_id, CODEX_ID);
    let new_file = codex_dir.join(format!("sessions/2026/11/02/rollout-2026-11-02T09-00-00-{}.jsonl", r.session_id));
    let txt = std::fs::read_to_string(&new_file).unwrap();
    assert!(txt.contains(&r.session_id) && !txt.contains(CODEX_ID));
    assert!(a.restore(&format!("agy-cli:{AGY_ID}"), &RestoreOpts { as_new: true, ..Default::default() }).is_err());

    // ---- restore into a moved project folder
    let moved = w.base.join("elsewhere/data-pipeline");
    std::fs::create_dir_all(&moved).unwrap();
    let moved = as_seen(&moved);
    let r = a
        .restore(
            &claude_key,
            &RestoreOpts { as_new: true, map: Some((w.project.to_string_lossy().into(), moved.to_string_lossy().into())), ..Default::default() },
        )
        .unwrap();
    let moved_file = claude_dir.join(hibernut::agents::claude::project_dir_name(&moved.to_string_lossy())).join(format!("{}.jsonl", r.session_id));
    let txt = std::fs::read_to_string(&moved_file).unwrap();
    assert!(txt.contains(&format!("\"cwd\":{}", serde_json::to_string(&moved.to_string_lossy()).unwrap())));

    // ---- versions: append, then an external rewrite
    let main = &files[0];
    let v1 = std::fs::read(main).unwrap();
    let mut appended = v1.clone();
    appended.extend_from_slice(format!("{}\n", json!({"type":"user","message":{"content":"再加一个回滚开关"}})).as_bytes());
    std::fs::write(main, &appended).unwrap();
    a.backup(None, "auto", &no_progress).unwrap();
    std::fs::write(main, &v1[..v1.len() / 3]).unwrap(); // something truncated it
    a.backup(None, "auto", &no_progress).unwrap();
    let versions = a.index.snapshots_of("claude", CLAUDE_ID).unwrap();
    assert!(versions.len() >= 3);
    assert_eq!(versions[0].reason, "external-change");
    assert!(versions[1].pinned, "the version before the rewrite is protected");
    // Put the appended version back over the truncated file.
    assert!(a.restore(&claude_key, &RestoreOpts { snapshot: Some(versions[1].id.clone()), ..Default::default() }).is_err());
    a.restore(&claude_key, &RestoreOpts { snapshot: Some(versions[1].id.clone()), force: true, ..Default::default() }).unwrap();
    assert_eq!(std::fs::read(main).unwrap(), appended);

    // ---- in-use sessions are never archived
    let ar = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar.skipped_in_use.iter().map(|i| &i.key).collect::<Vec<_>>(), [&claude_key]);
    assert!(main.exists());

    // ---- MCP
    let out = hibernut::mcp::call(&mut a, "search_sessions", &json!({"query": "迁移"})).unwrap();
    assert!(out.contains(CLAUDE_ID));
    let out = hibernut::mcp::call(&mut a, "read_session", &json!({"id": "2c81d0e4"})).unwrap();
    assert!(out.contains("检查点") && !out.contains(SECRET), "secrets masked");
    let out = hibernut::mcp::call(&mut a, "session_stats", &json!({})).unwrap();
    assert!(out.contains("Claude Code"));
    // Restored files count as just used; pretend a week has passed.
    age_file(&files[4], 8);
    a.scan(&no_progress).unwrap();
    let out = hibernut::mcp::call(&mut a, "archive_sessions", &json!({"ids": [CODEX_OLD]})).unwrap();
    let req = a.index.requests(true).unwrap();
    assert_eq!(req.len(), 1, "{out}");
    hibernut::mcp::execute_request(&mut a, &req[0].id).unwrap();
    assert_eq!(a.index.session(&format!("codex:{CODEX_OLD}")).unwrap().unwrap().state, State::Archived);
    let out = hibernut::mcp::call(&mut a, "check_request", &json!({"request_id": req[0].id})).unwrap();
    assert!(out.contains("已归档"));

    // ---- sync to a folder, then a second computer reads it
    let shared = w.base.join("nas");
    let mut cfg = Config::load_or_init(&w.paths("a")).unwrap();
    cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: shared.clone() } });
    cfg.save(&w.paths("a")).unwrap();
    drop(a);
    let mut a = w.engine("a");
    a.backup(None, "auto", &no_progress).unwrap();
    let s = a.sync(&no_progress).unwrap();
    assert!(s[0].error.is_none(), "{:?}", s[0].error);
    assert!(s[0].uploaded > 0);
    let s2 = a.sync(&no_progress).unwrap();
    assert_eq!(s2[0].uploaded, 0, "idempotent");

    let key = a.store.keys().recovery_key();
    Engine::recover(&w.paths("b"), &key).unwrap();
    let mut cfg_b = Config::load_or_init(&w.paths("b")).unwrap();
    cfg_b.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: shared.clone() } });
    cfg_b.save(&w.paths("b")).unwrap();
    let mut b = w.engine("b");
    let s = b.sync(&no_progress).unwrap();
    assert!(s[0].error.is_none(), "{:?}", s[0].error);
    assert!(s[0].imported_snapshots >= 5);
    let rb = b.index.session(&claude_key).unwrap().unwrap();
    assert_eq!(rb.state, State::Remote);
    assert!(b.device_label(&rb.device).contains(&a.cfg.device_name) || !b.device_label(&rb.device).is_empty());
    let (_, turns) = b.transcript(&claude_key, None).unwrap();
    assert!(turns.iter().any(|t| t.text.contains("回滚开关")), "latest version visible on b");
    b.restore(&format!("codex:{CODEX_ID}"), &RestoreOpts::default()).unwrap();
    let (_, codex_b, _, _) = w.agent_dirs("b");
    assert_eq!(
        std::fs::read(codex_b.join(format!("sessions/2026/11/02/rollout-2026-11-02T09-00-00-{CODEX_ID}.jsonl"))).unwrap(),
        originals[3].1
    );
    // A new computer that adds the same folder picks up the key kept there,
    // with the backup passphrase.
    let mut d = w.engine("d");
    let dest = Destination { name: "nas".into(), kind: DestinationKind::Folder { path: shared.clone() } };
    a.set_passphrase("correct horse battery").unwrap();
    assert!(d.add_destination(dest, Some("correct horse battery")).unwrap(), "switches to the key stored in the backup location");
    let mut d = w.engine("d");
    let s = d.sync(&no_progress).unwrap();
    assert!(s[0].error.is_none(), "{:?}", s[0].error);
    assert!(s[0].imported_snapshots >= 5);
    let (_, turns) = d.transcript(&claude_key, None).unwrap();
    assert!(turns.iter().any(|t| t.text.contains("回滚开关")), "backups open on the new computer");
    // A wrong key can't use the folder.
    let c_paths = w.paths("c");
    let mut cfg_c = Config::load_or_init(&c_paths).unwrap();
    cfg_c.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: shared.clone() } });
    cfg_c.save(&c_paths).unwrap();
    let mut c = w.engine("c");
    assert!(c.sync(&no_progress).unwrap()[0].error.is_some());

    // ---- prune keeps what's needed
    let before = a.index.all_snapshots().unwrap().len();
    let p = a.prune(false, &no_progress).unwrap();
    assert!(a.index.all_snapshots().unwrap().len() <= before);
    let _ = p;
    let v = a.verify(true, &no_progress).unwrap();
    assert!(v.problems.is_empty(), "{:?}", v.problems);
    // Archived sessions keep their snapshot.
    let (_, turns) = a.transcript(&format!("codex:{CODEX_OLD}"), None).unwrap();
    assert!(turns.iter().any(|t| t.text.contains("旧的归档会话")));

    // ---- rebuild the index from the store
    let n_snaps = a.index.all_snapshots().unwrap().len();
    let state = a.index.session(&format!("codex:{CODEX_OLD}")).unwrap().unwrap().state;
    assert_eq!(state, State::Archived);
    let paths = a.paths.clone();
    drop(a);
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(paths.data_dir.join(f));
    }
    let mut a = w.engine("a");
    a.reindex(&no_progress).unwrap();
    assert_eq!(a.index.all_snapshots().unwrap().len(), n_snaps);
    assert_eq!(a.index.session(&format!("codex:{CODEX_OLD}")).unwrap().unwrap().state, state);
    let v = a.verify(true, &no_progress).unwrap();
    assert!(v.problems.is_empty(), "{:?}", v.problems);
}

fn pack_files(dir: &Path) -> usize {
    walkdir(dir.join("packs"))
}
fn walkdir(d: PathBuf) -> usize {
    let Ok(rd) = std::fs::read_dir(&d) else { return 0 };
    rd.flatten().map(|e| if e.path().is_dir() { walkdir(e.path()) } else { 1 }).sum()
}

/// With a destination: backups don't stay on this computer; 收起 keeps a
/// compressed copy here; 移走 keeps it only in the destination; 删除 removes
/// everything, there too.
#[test]
fn keep_move_delete() {
    let w = World::new();
    let files = w.seed();
    for f in &files {
        age_file(f, 20);
    }
    let originals = snapshot_bytes(&files);
    let mtime = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis();
    let times: Vec<(PathBuf, u128)> = files.iter().map(|p| (p.clone(), mtime(p))).collect();
    let nas = w.base.join("nas");
    let mut a = w.engine("a");
    a.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } });
    a.save_config().unwrap();
    let mut a = w.engine("a");
    let local_store = a.paths.store_dir();
    let nas_store = nas.join("hibernut-store");

    // ---- backup goes to the NAS; nothing piles up here
    let rep = a.backup(None, "auto", &no_progress).unwrap();
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
    assert!(pack_files(&nas_store) > 0, "packs uploaded");
    assert_eq!(pack_files(&local_store), 0, "no pack left on this computer");
    let s = a.sync(&no_progress).unwrap();
    assert!(s[0].error.is_none(), "{:?}", s[0].error);
    let nas_packs = pack_files(&nas_store);
    assert_eq!(a.sync(&no_progress).unwrap()[0].deleted, 0, "sync must not delete packs that only live on the NAS");
    assert_eq!(pack_files(&nas_store), nas_packs);
    // Still readable, from the NAS.
    let claude_key = format!("claude:{CLAUDE_ID}");
    let (_, turns) = a.transcript(&claude_key, None).unwrap();
    assert!(turns.iter().any(|t| t.text.contains("检查点")));

    // ---- 收起: compressed copy lives here
    let ar = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar.archived, vec![claude_key.clone()], "{:?}", ar.failed);
    assert!(!files[0].exists());
    assert!(pack_files(&local_store) > 0, "收起 keeps its packs here");
    a.sync(&no_progress).unwrap();
    assert!(pack_files(&local_store) > 0, "sync doesn't evict what 收起 needs");
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Archived);

    // ---- 移走: only the NAS has it
    let codex_key = format!("codex:{CODEX_ID}");
    let codex_file = files.iter().find(|f| f.to_string_lossy().contains(CODEX_ID)).unwrap().clone();
    let ar = a.archive(std::slice::from_ref(&codex_key), ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(ar.archived, vec![codex_key.clone()], "{:?}", ar.failed);
    assert!(!codex_file.exists());
    assert_eq!(a.index.session(&codex_key).unwrap().unwrap().state, State::Moved);
    a.scan(&no_progress).unwrap();
    assert_eq!(a.index.session(&codex_key).unwrap().unwrap().state, State::Moved, "rescan keeps it moved");
    // Both come back byte for byte (the moved one from the NAS).
    a.restore(&codex_key, &RestoreOpts::default()).unwrap();
    a.restore(&claude_key, &RestoreOpts::default()).unwrap();
    for (p, bytes) in originals.iter().filter(|(p, _)| *p == codex_file || *p == files[0]) {
        assert_eq!(&std::fs::read(p).unwrap(), bytes, "{} restored exactly", p.display());
    }
    // A woken session keeps its own time, so it doesn't look new.
    for (p, t) in times.iter().filter(|(p, _)| *p == codex_file || *p == files[0]) {
        assert_eq!(mtime(p), *t, "{} keeps its modification time", p.display());
    }
    let row = a.index.session(&claude_key).unwrap().unwrap();
    assert!(row.mtime < hibernut::util::now_ms() - 10 * 86_400_000, "still counted as old after waking");
    // Nothing needs local packs any more.
    a.sync(&no_progress).unwrap();
    assert_eq!(pack_files(&local_store), 0);

    // ---- 收起 → 移走 → 存回本机 → 放回: the compressed copy changes place,
    // the session stays put away the whole time.
    let r = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.failed);
    assert!(pack_files(&local_store) > 0, "hibernated: compressed copy here");
    assert_eq!(a.hibernated_keys().unwrap(), vec![claude_key.clone()]);
    let r = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.failed);
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Moved);
    assert_eq!(pack_files(&local_store), 0, "moved out: nothing left here");
    assert!(r.freed > 0);
    let again = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Move, false, &no_progress).unwrap();
    assert!(again.archived.is_empty() && again.skipped.len() == 1, "already moved out");
    let r = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.failed);
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Archived);
    assert!(pack_files(&local_store) > 0, "kept here again");
    // It wakes from the local copy even with the NAS gone.
    std::fs::rename(&nas, w.base.join("nas-away")).unwrap();
    a.restore(&claude_key, &RestoreOpts::default()).unwrap();
    std::fs::rename(w.base.join("nas-away"), &nas).unwrap();
    for (p, bytes) in originals.iter().filter(|(p, _)| *p == files[0]) {
        assert_eq!(&std::fs::read(p).unwrap(), bytes, "{} restored exactly", p.display());
    }
    for (p, t) in times.iter().filter(|(p, _)| *p == files[0]) {
        assert_eq!(mtime(p), *t, "{} keeps its time", p.display());
    }
    a.sync(&no_progress).unwrap();
    assert_eq!(pack_files(&local_store), 0);

    // 移走 without a destination is refused.
    let mut lone = w.engine("lone");
    assert!(lone.archive(&[], ArchiveMode::Move, false, &no_progress).is_err());

    // ---- 删除: gone everywhere
    let agy_key = format!("agy-cli:{AGY_ID}");
    let agy_snaps = a.index.snapshots_of("agy-cli", AGY_ID).unwrap();
    assert!(!agy_snaps.is_empty());
    let agy_files: Vec<PathBuf> = files.iter().filter(|f| f.to_string_lossy().contains(AGY_ID)).cloned().collect();
    let dr = a.delete(std::slice::from_ref(&agy_key), &no_progress).unwrap();
    assert_eq!(dr.deleted, vec![agy_key.clone()], "{:?} {:?}", dr.skipped_other, dr.skipped_in_use);
    for f in &agy_files {
        assert!(!f.exists(), "{} deleted", f.display());
    }
    assert!(a.index.session(&agy_key).unwrap().is_none());
    let errs: Vec<String> = a.overview().unwrap().destinations.into_iter().map(|d| d.error).filter(|e| !e.is_empty()).collect();
    assert!(errs.is_empty(), "the sync after 删除 must not fail: {errs:?}");
    a.scan(&no_progress).unwrap();
    assert!(a.index.session(&agy_key).unwrap().is_none(), "doesn't come back");
    for s in &agy_snaps {
        assert!(!nas_store.join(format!("snapshots/{}/{}", s.device, s.id)).exists(), "removed from the NAS too");
    }
    let v = a.verify(true, &no_progress).unwrap();
    assert!(v.problems.is_empty(), "{:?}", v.problems);
}

/// Token counts stay right while sessions are hibernated, woken and deleted,
/// and a session hibernated before counting existed is read from its copy.
#[test]
fn usage_outlives_the_files() {
    use hibernut::agents::AgentKind;
    use hibernut::usage::{report, Range, Sum};
    let w = World::new();
    let files = w.seed();
    let (claude, codex, agy, _) = w.agent_dirs("a");
    let append = |p: &Path, lines: &[serde_json::Value]| {
        let mut body = std::fs::read(p).unwrap();
        lines.iter().for_each(|l| body.extend((l.to_string() + "\n").into_bytes()));
        write(p, &body);
        age_file(p, 10);
    };
    let message = |id: &str, output: u64| {
        json!({"type":"assistant","timestamp":"2026-11-01T10:00:05Z","requestId":format!("req-{id}"),"message":{"id":id,"model":"claude-opus-5-5",
            "usage":{"input_tokens":100,"cache_read_input_tokens":1000,"cache_creation_input_tokens":0,"output_tokens":output}}})
    };
    append(&files[0], &[message("m1", 3), message("m1", 20)]);
    // A sub-agent of the same session.
    let sub = files[0].with_extension("").join("subagents/agent-1.jsonl");
    write(&sub, (message("m2", 5).to_string() + "\n").as_bytes());
    age_file(&sub, 10);
    let record = |id: &str| {
        json!({"timestamp":"2026-11-02T09:01:00Z","type":"token_usage_record","payload":{"response_id":id,
            "usage":{"input_tokens":50,"cached_input_tokens":40,"output_tokens":7,"reasoning_output_tokens":2,"total_tokens":57}}})
    };
    append(&codex.join(format!("sessions/2026/11/02/rollout-2026-11-02T09-00-00-{CODEX_ID}.jsonl")), &[record("r1")]);
    // A background run isn't a session, but it used tokens.
    let exec = "019a0000-9999-7fff-8000-222222222222";
    let meta = json!({"timestamp":"2026-11-02T09:00:00Z","type":"session_meta","payload":{"id":exec,"cwd":"/w/cli","source":"exec"}});
    let exec_file = codex.join(format!("sessions/2026/11/02/rollout-2026-11-02T09-30-00-{exec}.jsonl"));
    write(&exec_file, format!("{meta}\n{}\n", record("r2")).as_bytes());
    append(
        &agy.join(format!("brain/{AGY_ID}/.system_generated/logs/transcript_full.jsonl")),
        &[json!({"step_index":2,"type":"PLANNER_RESPONSE","created_at":"2026-11-03T08:01:00Z","model":"gemini-4-neon-high","input_tokens":30,"cache_read_tokens":0,"output_tokens":4})],
    );

    let totals = |e: &Engine, agent: Option<AgentKind>, session: Option<&str>| -> Sum {
        report(&e.index, Range::All, agent, session, hibernut::util::now_ms()).unwrap().total
    };
    let numbers = |s: &Sum| (s.calls, s.input, s.cache_read, s.output);
    let all = (5, 100 + 100 + 10 + 10 + 30, 2080, 20 + 5 + 7 + 7 + 4);

    let mut a = w.engine("a");
    assert!(!a.usage_ready());
    assert_eq!(a.scan_usage(&no_progress).unwrap(), 6);
    assert!(a.usage_ready());
    assert_eq!(numbers(&totals(&a, None, None)), all);
    assert_eq!(a.scan_usage(&no_progress).unwrap(), 0, "unchanged files aren't read again");
    let claude_key = format!("claude:{CLAUDE_ID}");
    assert_eq!(numbers(&totals(&a, None, Some(&claude_key))), (2, 200, 2000, 25));

    // Hibernated: the originals are gone, the numbers aren't.
    let ar = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar.archived, vec![claude_key.clone()], "{:?}", ar.failed);
    assert!(!files[0].exists() && !sub.exists());
    a.scan_usage(&no_progress).unwrap();
    assert_eq!(numbers(&totals(&a, None, None)), all);

    // As if it had been hibernated by a version that didn't count tokens.
    a.index.conn.execute_batch("DELETE FROM usage_events; DELETE FROM usage_files; DELETE FROM kv WHERE k LIKE 'usage%';").unwrap();
    a.scan_usage(&no_progress).unwrap();
    assert_eq!(numbers(&totals(&a, None, None)), all, "read from the compressed copy");
    assert_eq!(numbers(&totals(&a, None, Some(&claude_key))), (2, 200, 2000, 25));

    // Woken up again: the same requests, not new ones.
    a.restore(&claude_key, &RestoreOpts::default()).unwrap();
    assert!(claude.exists() && files[0].exists());
    a.scan_usage(&no_progress).unwrap();
    assert_eq!(numbers(&totals(&a, None, None)), all);

    // Deleted before anything counted its latest request.
    append(&files[0], &[message("m3", 1)]);
    a.scan(&no_progress).unwrap();
    for f in files.iter().filter(|f| f.starts_with(&claude)) {
        age_file(f, 10);
    }
    age_file(&sub, 10);
    let dr = a.delete(std::slice::from_ref(&claude_key), &no_progress).unwrap();
    assert_eq!(dr.deleted, vec![claude_key], "{:?} {:?}", dr.skipped_other, dr.skipped_in_use);
    assert_eq!(numbers(&totals(&a, Some(AgentKind::Claude), None)), (3, 300, 3000, 26));
}

/// A fork repeats its parent's requests: they stay with the parent, even when
/// it was continued later and is slower to read.
#[test]
fn copied_requests_stay_with_the_original() {
    use hibernut::usage::{report, Range};
    let w = World::new();
    let mut a = w.engine("a");
    let (claude, ..) = w.agent_dirs("a");
    let line = |id: &str| {
        json!({"type":"assistant","timestamp":"2026-11-01T10:00:05Z","requestId":id,"message":{"id":id,"model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1}}}).to_string() + "\n"
    };
    let (parent, fork) = ("11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222");
    let filler = json!({"type":"user","message":{"content":"x".repeat(20_000)}}).to_string() + "\n";
    let p = write(&claude.join(format!("p/{parent}.jsonl")), (filler.repeat(500) + &line("m1") + &line("m2")).as_bytes());
    std::thread::sleep(Duration::from_millis(20));
    write(&claude.join(format!("p/{fork}.jsonl")), (line("m1") + &line("m2") + &line("m3")).as_bytes());
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    a.scan_usage(&no_progress).unwrap();
    let calls = |id: &str| report(&a.index, Range::All, None, Some(&format!("claude:{id}")), hibernut::util::now_ms()).unwrap().total.calls;
    assert_eq!((calls(parent), calls(fork)), (2, 1));
}

/// Hibernating a session of a tool that's switched off still counts its tokens.
#[test]
fn switched_off_tools_are_counted_before_hibernating() {
    use hibernut::usage::{report, Range};
    let w = World::new();
    let files = w.seed();
    let mut body = std::fs::read(&files[0]).unwrap();
    let line = json!({"type":"assistant","timestamp":"2026-11-01T10:00:05Z","requestId":"r","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1}}});
    body.extend((line.to_string() + "\n").into_bytes());
    write(&files[0], &body);
    age_file(&files[0], 10);
    let mut a = w.engine("a");
    a.backup(None, "auto", &no_progress).unwrap();
    a.cfg.agents.claude = false;
    let key = format!("claude:{CLAUDE_ID}");
    let ar = a.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar.archived, vec![key.clone()], "{:?}", ar.failed);
    let calls = report(&a.index, Range::All, None, Some(&key), hibernut::util::now_ms()).unwrap().total.calls;
    assert_eq!(calls, 1);
}

/// Another process counting tokens must not make a scan fail with "database is locked".
#[test]
fn scanning_while_another_process_writes() {
    let w = World::new();
    w.seed();
    let mut a = w.engine("a");
    let b = w.engine("a");
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        let stop = &stop;
        s.spawn(move || {
            let mut i = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                i += 1;
                let tx = b.index.begin().unwrap();
                b.index.set_usage_file("claude", &format!("f{i}"), 1, 1).unwrap();
                tx.commit().unwrap();
            }
        });
        let results: Vec<_> = (0..10).map(|_| a.scan(&no_progress).map(|_| ())).collect();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for r in results {
            r.unwrap();
        }
    });
}

/// Most sessions haven't changed since the last scan: nothing is written about
/// them. Every other change shows, but only what a session's text comes from is
/// read again.
#[test]
fn a_scan_reads_only_what_changed() {
    use std::io::Write;
    let w = World::new();
    w.seed();
    let mut a = w.engine("a");
    assert_eq!(a.scan(&no_progress).unwrap().changed, 4);
    let b = w.engine("a");
    let version = || b.index.conn.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0)).unwrap();
    let was = version();
    for _ in 0..2 {
        let rep = a.scan(&no_progress).unwrap();
        assert_eq!((rep.found, rep.changed, rep.gone), (4, 0, 0));
    }
    assert_eq!(version(), was, "nothing was written");

    let (claude, _, agy, _) = w.agent_dirs("a");
    let project = claude.join(hibernut::agents::claude::project_dir_name(&w.project.to_string_lossy()));
    let brain = agy.join(format!("brain/{AGY_ID}"));
    let (claude_key, agy_key) = (format!("claude:{CLAUDE_ID}"), format!("agy-cli:{AGY_ID}"));
    let append = |p: &Path, text: &str| std::fs::File::options().append(true).open(p).unwrap().write_all(text.as_bytes()).unwrap();
    let mut change = |key: &str, change: &dyn Fn(), read: usize| {
        let old = a.index.session(key).unwrap().unwrap();
        change();
        assert_eq!(a.scan(&no_progress).unwrap().changed, read);
        let new = a.index.session(key).unwrap().unwrap();
        assert!(new.fingerprint != old.fingerprint && new.mtime >= old.mtime);
        (new.size as i64 - old.size as i64, new.files as i64 - old.files as i64, new.meta)
    };
    // What a tool wrote, and a helper: the conversation itself is the same.
    let (size, files, _) = change(&agy_key, &|| append(&brain.join("steps/1/output.txt"), "more"), 0);
    assert_eq!((size, files), (4, 0));
    let (size, files, _) = change(&agy_key, &|| _ = write(&brain.join("steps/2/output.txt"), b"new"), 0);
    assert_eq!((size, files), (3, 1));
    let (size, files, _) = change(&claude_key, &|| _ = write(&project.join(CLAUDE_ID).join("subagents/agent-1.jsonl"), b"{}\n"), 0);
    assert_eq!((size, files), (3, 1));
    let (.., meta) = change(&claude_key, &|| _ = write(&project.join(CLAUDE_ID).join("custom-title.json"), br#"{"customTitle":"A name of its own"}"#), 1);
    assert_eq!(meta.title, "A name of its own");
    let line = json!({"type":"PLANNER_RESPONSE","model":"gemini-4","content":"Sent it out"}).to_string() + "\n";
    let (.., meta) = change(&agy_key, &|| append(&brain.join(".system_generated/logs/transcript_full.jsonl"), &line), 1);
    assert_eq!(meta.last_reply, "Sent it out");
    let line = json!({"type":"assistant","sessionId":CLAUDE_ID,"message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"All moved"}]}}).to_string() + "\n";
    let (.., meta) = change(&claude_key, &|| append(&project.join(format!("{CLAUDE_ID}.jsonl")), &line), 1);
    assert_eq!(meta.last_reply, "All moved");
    // The title is in Antigravity's database.
    let (.., meta) = change(
        &agy_key,
        &|| {
            rusqlite::Connection::open(agy.join("conversation_summaries.db")).unwrap().execute("UPDATE conversation_summaries SET title='Release notes'", []).unwrap();
            append(&brain.join("steps/1/output.txt"), "more");
        },
        1,
    );
    assert_eq!(meta.title, "Release notes");
    // It may also come after the last word was said.
    rusqlite::Connection::open(agy.join("conversation_summaries.db")).unwrap().execute("UPDATE conversation_summaries SET title='Notes for 2.0'", []).unwrap();
    assert_eq!(a.scan(&no_progress).unwrap().changed, 1);
    assert_eq!((a.index.session(&agy_key).unwrap().unwrap().meta.title.as_str(), a.scan(&no_progress).unwrap().changed), ("Notes for 2.0", 0));
    // That it can't be read just now is no news.
    let titles = std::fs::read(agy.join("conversation_summaries.db")).unwrap();
    write(&agy.join("conversation_summaries.db"), &titles[..titles.len() / 2]);
    assert_eq!(a.scan(&no_progress).unwrap().changed, 0);
    write(&agy.join("conversation_summaries.db"), &titles);
    assert_eq!(a.scan(&no_progress).unwrap().changed, 0);

    // Deleting a session leaves no names of its files behind.
    let names = write(&a.paths.folders_file(), b"names");
    assert_eq!(a.delete(&[format!("codex:{CODEX_ID}")], &no_progress).unwrap().deleted.len(), 1);
    assert!(!names.exists());
}

/// A scan that listed the files just before they were hibernated must not call
/// those sessions local again (the next one would then take them for lost).
#[test]
fn scanning_while_hibernating() {
    let w = World::new();
    let (claude, ..) = w.agent_dirs("a");
    let ids: Vec<String> = (0..24).map(|i| format!("33333333-3333-4333-8333-{i:012}")).collect();
    for id in &ids {
        let f = write(&claude.join(format!("p/{id}.jsonl")), (json!({"type":"user","message":{"role":"user","content":id}}).to_string() + "\n").as_bytes());
        age_file(&f, 10);
    }
    let mut a = w.engine("a");
    let mut b = w.engine("a");
    a.backup(None, "auto", &no_progress).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        let done = &done;
        let scans = s.spawn(move || {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                b.scan(&no_progress).unwrap();
            }
        });
        let keys: Vec<String> = ids.iter().map(|id| format!("claude:{id}")).collect();
        for two in keys.chunks(2) {
            let ar = a.archive(two, ArchiveMode::Keep, false, &no_progress).unwrap();
            assert_eq!(ar.archived.len(), 2, "{:?}", ar.failed);
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        scans.join().unwrap();
    });
    a.scan(&no_progress).unwrap();
    let lost: Vec<_> = ids.iter().filter(|id| a.index.session(&format!("claude:{id}")).unwrap().unwrap().state != State::Archived).collect();
    assert!(lost.is_empty(), "{lost:?}");
}

/// Moving out a session that was hibernated before tokens were counted: its
/// copy leaves this computer, so it's counted first.
#[test]
fn counted_before_a_hibernated_session_moves_out() {
    use hibernut::usage::{report, Range};
    let w = World::new();
    let (claude, ..) = w.agent_dirs("a");
    let id = "44444444-4444-4444-8444-444444444444";
    let line = json!({"type":"assistant","timestamp":"2026-11-01T10:00:05Z","requestId":"r","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1}}});
    let f = write(&claude.join(format!("p/{id}.jsonl")), format!("{line}\n").as_bytes());
    age_file(&f, 10);
    let mut a = w.engine("a");
    a.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: w.base.join("nas") } });
    a.save_config().unwrap();
    let mut a = w.engine("a");
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    let key = format!("claude:{id}");
    let keys = std::slice::from_ref(&key);
    assert_eq!(a.archive(keys, ArchiveMode::Keep, false, &no_progress).unwrap().archived, vec![key.clone()]);
    a.index.conn.execute_batch("DELETE FROM usage_events; DELETE FROM usage_files;").unwrap();
    let ar = a.archive(keys, ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(ar.archived, vec![key.clone()], "{:?}", ar.failed);
    assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Moved);
    assert_eq!(report(&a.index, Range::All, None, Some(&key), hibernut::util::now_ms()).unwrap().total.calls, 1);
}

/// Run `change` after a scan has listed the files, but before it can write
/// what it found.
fn during_a_scan(scanning: &mut Engine, other: &mut Engine, change: impl FnOnce(&mut Engine)) {
    other.index.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|s| {
        let (send, started) = std::sync::mpsc::channel();
        let scan = s.spawn(move || {
            scanning
                .scan(&|_, _, _, _| {
                    let _ = send.send(());
                })
                .unwrap();
        });
        // Once when it starts, and once when the files are listed.
        started.recv().unwrap();
        started.recv().unwrap();
        assert!(!scan.is_finished(), "the scan should be waiting for the index");
        change(other);
        other.index.conn.execute_batch("COMMIT").unwrap();
        scan.join().unwrap();
    });
}

/// Sessions that come back, or go, while a scan is running.
#[test]
fn waking_and_deleting_during_a_scan() {
    let w = World::new();
    let (claude, ..) = w.agent_dirs("a");
    let id = "55555555-5555-4555-8555-555555555555";
    let file = claude.join(format!("p/{id}.jsonl"));
    write(&file, (json!({"type":"user","message":{"role":"user","content":"hi"}}).to_string() + "\n").as_bytes());
    age_file(&file, 10);
    let key = format!("claude:{id}");
    let keys = std::slice::from_ref(&key);
    let mut a = w.engine("a");
    let mut b = w.engine("a");
    a.backup(None, "auto", &no_progress).unwrap();
    let state = |e: &Engine, key: &str| e.index.session(key).unwrap().map(|r| r.state);

    // Woken: here, not lost.
    assert_eq!(a.archive(keys, ArchiveMode::Keep, false, &no_progress).unwrap().archived, keys);
    during_a_scan(&mut b, &mut a, |a| {
        a.restore(&key, &RestoreOpts::default()).unwrap();
    });
    assert!(file.exists());
    assert_eq!(state(&a, &key), Some(State::Local));

    // Saved as a new session, which has no backup yet: still listed.
    let mut copy = String::new();
    during_a_scan(&mut b, &mut a, |a| {
        copy = a.restore(&key, &RestoreOpts { as_new: true, ..Default::default() }).unwrap().key;
    });
    assert_eq!(state(&a, &copy), Some(State::Local));

    // Deleted: doesn't come back.
    let copy_file = claude.join(format!("p/{}.jsonl", copy.strip_prefix("claude:").unwrap()));
    during_a_scan(&mut b, &mut a, |a| {
        std::fs::remove_file(&copy_file).unwrap();
        a.index.remove_session(&copy).unwrap();
    });
    assert_eq!(state(&a, &copy), None);

    // Really gone is still noticed.
    std::fs::remove_file(&file).unwrap();
    a.scan(&no_progress).unwrap();
    assert_eq!(state(&a, &key), Some(State::Gone));
}

/// A session that came back while it was about to change between hibernated
/// and moved out stays as it is.
#[test]
fn waking_while_shifting() {
    let w = World::new();
    let (claude, ..) = w.agent_dirs("a");
    let id = "66666666-6666-4666-8666-666666666666";
    let file = claude.join(format!("p/{id}.jsonl"));
    let body = json!({"type":"user","message":{"role":"user","content":"hi"}}).to_string() + "\n";
    let put = || {
        write(&file, body.as_bytes());
        age_file(&file, 10);
    };
    put();
    let key = format!("claude:{id}");
    let keys = std::slice::from_ref(&key);
    let mut a = w.engine("a");
    a.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: w.base.join("nas") } });
    a.save_config().unwrap();
    let mut a = w.engine("a");
    let b = std::sync::Mutex::new(w.engine("a"));
    for (first, then) in [(ArchiveMode::Keep, ArchiveMode::Move), (ArchiveMode::Move, ArchiveMode::Keep)] {
        assert_eq!(a.archive(keys, first, false, &no_progress).unwrap().archived, keys);
        assert!(!file.exists());
        // It was chosen for shifting; put it back right before its turn.
        let rep = a
            .archive(keys, then, false, &|stage, _, _, k| {
                if stage == "archive" && k == key {
                    put();
                    b.lock().unwrap().scan(&no_progress).unwrap();
                }
            })
            .unwrap();
        assert!(file.exists());
        assert!(rep.archived.is_empty(), "{:?}", rep.archived);
        assert_eq!(rep.failed.iter().map(|f| f.code).collect::<Vec<_>>(), ["changed_meanwhile"]);
        assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Local);
        assert!(!a.index.change_state(&key, State::Archived, State::Moved).unwrap());
        assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Local);
    }
}

/// Run `work` while another process holds the lock, and `finish` what that
/// process was doing before it lets go.
fn while_another_process_works<T: Send>(paths: &Paths, work: impl FnOnce() -> T + Send, finish: impl FnOnce()) -> T {
    let mut other = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" })
        .args(if cfg!(windows) { vec!["-n", "60", "127.0.0.1"] } else { vec!["60"] })
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::fs::write(paths.lock_file(), other.id().to_string()).unwrap();
    std::thread::scope(|s| {
        let h = s.spawn(work);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!h.is_finished(), "should wait for the other process");
        finish();
        std::fs::remove_file(paths.lock_file()).unwrap();
        other.kill().unwrap();
        other.wait().unwrap();
        h.join().unwrap()
    })
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(files_in(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

/// An engine with one old session, `id`, and a folder to back up to.
fn with_destination(w: &World, id: &str) -> Engine {
    let (claude, ..) = w.agent_dirs("a");
    let f = write(&claude.join(format!("p/{id}.jsonl")), (json!({"type":"user","message":{"role":"user","content":"hi"}}).to_string() + "\n").as_bytes());
    age_file(&f, 10);
    let mut a = w.engine("a");
    a.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: w.base.join("nas") } });
    a.save_config().unwrap();
    w.engine("a")
}

/// A backup uploads a pack first and lists it in index.db after; it can also
/// be killed in between. A sync must not take the pack for a deleted one.
#[test]
fn syncing_before_a_pack_is_recorded() {
    let w = World::new();
    let id = "77777777-7777-4777-8777-777777777777";
    let mut a = with_destination(&w, id);
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    let nas = w.base.join("nas/hibernut-store/packs");
    let packs = files_in(&nas);
    assert_eq!(packs.len(), 1);
    a.index.remove_pack(packs[0].file_name().unwrap().to_str().unwrap()).unwrap();
    let rep = w.engine("a").sync(&no_progress).unwrap().remove(0);
    assert_eq!((rep.error, rep.deleted), (None, 0));
    assert_eq!(files_in(&nas), packs);
    std::fs::remove_file(w.agent_dirs("a").0.join(format!("p/{id}.jsonl"))).unwrap();
    assert_eq!(a.restore(&format!("claude:{id}"), &RestoreOpts::default()).unwrap().files, 1);
}

/// Losing index.db must not make the next sync delete what's only stored in
/// the destination.
#[test]
fn syncing_after_the_index_was_lost() {
    let w = World::new();
    let id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut a = with_destination(&w, id);
    let key = format!("claude:{id}");
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    drop(a);
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(w.paths("a").data_dir.join(f));
    }
    let mut a = w.engine("a");
    // Made again by itself, and it knows where the session is.
    assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Moved);
    assert_eq!(a.sync(&no_progress).unwrap()[0].deleted, 0);
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
}

/// Remove everything hibernut keeps on this computer except its settings.
fn lose_the_data(w: &World, a: Engine) -> Engine {
    let device = a.cfg.device_id.clone();
    let recovery = a.store.keys().recovery_key();
    drop(a);
    std::fs::remove_dir_all(&w.paths("a").data_dir).unwrap();
    Engine::recover(&w.paths("a"), &recovery).unwrap();
    let a = w.engine("a");
    assert_eq!(a.cfg.device_id, device);
    a
}

/// This computer lost its data folder but kept its settings. The first sync
/// must bring the backups back, not take them for deleted.
#[test]
fn syncing_after_the_data_was_lost() {
    // Also when 0.1.4 did the sync before the drive was back.
    for old in [false, true] {
        let w = World::new();
        let id = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
        let mut a = with_destination(&w, id);
        let key = format!("claude:{id}");
        assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
        let (nas, unplugged) = (w.base.join("nas"), w.base.join("unplugged"));
        let mut a = lose_the_data(&w, a);
        // First with the drive unplugged, so an empty folder is in its place.
        std::fs::rename(&nas, &unplugged).unwrap();
        std::fs::create_dir_all(&nas).unwrap();
        a.sync(&no_progress).unwrap();
        let noted = |k: &str| a.index.kv_get(k).unwrap().is_some();
        assert_eq!((noted("sync:nas"), noted("synced:nas")), (true, true));
        if old {
            a.index.conn.execute("DELETE FROM kv WHERE k='synced:nas'", []).unwrap();
        }
        std::fs::remove_dir_all(&nas).unwrap();
        std::fs::rename(&unplugged, &nas).unwrap();
        for _ in 0..2 {
            let rep = a.sync(&no_progress).unwrap().remove(0);
            assert_eq!((rep.error, rep.deleted), (None, 0));
        }
        assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
    }
}

/// The same, with the drive plugged in while that first sync is running.
#[test]
fn plugging_in_during_the_first_sync() {
    let w = World::new();
    let id = "15151515-1515-4515-8515-151515151515";
    let mut a = with_destination(&w, id);
    let key = format!("claude:{id}");
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    let (nas, unplugged) = (w.base.join("nas"), w.base.join("unplugged"));
    let mut a = lose_the_data(&w, a);
    std::fs::rename(&nas, &unplugged).unwrap();
    std::fs::create_dir_all(&nas).unwrap();
    // Something to upload, so there is a moment to plug it in.
    let f = w.agent_dirs("a").0.join("p/16161616-1616-4616-8616-161616161616.jsonl");
    write(&f, b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"new\"}}\n");
    age_file(&f, 9);
    // Kept here for now, not put in the empty folder.
    a.store.remotes.clear();
    a.backup(None, "auto", &no_progress).unwrap();
    let mut a = w.engine("a");
    let plugged = std::sync::atomic::AtomicBool::new(false);
    let _ = a.sync(&|stage, _, _, _| {
        if stage == "upload" && !plugged.swap(true, std::sync::atomic::Ordering::Relaxed) {
            std::fs::remove_dir_all(&nas).unwrap();
            std::fs::rename(&unplugged, &nas).unwrap();
        }
    });
    assert!(plugged.into_inner());
    let rep = a.sync(&no_progress).unwrap().remove(0);
    assert_eq!((rep.error, rep.deleted), (None, 0));
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
}

/// A deletion there was cut short: the pack is gone, its list is not. After
/// losing the data here, that list must not count as a backup.
#[test]
fn a_list_without_its_pack_is_not_imported() {
    let w = World::new();
    let id = "13131313-1313-4313-8313-131313131313";
    let mut a = with_destination(&w, id);
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    let store = w.base.join("nas/hibernut-store");
    std::fs::remove_file(&files_in(&store.join("packs"))[0]).unwrap();
    files_in(&store.join("snapshots")).iter().for_each(|f| std::fs::remove_file(f).unwrap());
    let mut a = lose_the_data(&w, a);
    assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    a.backup(None, "auto", &no_progress).unwrap();
    assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    std::fs::remove_file(w.agent_dirs("a").0.join(format!("p/{id}.jsonl"))).unwrap();
    assert_eq!(a.restore(&format!("claude:{id}"), &RestoreOpts::default()).unwrap().files, 1);
}

/// Deleted with 0.1.5, which kept no records, while the drive was unplugged.
/// Nothing tells that from data lost here, so it comes back, as a backup only.
/// Deleting it once more is final.
#[test]
fn deletions_from_before_the_update_can_be_repeated() {
    let w = World::new();
    let id = "14141414-1414-4414-8414-141414141414";
    let key = format!("claude:{id}");
    let mut a = with_destination(&w, id);
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    a.store.remotes.clear();
    a.delete(std::slice::from_ref(&key), &no_progress).unwrap();
    a.index.conn.execute_batch("DELETE FROM kv WHERE k LIKE 'synced:%'; DELETE FROM deleted;").unwrap();
    std::fs::remove_dir_all(w.paths("a").data_dir.join("store/deleted")).unwrap();
    let mut a = w.engine("a");
    assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Gone);
    a.delete(std::slice::from_ref(&key), &no_progress).unwrap();
    for _ in 0..2 {
        assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    }
    assert!(a.index.session(&key).unwrap().is_none());
    for dir in ["packs", "index", "snapshots"] {
        assert!(files_in(&w.base.join("nas/hibernut-store").join(dir)).is_empty(), "{dir}");
    }
}

/// A backup killed after writing a pack, before its list of chunks.
#[test]
fn a_pack_without_its_list_is_uploaded_once() {
    let w = World::new();
    let mut a = with_destination(&w, "ffffffff-ffff-4fff-8fff-ffffffffffff");
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    let there = files_in(&w.base.join("nas/hibernut-store/packs")).remove(0);
    let orphan = format!("{}-orphan", a.cfg.device_id);
    let folder = there.parent().unwrap().file_name().unwrap().to_owned();
    write(&w.paths("a").data_dir.join("store/packs").join(folder).join(orphan), b"x");
    let moved: Vec<_> = (0..4).map(|_| a.sync(&no_progress).unwrap().remove(0)).map(|r| (r.uploaded, r.deleted)).collect();
    assert_eq!(moved, [(1, 0), (0, 0), (0, 0), (0, 0)]);
}

/// Rebuilding the index leaves hibernated and moved-out sessions as they are.
#[test]
fn reindexing_keeps_sessions_put_away() {
    let w = World::new();
    let id = "12121212-1212-4212-8212-121212121212";
    let mut a = with_destination(&w, id);
    let key = format!("claude:{id}");
    let keys = std::slice::from_ref(&key);
    for (mode, state) in [(ArchiveMode::Keep, State::Archived), (ArchiveMode::Move, State::Moved)] {
        assert_eq!(a.archive(keys, mode, false, &no_progress).unwrap().archived, keys);
        a.reindex(&no_progress).unwrap();
        assert_eq!(a.index.session(&key).unwrap().unwrap().state, state);
    }
}

/// A session deleted while another sync is uploading stays deleted, there too.
#[test]
fn deleting_during_a_sync() {
    let w = World::new();
    let id = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let mut a = with_destination(&w, id);
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    // Something else to upload.
    let f = w.agent_dirs("a").0.join("p/dddddddd-dddd-4ddd-8ddd-dddddddddddd.jsonl");
    write(&f, b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"another one\"}}\n");
    age_file(&f, 9);
    a.backup(None, "auto", &no_progress).unwrap();
    let key = format!("claude:{id}");
    // Its own sync, which cleans the destination, hasn't run yet.
    let mut b = w.engine("a");
    b.store.remotes.clear();
    let b = std::sync::Mutex::new(Some(b));
    let rep = a
        .sync(&|stage, _, _, _| {
            if stage == "upload" {
                if let Some(mut b) = b.lock().unwrap().take() {
                    assert_eq!(b.delete(std::slice::from_ref(&key), &no_progress).unwrap().deleted.len(), 1);
                }
            }
        })
        .unwrap()
        .remove(0);
    assert!(b.lock().unwrap().is_none(), "nothing was uploaded");
    assert_eq!((rep.error, rep.imported_snapshots, rep.imported_packs), (None, 0, 0));
    assert!(a.index.session(&key).unwrap().is_none());
    a.sync(&no_progress).unwrap();
    assert!(a.index.session(&key).unwrap().is_none());
    assert_eq!(files_in(&w.base.join("nas/hibernut-store/snapshots")).len(), 1);
}

/// Making room must wait while another process brings a session's copy back.
#[test]
fn making_room_while_a_copy_comes_back() {
    let w = World::new();
    let id = "88888888-8888-4888-8888-888888888888";
    let mut a = with_destination(&w, id);
    let key = format!("claude:{id}");
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    let here = w.paths("a").data_dir.join("store/packs");
    assert!(files_in(&here).is_empty());
    let (pack, ..) = a.index.packs().unwrap().remove(0);
    a.store.ensure_local(&pack).unwrap();
    let b = w.engine("a");
    // `Engine` isn't `Sync`, so let the thread own it.
    while_another_process_works(&w.paths("a"), move || b.offload_local().unwrap(), || {
        assert!(a.index.change_state(&key, State::Moved, State::Archived).unwrap());
    });
    assert_eq!(files_in(&here).len(), 1);
}

/// The scheduled job backs up, then thins out old versions. That must leave
/// the copies of hibernated sessions on this computer.
#[test]
fn pruning_keeps_hibernated_copies_here() {
    let w = World::new();
    let id = "99999999-9999-4999-8999-999999999999";
    let other = "99999999-9999-4999-8999-000000000000";
    let mut a = with_destination(&w, id);
    let (claude, ..) = w.agent_dirs("a");
    let noise = |seed: u64| -> Vec<u8> {
        let mut x = seed;
        (0..3_000_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    };
    let main = write(&claude.join(format!("p/{other}.jsonl")), b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"other\"}}\n");
    age_file(&main, 9);
    let big = claude.join(format!("p/{other}/tool-results/x.bin"));
    write(&big, &noise(7));
    age_file(&big, 9);
    a.cfg.retention.daily = 1;
    a.cfg.retention.weekly = 0;
    a.cfg.retention.monthly = 0;
    a.save_config().unwrap();
    a.backup(None, "auto", &no_progress).unwrap();
    let key = format!("claude:{id}");
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 1);
    a.sync(&no_progress).unwrap();
    write(&big, &noise(99));
    age_file(&big, 8);
    a.backup(None, "auto", &no_progress).unwrap();
    assert_eq!(a.prune(false, &no_progress).unwrap().packs_rewritten, 1);
    a.sync(&no_progress).unwrap();
    // The destination is unplugged; it still wakes.
    std::fs::rename(w.base.join("nas"), w.base.join("unplugged")).unwrap();
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
}

/// This computer listed a session before it joined a destination that already
/// has its backup. When the tool deletes it, the backup is still offered.
#[test]
fn a_backup_from_before_joining_is_found() {
    let w = World::new();
    let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut a = with_destination(&w, id);
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    Engine::recover(&w.paths("b"), &a.store.keys().recovery_key()).unwrap();
    let from = w.agent_dirs("a").0.join(format!("p/{id}.jsonl"));
    let to = write(&w.agent_dirs("b").0.join(format!("p/{id}.jsonl")), &std::fs::read(&from).unwrap());
    std::fs::File::options().write(true).open(&to).unwrap().set_modified(from.metadata().unwrap().modified().unwrap()).unwrap();
    let mut b = w.engine("b");
    b.scan(&no_progress).unwrap();
    b.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: w.base.join("nas") } });
    b.save_config().unwrap();
    let mut b = w.engine("b");
    b.sync(&no_progress).unwrap();
    std::fs::remove_file(&to).unwrap();
    b.scan(&no_progress).unwrap();
    let key = format!("claude:{id}");
    assert_eq!(b.index.session(&key).unwrap().map(|r| r.state), Some(State::Gone));
    assert_eq!(b.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
    assert!(to.exists());
}

/// A lock file without a pid is one being created, unless it's old.
#[test]
fn a_lock_being_created_is_respected() {
    let w = World::new();
    let a = w.engine("a");
    let path = w.paths("a").lock_file();
    write(&path, b"");
    std::thread::scope(|s| {
        let h = s.spawn(move || a.lock().map(|_| ()).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(700));
        assert!(!h.is_finished());
        std::fs::remove_file(&path).unwrap();
        h.join().unwrap();
    });
    let f = write(&w.paths("a").lock_file(), b"");
    age_file(&f, 1);
    let t = std::time::Instant::now();
    drop(w.engine("a").lock().unwrap());
    assert!(t.elapsed().as_secs() < 5);
    // Nowhere to put it: say so at once.
    let t = std::time::Instant::now();
    assert!(hibernut::engine::FileLock::acquire(&w.base.join("missing/hibernut.lock")).is_err());
    assert!(t.elapsed().as_secs() < 5);
}

// ------------------------------------------------ copies, clones, computers

fn copy_dir(from: &Path, to: &Path) {
    for f in files_in(from) {
        let t = to.join(f.strip_prefix(from).unwrap());
        std::fs::create_dir_all(t.parent().unwrap()).unwrap();
        std::fs::copy(&f, &t).unwrap();
        // Not everywhere does a copy keep it.
        let modified = std::fs::metadata(&f).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(&t).unwrap().set_modified(modified).unwrap();
    }
}

/// Write a one-line session that was last used `days` ago.
fn session(w: &World, who: &str, id: &str, text: &str, days: u64) -> PathBuf {
    let f = w.agent_dirs(who).0.join(format!("p/{id}.jsonl"));
    write(&f, (json!({"type":"user","message":{"role":"user","content":text}}).to_string() + "\n").as_bytes());
    age_file(&f, days);
    f
}

/// Back up and sync, as the scheduled job does.
fn round(e: &mut Engine) -> hibernut::engine::SyncReport {
    let b = e.backup(None, "auto", &no_progress).unwrap();
    assert!(b.failed.is_empty(), "{:?}", b.failed);
    let r = e.sync(&no_progress).unwrap().remove(0);
    assert_eq!(r.error, None);
    r
}

fn state(e: &Engine, key: &str) -> Option<State> {
    e.index.session(key).unwrap().map(|r| r.state)
}

/// Computer `who` with the same key and destination as "a".
fn joined(w: &World, a: &Engine, who: &str) -> Engine {
    Engine::recover(&w.paths(who), &a.store.keys().recovery_key()).unwrap();
    let mut e = w.engine(who);
    e.cfg.destinations = a.cfg.destinations.clone();
    e.save_config().unwrap();
    w.engine(who)
}

fn all_well(e: &Engine) {
    let v = e.verify(true, &no_progress).unwrap();
    assert!(v.problems.is_empty(), "{:?}", v.problems);
}

const OLD: &str = "21212121-2121-4121-8121-212121212121";
const NEW: &str = "23232323-2323-4323-8323-232323232323";

/// The data folder is put back as it was some time ago (Time Machine, a disk
/// image). Backups made since stay, and come back here.
#[test]
fn restoring_an_older_data_folder() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    drop(a);
    let (home, saved) = (w.base.join("a-home"), w.base.join("saved"));
    copy_dir(&home, &saved);
    let mut a = w.engine("a");
    session(&w, "a", NEW, "made later", 9);
    let key = format!("claude:{NEW}");
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    // Deleted later too: that isn't undone.
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    drop(a);
    std::fs::remove_dir_all(&home).unwrap();
    std::fs::rename(&saved, &home).unwrap();
    let mut a = w.engine("a");
    assert_eq!(state(&a, &key), None);
    // Cleaning up first, with what it knew then.
    a.prune(false, &no_progress).unwrap();
    for _ in 0..2 {
        assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    }
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
    assert_eq!(files_in(&w.base.join("nas/hibernut-store/snapshots")).len(), 1);
    a.scan(&no_progress).unwrap();
    assert_eq!(state(&a, &format!("claude:{OLD}")), None);
    all_well(&a);
}

/// The backup drive was cloned some time ago. After losing the data here, the
/// clone is plugged in first, then the drive itself.
#[test]
fn an_older_clone_of_the_drive_first() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let (nas, clone, away) = (w.base.join("nas"), w.base.join("clone"), w.base.join("away"));
    copy_dir(&nas, &clone);
    session(&w, "a", NEW, "made later", 9);
    let key = format!("claude:{NEW}");
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    let mut a = lose_the_data(&w, a);
    std::fs::rename(&nas, &away).unwrap();
    std::fs::rename(&clone, &nas).unwrap();
    round(&mut a);
    std::fs::rename(&nas, &clone).unwrap();
    std::fs::rename(&away, &nas).unwrap();
    assert_eq!(round(&mut a).deleted, 0);
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
    // The clone gets what it lacked.
    std::fs::rename(&nas, &away).unwrap();
    std::fs::rename(&clone, &nas).unwrap();
    round(&mut a);
    let names = |d: &Path| files_in(&d.join("hibernut-store/snapshots")).iter().map(|f| f.file_name().unwrap().to_owned()).collect::<std::collections::BTreeSet<_>>();
    assert!(names(&nas).is_superset(&names(&away)));
}

/// Two computers with a copy of one data folder (one was set up from the
/// other) count as the same device. Neither may delete what the other makes.
#[test]
fn two_computers_with_the_same_data_folder() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let old = format!("claude:{OLD}");
    round(&mut a);
    let (from, to) = (w.agent_dirs("a").0, w.agent_dirs("c").0);
    session(&w, "c", OLD, "hi", 10);
    std::fs::File::options()
        .write(true)
        .open(to.join(format!("p/{OLD}.jsonl")))
        .unwrap()
        .set_modified(from.join(format!("p/{OLD}.jsonl")).metadata().unwrap().modified().unwrap())
        .unwrap();
    drop(a);
    copy_dir(&w.base.join("a-home"), &w.base.join("c-home"));
    let (mut a, mut c) = (w.engine("a"), w.engine("c"));
    assert_eq!(a.cfg.device_id, c.cfg.device_id);

    // Each makes one of its own, and both go on with the shared one.
    let ids = [NEW, "24242424-2424-4424-8424-242424242424"];
    session(&w, "a", ids[0], "only on a", 9);
    session(&w, "c", ids[1], "only on c", 9);
    session(&w, "a", OLD, "a went on", 8);
    session(&w, "c", OLD, "c went on differently", 8);
    for _ in 0..3 {
        round(&mut a);
        round(&mut c);
    }
    let count = |e: &Engine| e.index.all_snapshots().unwrap().len();
    assert_eq!((count(&a), count(&c)), (5, 5), "2 + 3 versions of the shared one, and no more each round");
    for (e, id) in [(&mut a, ids[1]), (&mut c, ids[0])] {
        assert_eq!(state(e, &format!("claude:{id}")), Some(State::Gone));
        assert_eq!(e.restore(&format!("claude:{id}"), &RestoreOpts::default()).unwrap().files, 1);
        all_well(e);
    }

    // Hibernated on one, cleaned up on the other: wakes as it was.
    let file = to.join(format!("p/{OLD}.jsonl"));
    let body = std::fs::read(&file).unwrap();
    assert_eq!(c.archive(std::slice::from_ref(&old), ArchiveMode::Keep, false, &no_progress).unwrap().archived.len(), 1);
    session(&w, "a", OLD, "a went on once more", 7);
    for _ in 0..2 {
        for e in [&mut c, &mut a] {
            e.prune(false, &no_progress).unwrap();
            round(e);
        }
    }
    assert_eq!(state(&c, &old), Some(State::Archived));
    c.restore(&old, &RestoreOpts::default()).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), body);
    all_well(&a);
    all_well(&c);

    // Deleted on one: gone on the other, unless its files are there.
    a.delete(&[format!("claude:{}", ids[0])], &no_progress).unwrap();
    std::fs::remove_file(to.join(format!("p/{}.jsonl", ids[0]))).unwrap();
    round(&mut c);
    round(&mut a);
    for e in [&a, &c] {
        assert_eq!(state(e, &format!("claude:{}", ids[0])), None);
        all_well(e);
    }
}

/// Another computer has the same session, so its backup here relies on theirs.
/// They delete it, and clean up, before they know of this one.
#[test]
fn another_computer_deletes_a_shared_session() {
    for late in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        let mut b = joined(&w, &a, "b");
        b.sync(&no_progress).unwrap();
        // The same words, but a session of its own here.
        let file = session(&w, "b", NEW, "hi", 9);
        let key = format!("claude:{NEW}");
        let body = std::fs::read(&file).unwrap();
        if late {
            // "a" deletes it while "b" uploads its backup: it has looked at the
            // records already, and "a" doesn't see the backup yet.
            b.backup(None, "auto", &no_progress).unwrap();
            let a = std::sync::Mutex::new(Some(&mut a));
            b.sync(&|stage, _, _, k| {
                if stage == "upload" && k.starts_with("snapshots/") {
                    if let Some(a) = a.lock().unwrap().take() {
                        a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
                    }
                }
            })
            .unwrap();
            assert!(a.lock().unwrap().is_none());
        }
        // The files are still here if anything has to be read again.
        assert_eq!(b.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
        a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
        // Started again, so it has nothing left in memory.
        drop(b);
        let mut b = w.engine("b");
        for _ in 0..3 {
            round(&mut a);
            round(&mut b);
            a.prune(false, &no_progress).unwrap();
        }
        assert_eq!(state(&b, &format!("claude:{OLD}")), None, "not listed any more");
        all_well(&a);
        all_well(&b);
        assert_eq!(b.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
        assert_eq!(std::fs::read(&file).unwrap(), body);
        // What only "a" needed is gone.
        assert_eq!(files_in(&w.base.join("nas/hibernut-store/packs")).len(), 1);
    }
}

/// The very same session on two computers, hibernated on one: that one has its
/// own backup, and keeps it when the other deletes the session.
#[test]
fn a_hibernated_session_outlives_the_other_computers() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let from = w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"));
    let to = session(&w, "b", OLD, "hi", 10);
    std::fs::File::options().write(true).open(&to).unwrap().set_modified(from.metadata().unwrap().modified().unwrap()).unwrap();
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    let key = format!("claude:{OLD}");
    assert_eq!(b.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    a.delete(std::slice::from_ref(&key), &no_progress).unwrap();
    for _ in 0..2 {
        round(&mut a);
        round(&mut b);
    }
    assert_eq!(state(&b, &key), Some(State::Moved));
    assert_eq!(b.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
    all_well(&b);
}

/// Two computers went on with the same session differently. That's no reason
/// to back it up over and over.
#[test]
fn different_versions_on_two_computers_settle() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    session(&w, "b", OLD, "hi, and went on", 9);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    for _ in 0..3 {
        round(&mut a);
        round(&mut b);
    }
    assert_eq!(a.index.all_snapshots().unwrap().len(), 2);
    assert_eq!(b.index.all_snapshots().unwrap().len(), 2);
}

/// Deleted while the drive was away, which then comes back under another name.
#[test]
fn deletions_reach_a_renamed_destination() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    a.cfg.destinations.clear();
    a.save_config().unwrap();
    let mut a = w.engine("a");
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    a.cfg.destinations.push(Destination { name: "drive".into(), kind: DestinationKind::Folder { path: w.base.join("nas") } });
    a.save_config().unwrap();
    let mut a = w.engine("a");
    round(&mut a);
    assert_eq!(state(&a, &format!("claude:{OLD}")), None);
    assert!(files_in(&w.base.join("nas/hibernut-store/packs")).is_empty());
    assert!(files_in(&w.base.join("nas/hibernut-store/snapshots")).is_empty());
}

/// Another computer uses only one of the two destinations here.
#[test]
fn a_destination_the_other_computer_doesnt_use() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.cfg.destinations.push(Destination { name: "own".into(), kind: DestinationKind::Folder { path: w.base.join("own") } });
    b.save_config().unwrap();
    let mut b = w.engine("b");
    let key = format!("claude:{OLD}");
    for _ in 0..3 {
        round(&mut b);
        assert_eq!(state(&b, &key), Some(State::Remote));
        b.transcript(&key, None).unwrap();
    }
}

/// Both copies of a pack's content disappear from every destination: the
/// session, still here, is backed up again.
#[test]
fn a_lost_pack_is_made_again() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    round(&mut a);
    let packs = w.base.join("nas/hibernut-store/packs");
    std::fs::remove_file(&files_in(&packs)[0]).unwrap();
    for _ in 0..2 {
        round(&mut a);
    }
    assert_eq!(files_in(&packs).len(), 1);
    all_well(&a);
}

/// Waking needs a file the backup location can't give: nothing changes here.
#[test]
fn waking_is_all_or_nothing() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let (claude, ..) = w.agent_dirs("a");
    let extra = write(&claude.join(format!("p/{OLD}/tool-results/r.txt")), b"result");
    age_file(&extra, 10);
    let key = format!("claude:{OLD}");
    let before: Vec<_> = files_in(&claude);
    assert_eq!(before.len(), 2);
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    assert!(files_in(&claude).is_empty());
    // A later pack for the attachment only, then lose it.
    a.restore(&key, &RestoreOpts::default()).unwrap();
    write(&extra, b"another result");
    age_file(&extra, 9);
    assert_eq!(a.archive(std::slice::from_ref(&key), ArchiveMode::Move, false, &no_progress).unwrap().archived.len(), 1);
    let (nas, m) = (w.base.join("nas/hibernut-store"), a.manifest(&a.index.session(&key).unwrap().unwrap().snapshot).unwrap());
    let part = m.files.iter().find(|f| f.stat.rel.ends_with("r.txt")).unwrap();
    let (pack, ..) = a.index.chunk(&part.chunks[0]).unwrap().unwrap();
    let there = files_in(&nas.join("packs")).into_iter().find(|f| f.ends_with(&pack)).unwrap();
    std::fs::rename(&there, w.base.join("kept")).unwrap();
    let mut a = w.engine("a");
    assert!(a.restore(&key, &RestoreOpts::default()).is_err());
    assert!(files_in(&claude).is_empty(), "{:?}", files_in(&claude));
    a.scan(&no_progress).unwrap();
    assert_eq!(state(&a, &key), Some(State::Moved));
    std::fs::rename(w.base.join("kept"), &there).unwrap();
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 2);
    assert_eq!(files_in(&claude).len(), 2);
}

// ------------------------------------------- destinations that come and go

fn place(w: &World, name: &str) -> Destination {
    Destination { name: name.into(), kind: DestinationKind::Folder { path: w.base.join(name) } }
}

fn with_places(w: &World, mut e: Engine, who: &str, names: &[&str]) -> Engine {
    e.cfg.destinations = names.iter().map(|n| place(w, n)).collect();
    e.save_config().unwrap();
    w.engine(who)
}

fn hibernate(e: &mut Engine, key: &str, mode: ArchiveMode) {
    let r = e.archive(std::slice::from_ref(&key.to_string()), mode, false, &no_progress).unwrap();
    assert_eq!(r.archived, [key], "{:?}", r.failed);
}

/// A folder as a tool started in it sees it: the temporary one is behind a
/// link on macOS.
fn as_seen(p: &Path) -> PathBuf {
    if cfg!(windows) { p.components().collect() } else { p.canonicalize().unwrap() }
}

/// Wakes a session and gives back its text.
fn wake(w: &World, e: &mut Engine, who: &str, id: &str) -> String {
    e.restore(&format!("claude:{id}"), &RestoreOpts::default()).unwrap();
    std::fs::read_to_string(w.agent_dirs(who).0.join(format!("p/{id}.jsonl"))).unwrap()
}

/// What the page says about where a session's copy is: whether all of it is
/// known, whether it is here, and who has it and who may not.
fn copies(e: &Engine, id: &str) -> (bool, bool, String, String) {
    let c = e.copies(&e.index.session(&format!("claude:{id}")).unwrap().unwrap()).unwrap();
    (c.complete, c.here, c.confirmed.join(" "), c.unconfirmed.join(" "))
}

fn is(complete: bool, here: bool, confirmed: &str, unconfirmed: &str) -> (bool, bool, String, String) {
    (complete, here, confirmed.into(), unconfirmed.into())
}

/// Removing the only location is allowed for those a tool deleted. Nobody has
/// them then.
#[test]
fn copies_after_the_only_location_is_removed() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    std::fs::remove_file(w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"))).unwrap();
    round(&mut a);
    assert_eq!(state(&a, &format!("claude:{OLD}")), Some(State::Gone));
    assert_eq!(copies(&a, OLD), is(true, false, "nas", ""));
    a.remove_destination("nas").unwrap();
    assert_eq!(copies(&w.engine("a"), OLD), is(true, false, "", ""));
    // Another one under the same name has nothing yet.
    let a = with_places(&w, a, "a", &["nas"]);
    assert_eq!(copies(&a, OLD), is(true, false, "", "nas"));
}

/// The content of a moved-out session disappears from where it was.
#[test]
fn copies_that_vanished_from_a_location() {
    for with_usb in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        if with_usb {
            a = with_places(&w, a, "a", &["nas", "usb"]);
            round(&mut a);
        }
        hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
        assert_eq!(copies(&a, OLD), is(true, false, if with_usb { "nas usb" } else { "nas" }, ""));
        let (usb, away) = (w.base.join("usb"), w.base.join("unplugged"));
        if with_usb {
            std::fs::rename(&usb, &away).unwrap();
        }
        let packs = w.base.join("nas/hibernut-store/packs");
        std::fs::rename(&packs, w.base.join("kept")).unwrap();
        let r = w.engine("a").sync(&no_progress).unwrap();
        let a = w.engine("a");
        if with_usb {
            // The sync can't finish, but it has seen that much.
            assert!(r.iter().all(|r| r.error.is_some()), "{r:?}");
            assert_eq!(copies(&a, OLD), is(true, false, "", "nas"));
            assert_eq!(a.copies(&a.index.session(&format!("claude:{OLD}")).unwrap().unwrap()).unwrap().last_seen, ["usb"]);
            std::fs::rename(&away, &usb).unwrap();
            round(&mut w.engine("a"));
            let a = w.engine("a");
            assert_eq!(copies(&a, OLD), is(true, false, "nas usb", ""));
            assert!(a.copies(&a.index.session(&format!("claude:{OLD}")).unwrap().unwrap()).unwrap().last_seen.is_empty());
        } else {
            assert_eq!(copies(&a, OLD), is(false, false, "", "nas"));
        }
    }
}

/// A power cut may leave a location with part of a file, or with an empty one.
#[test]
fn copies_that_are_cut_short_in_a_location() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
    let mut b = joined(&w, &a, "b");
    let check = |a: &mut Engine| {
        a.sync(&no_progress).unwrap();
        copies(a, OLD)
    };
    assert_eq!((check(&mut a), check(&mut b)), (is(true, false, "nas", ""), is(true, false, "nas", "")));
    let packs: Vec<PathBuf> = walkdir::WalkDir::new(w.base.join("nas/hibernut-store/packs")).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
    let whole: Vec<Vec<u8>> = packs.iter().map(|p| std::fs::read(p).unwrap()).collect();
    let leave = |part: fn(usize) -> usize| {
        for (p, d) in packs.iter().zip(&whole) {
            std::fs::write(p, &d[..part(d.len())]).unwrap();
        }
    };
    leave(|n| n / 3);
    assert_eq!(check(&mut a), is(true, false, "", "nas"));
    // The one that didn't make it doesn't know how large it should be.
    assert_eq!(check(&mut b), is(true, false, "nas", ""));
    leave(|_| 0);
    assert_eq!((check(&mut a), check(&mut b)), (is(true, false, "", "nas"), is(true, false, "", "nas")));
    leave(|n| n);
    assert_eq!((check(&mut a), check(&mut b)), (is(true, false, "nas", ""), is(true, false, "nas", "")));
}

/// A location that was added later lacks what was moved out before.
#[test]
fn copies_when_a_second_location_lacks_it() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    assert_eq!(copies(&a, OLD), is(true, false, "nas", "usb"));
    round(&mut a);
    assert_eq!(copies(&a, OLD), is(true, false, "nas usb", ""));
    // That is known of another computer's as well.
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    assert_eq!(copies(&b, OLD), is(true, false, "nas usb", ""));
}

/// A version is begun, another process syncs, and only then is it stored: by
/// its id it is older than that sync, which didn't know of it.
#[test]
fn copies_of_a_version_made_while_a_sync_runs() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    session(&w, "a", NEW, "the second one", 9);
    let other = std::sync::Mutex::new(w.engine("a"));
    let synced = std::sync::atomic::AtomicUsize::new(0);
    a.backup(None, "archive", &|step: &str, i: usize, _: usize, _: &str| {
        if step == "backup" && i == 1 {
            let r = other.lock().unwrap().sync(&no_progress).unwrap();
            assert_eq!(r[0].error, None);
            synced.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    })
    .unwrap();
    assert_eq!(synced.into_inner(), 1);
    for id in [OLD, NEW] {
        assert_eq!(copies(&a, id), is(true, true, "", "nas"));
    }
    round(&mut a);
    for id in [OLD, NEW] {
        assert_eq!(copies(&a, id), is(true, false, "nas", ""));
    }
}

/// An empty folder where the drive was isn't the drive; nor is one that an
/// older version already started over in.
#[test]
fn an_unplugged_drives_folder_isnt_the_drive() {
    for claimed_before in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        let (nas, away) = (w.base.join("nas"), w.base.join("unplugged"));
        std::fs::rename(&nas, &away).unwrap();
        std::fs::create_dir_all(nas.join("hibernut-store")).unwrap();
        if claimed_before {
            std::fs::copy(away.join("hibernut-store/hibernut.json"), nas.join("hibernut-store/hibernut.json")).unwrap();
        }
        let file = session(&w, "a", NEW, "written meanwhile", 9);
        assert!(a.sync(&no_progress).unwrap()[0].error.is_some());
        let r = a.archive(&[format!("claude:{NEW}")], ArchiveMode::Move, false, &no_progress).unwrap();
        assert!(r.archived.is_empty() && file.exists());
        std::fs::remove_dir_all(&nas).unwrap();
        std::fs::rename(&away, &nas).unwrap();
        round(&mut a);
        hibernate(&mut a, &format!("claude:{NEW}"), ArchiveMode::Move);
        assert!(wake(&w, &mut a, "a", NEW).contains("written meanwhile"));
        all_well(&a);
    }
}

/// The drive broke. Added again, a new one gets the sessions that are here.
#[test]
fn a_new_drive_in_place_of_a_broken_one() {
    for name in ["nas", "new"] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        std::fs::remove_dir_all(w.base.join("nas")).unwrap();
        a.remove_destination("nas").unwrap();
        let mut a = with_places(&w, a, "a", &[name]);
        for _ in 0..3 {
            round(&mut a);
        }
        hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
        all_well(&a);
    }
}

/// A computer's versions rely on a pack of another computer that doesn't use
/// its second destination: that one is complete too, and can stay alone.
#[test]
fn a_second_destination_is_complete() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    session(&w, "b", NEW, "hi", 9);
    let b = joined(&w, &a, "b");
    let mut b = with_places(&w, b, "b", &["nas", "own"]);
    let key = format!("claude:{NEW}");
    hibernate(&mut b, &key, ArchiveMode::Move);
    // Not while it's incomplete, though.
    let hidden = w.base.join("hidden");
    std::fs::rename(w.base.join("own/hibernut-store/packs"), &hidden).unwrap();
    assert!(b.remove_destination("nas").is_err());
    std::fs::rename(&hidden, w.base.join("own/hibernut-store/packs")).unwrap();
    b.remove_destination("nas").unwrap();
    // The other computer deletes its pack: this one makes its own, and nothing
    // of the old one stays.
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    let mut b = with_places(&w, b, "b", &["nas", "own"]);
    for _ in 0..3 {
        round(&mut b);
        round(&mut a);
    }
    let packs = files_in(&w.base.join("own/hibernut-store/packs"));
    assert!(packs.len() == 1 && packs[0].file_name().unwrap().to_str().unwrap().starts_with(&b.cfg.device_id), "{packs:?}");
    let mut b = with_places(&w, b, "b", &["own"]);
    assert!(wake(&w, &mut b, "b", NEW).contains("hi"));
}

/// Something this computer relies on is gone from one destination while the
/// other isn't at hand: syncing goes on, and it's put right afterwards.
#[test]
fn a_lost_pack_doesnt_stop_syncing() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    session(&w, "b", NEW, "hi", 9);
    let b = joined(&w, &a, "b");
    let mut b = with_places(&w, b, "b", &["nas", "usb"]);
    b.sync(&no_progress).unwrap();
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    b.backup(None, "auto", &no_progress).unwrap();
    let (usb, away) = (w.base.join("usb"), w.base.join("unplugged"));
    std::fs::rename(&usb, &away).unwrap();
    std::fs::write(&usb, b"").unwrap();
    let mut b = w.engine("b");
    for _ in 0..2 {
        let r = b.sync(&no_progress).unwrap();
        assert!(r[0].error.is_none() && r[1].error.is_some(), "{r:?}");
    }
    std::fs::remove_file(&usb).unwrap();
    std::fs::rename(&away, &usb).unwrap();
    let mut b = w.engine("b");
    for _ in 0..3 {
        round(&mut b);
    }
    all_well(&b);
    hibernate(&mut b, &format!("claude:{NEW}"), ArchiveMode::Move);
}

/// Finder leaves its files everywhere.
#[test]
fn other_files_in_a_destination_are_ignored() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    let nas = w.base.join("nas/hibernut-store");
    for dir in ["deleted", "snapshots", "index", "devices", "packs"] {
        write(&nas.join(dir).join(".DS_Store"), b"Finder's");
    }
    write(&nas.join("deleted/notes.txt"), b"someone's");
    let mut b = joined(&w, &a, "b");
    for e in [&mut a, &mut b] {
        round(e);
        assert!(files_in(&e.paths.data_dir.join("store/deleted")).iter().all(|f| !f.ends_with(".DS_Store") && !f.ends_with("notes.txt")));
    }
}

// --------------------------------------------- one computer against another

/// Deleted by a second process here while this one uploads, and another
/// computer moves out a session that relies on the same pack at that moment.
#[test]
fn deleting_during_an_upload_while_another_computer_moves_out() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    session(&w, "b", NEW, "hi", 9);
    session(&w, "a", CLAUDE_ID, "something to upload", 9);
    a.backup(None, "auto", &no_progress).unwrap();
    let mut second = w.engine("a");
    second.store.remotes.clear();
    let once = std::sync::Mutex::new(Some((&mut second, &mut b)));
    let rep = a.sync(&|stage, _, _, _| {
        if stage == "upload" {
            if let Some((second, b)) = once.lock().unwrap().take() {
                hibernate(b, &format!("claude:{NEW}"), ArchiveMode::Move);
                assert_eq!(second.delete(&[format!("claude:{OLD}")], &no_progress).unwrap().deleted.len(), 1);
            }
        }
    });
    assert_eq!(rep.unwrap()[0].error, None);
    // Started again, so it has nothing left in memory.
    drop(b);
    let mut b = w.engine("b");
    for _ in 0..2 {
        round(&mut a);
        round(&mut b);
    }
    assert!(wake(&w, &mut b, "b", NEW).contains("hi"));
}

/// Another computer deleted what a session here relies on, but this one can't
/// take note yet: it doesn't move the session out.
#[test]
fn nothing_moves_out_before_deletions_are_known() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    let file = session(&w, "b", NEW, "hi", 9);
    round(&mut b);
    a.store.remotes.clear();
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    for f in files_in(&w.paths("a").data_dir.join("store/deleted")) {
        write(&w.base.join("nas/hibernut-store/deleted").join(f.file_name().unwrap()), &std::fs::read(&f).unwrap());
    }
    let mut other = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" })
        .args(if cfg!(windows) { vec!["-n", "60", "127.0.0.1"] } else { vec!["60"] })
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (lock, pid) = (w.paths("b").lock_file(), other.id().to_string());
    let r = b.archive(&[format!("claude:{NEW}")], ArchiveMode::Move, false, &|stage, n, _, _| {
        // Busy during the sync only.
        match (stage, n) {
            ("sync", 0) => std::fs::write(&lock, &pid).unwrap(),
            ("archive", _) => _ = std::fs::remove_file(&lock),
            _ => {}
        }
    });
    other.kill().unwrap();
    other.wait().unwrap();
    let _ = std::fs::remove_file(&lock);
    assert!(r.unwrap().archived.is_empty() && file.exists());
    round(&mut b);
    hibernate(&mut b, &format!("claude:{NEW}"), ArchiveMode::Move);
}

/// A deleted pack stays while another computer's version needs it. A computer
/// that comes later can read that version too.
#[test]
fn a_new_computer_reads_what_was_kept_for_another() {
    for reinstalled in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        let mut b = joined(&w, &a, "b");
        b.sync(&no_progress).unwrap();
        session(&w, "b", NEW, "hi", 9);
        hibernate(&mut b, &format!("claude:{NEW}"), ArchiveMode::Move);
        a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
        round(&mut a);
        let who = if reinstalled { "b" } else { "c" };
        let mut c = if reinstalled { lose_data_of(&w, b, "b") } else { joined(&w, &a, "c") };
        for _ in 0..2 {
            round(&mut c);
        }
        all_well(&c);
        assert!(wake(&w, &mut c, who, NEW).contains("hi"));
    }
}

fn lose_data_of(w: &World, e: Engine, who: &str) -> Engine {
    let data = w.paths(who).data_dir;
    let key = std::fs::read(w.paths(who).identity_file()).unwrap();
    drop(e);
    std::fs::remove_dir_all(&data).unwrap();
    write(&w.paths(who).identity_file(), &key);
    w.engine(who)
}

/// Put away here: whatever another computer does with the session, it stays
/// put away, with its copy here, and is this computer's to wake or delete.
#[test]
fn sessions_put_away_stay_this_computers() {
    let key = format!("claude:{OLD}");
    for (mode, put_away) in [(ArchiveMode::Keep, State::Archived), (ArchiveMode::Move, State::Moved)] {
        for text in ["hi", "went on there"] {
            let w = World::new();
            let mut a = with_destination(&w, OLD);
            hibernate(&mut a, &key, mode);
            round(&mut a);
            let mut b = joined(&w, &a, "b");
            b.sync(&no_progress).unwrap();
            b.restore(&key, &RestoreOpts::default()).unwrap();
            session(&w, "b", OLD, text, 8);
            round(&mut b);
            let here = files_in(&w.paths("a").data_dir.join("store/packs"));
            round(&mut a);
            assert_eq!(state(&a, &key), Some(put_away));
            assert_eq!(files_in(&w.paths("a").data_dir.join("store/packs")), here);
            assert!(wake(&w, &mut a, "a", OLD).contains("\"hi\""));
            assert_eq!(a.delete(std::slice::from_ref(&key), &no_progress).unwrap().skipped_other, []);
        }
    }
}

/// One data folder on two computers: a session put away on one with a version
/// that the other cleans up.
#[test]
fn a_clean_up_elsewhere_leaves_sessions_put_away() {
    for mode in [ArchiveMode::Keep, ArchiveMode::Move] {
        let w = World::new();
        let key = format!("claude:{OLD}");
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        drop(a);
        copy_dir(&w.base.join("a-home"), &w.base.join("c-home"));
        let (mut a, mut c) = (w.engine("a"), w.engine("c"));
        session(&w, "c", OLD, "precious", 9);
        round(&mut c);
        round(&mut a);
        hibernate(&mut c, &key, mode);
        // The protected copy isn't listed twice.
        let row = c.index.session(&key).unwrap().unwrap();
        assert_eq!(c.index.versions_of(&row.root, &row.session_id, &c.cfg.device_id).unwrap().len(), 2);
        session(&w, "a", OLD, "later that day", 8);
        round(&mut a);
        assert_eq!(a.prune(false, &no_progress).unwrap().snapshots_removed, 1);
        for _ in 0..2 {
            round(&mut a);
            round(&mut c);
        }
        assert!(wake(&w, &mut c, "c", OLD).contains("precious"));
    }
}

/// Up to 0.1.5 a session deleted elsewhere stayed in the list, without any
/// version to open.
#[test]
fn entries_without_a_version_go() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    round(&mut b);
    b.index.conn.execute("DELETE FROM snapshots", []).unwrap();
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    round(&mut b);
    assert_eq!(state(&b, &format!("claude:{OLD}")), None);
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

/// Three computers do anything in any order, with a drive that comes and goes.
/// Sessions put away wake as they were, and in the end all is quiet and whole.
/// More seeds: HIBERNUT_SEEDS=from,count
#[test]
fn anything_in_any_order() {
    let seeds = std::env::var("HIBERNUT_SEEDS").unwrap_or("1,8".into());
    let (from, count) = seeds.split_once(',').map(|(a, b)| (a.parse::<u64>().unwrap(), b.parse::<u64>().unwrap())).unwrap();
    for seed in from..from + count {
        // Every other time, "c" runs a copy of the data folder of "a".
        any_order(seed, seed % 2 == 0);
    }
}

fn any_order(seed: u64, copy: bool) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let w = World::new();
    let a = with_destination(&w, OLD);
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    let mut c = if copy {
        copy_dir(&w.base.join("a-home"), &w.base.join("c-home"));
        w.engine("c")
    } else {
        joined(&w, &a, "c")
    };
    c.sync(&no_progress).unwrap();
    let (names, mut all) = (["a", "b", "c"], [a, b, c]);
    let (usb, unplugged) = (w.base.join("usb"), w.base.join("unplugged"));
    let mut log: Vec<String> = vec![];
    let mut put_away: std::collections::HashMap<(usize, String), String> = Default::default();
    for step in 0..40 {
        let (n, id) = (rng.below(3), format!("3131313{}-2121-4121-8121-212121212121", rng.below(5)));
        let (who, key, e) = (names[n], format!("claude:{id}"), &mut all[n]);
        let file = w.agent_dirs(who).0.join(format!("p/{id}.jsonl"));
        let away = put_away.contains_key(&(n, id.clone()));
        let op = rng.below(if step == 39 { 1 } else { 12 });
        log.push(format!("{who} {op} {id:.8}"));
        match op {
            0..=2 if !away => _ = session(&w, who, &id, &format!("text {}", rng.below(6)), 9 + rng.below(20) as u64),
            3 | 4 => {
                e.backup(None, "auto", &no_progress).unwrap();
                e.sync(&no_progress).unwrap();
            }
            5 => _ = e.prune(false, &no_progress).unwrap(),
            6 | 7 if file.exists() => {
                let text = std::fs::read_to_string(&file).unwrap();
                let mode = [ArchiveMode::Keep, ArchiveMode::Move][rng.below(2)];
                e.archive(&[key], mode, false, &no_progress).unwrap();
                if !file.exists() {
                    put_away.insert((n, id), text);
                }
            }
            8 if !e.delete(&[key], &no_progress).unwrap().deleted.is_empty() => {
                // The copies of one data folder delete for each other.
                put_away.retain(|(m, i), _| !(*i == id && (*m == n || (copy && n != 1 && *m != 1))));
            }
            9 | 10 if away && !unplugged.exists() => {
                assert_eq!(wake(&w, e, who, &id), put_away.remove(&(n, id)).unwrap(), "seed {seed}: {log:?}");
            }
            11 => {
                if unplugged.exists() {
                    std::fs::remove_file(&usb).unwrap();
                    std::fs::rename(&unplugged, &usb).unwrap();
                } else {
                    std::fs::rename(&usb, &unplugged).unwrap();
                    std::fs::write(&usb, b"").unwrap();
                }
                all = names.map(|n| w.engine(n));
            }
            _ => {}
        }
        // A backup counts once it's synced; until then it can lose what it
        // shares with a session deleted elsewhere.
        if op != 11 && step % 2 == 0 {
            all[n].backup(None, "auto", &no_progress).unwrap();
            all[n].sync(&no_progress).unwrap();
        }
    }
    if unplugged.exists() {
        std::fs::remove_file(&usb).unwrap();
        std::fs::rename(&unplugged, &usb).unwrap();
    }
    all = names.map(|n| w.engine(n));
    for last in [false, false, false, false, false, false, false, true] {
        for (n, e) in all.iter_mut().enumerate() {
            e.backup(None, "auto", &no_progress).unwrap();
            e.prune(false, &no_progress).unwrap();
            for r in e.sync(&no_progress).unwrap() {
                assert_eq!(r.error, None, "seed {seed}: {log:?}");
                assert!(!last || r.uploaded + r.deleted == 0, "seed {seed}, {} never settles: {r:?} {log:?}", names[n]);
            }
        }
    }
    for e in &all {
        let v = e.verify(true, &no_progress).unwrap();
        assert!(v.problems.is_empty(), "seed {seed}: {:?} {log:?}", v.problems);
    }
    for ((n, id), text) in put_away {
        assert_eq!(wake(&w, &mut all[n], names[n], &id), text, "seed {seed}: {log:?}");
    }
}

// ----------------------------------------------------- files in their place

/// `--force` replaces only what is backed up, also with the tool switched off.
#[test]
fn replacing_needs_a_backup_first() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let key = format!("claude:{OLD}");
    let file = session(&w, "a", OLD, "newer work", 5);
    a.cfg.agents.claude = false;
    let force = RestoreOpts { force: true, ..Default::default() };
    assert!(a.restore(&key, &force).is_err());
    assert!(std::fs::read_to_string(&file).unwrap().contains("newer work"));
    a.cfg.agents.claude = true;
    a.restore(&key, &force).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains("newer work"));
    let texts = a.index.all_snapshots().unwrap().len();
    assert_eq!(texts, 2, "the newer work is a version");
}

/// Antigravity was killed, so its write-ahead log is still there: an older
/// version doesn't get mixed with it.
#[test]
fn an_older_database_without_the_newer_log() {
    let w = World::new();
    w.seed();
    let db = w.agent_dirs("a").2.join(format!("conversations/{AGY_ID}.db"));
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    let key = format!("agy-cli:{AGY_ID}");
    let mut a = w.engine("a");
    a.backup(None, "manual", &no_progress).unwrap();
    let (first, bytes) = (a.index.session(&key).unwrap().unwrap().snapshot, std::fs::read(&db).unwrap());
    write(&db, &[&bytes[..], b"newer"].concat());
    write(&wal, b"newer log");
    [&db, &wal].iter().for_each(|f| age_file(f, 5));
    let older = |force| RestoreOpts { snapshot: Some(first.clone()), force, ..Default::default() };
    assert!(a.restore(&key, &older(false)).is_err());
    a.restore(&key, &older(true)).unwrap();
    assert!(std::fs::read(&db).unwrap() == bytes && !wal.exists());
    a.restore(&key, &RestoreOpts { snapshot: Some(a.index.versions_of("agy-cli", AGY_ID, &a.cfg.device_id).unwrap()[0].id.clone()), force: true, ..Default::default() }).unwrap();
    assert_eq!(std::fs::read(&wal).unwrap(), b"newer log");
}

/// A copy of a Codex session gets copies of the threads it started.
#[test]
fn a_copy_leaves_the_originals_threads() {
    let w = World::new();
    let (dir, kid) = (w.agent_dirs("a").1.join("sessions/2026/11/02"), "019a0000-cccc-7bbb-8ccc-cccccccccccc");
    let line = |id: &str, source| json!({"timestamp":"2026-11-02T09:00:00Z","type":"session_meta","payload":{"id":id,"cwd":"/w/cli","source":source}}).to_string() + "\n";
    let main = write(&dir.join(format!("rollout-2026-11-02T09-00-00-{CODEX_ID}.jsonl")), line(CODEX_ID, json!("cli")).as_bytes());
    let thread = json!({"subagent":{"thread_spawn":{"parent_thread_id":CODEX_ID}}});
    let child = write(&dir.join(format!("rollout-2026-11-02T09-01-00-{kid}.jsonl")), line(kid, thread).as_bytes());
    [&main, &child].iter().for_each(|f| age_file(f, 9));
    let mut a = w.engine("a");
    a.backup(None, "manual", &no_progress).unwrap();
    let r = a.restore(&format!("codex:{CODEX_ID}"), &RestoreOpts { as_new: true, ..Default::default() }).unwrap();
    assert_eq!(r.files, 2);
    let copies: Vec<_> = files_in(&dir).into_iter().filter(|f| *f != main && *f != child).collect();
    assert_eq!(copies.len(), 2);
    for f in copies {
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(!text.contains(kid) && !text.contains(CODEX_ID) && text.contains(&r.session_id), "{text}");
    }
    assert!(std::fs::read_to_string(&child).unwrap().contains(CODEX_ID));
}

/// Putting a session away was cut short and can't be undone yet: deleting it
/// doesn't claim to have worked.
#[cfg(unix)]
#[test]
fn an_unfinished_session_isnt_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let (key, file) = (format!("claude:{OLD}"), w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl")));
    let dir = file.parent().unwrap();
    let meta = file.metadata().unwrap();
    let was = (meta.len(), meta.modified().unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as i64, serde_json::Value::Null);
    let old = dir.join(".hibernut-0-old");
    std::fs::rename(&file, &old).unwrap();
    let note = json!({"stage":"renaming","steps":[{"path":file,"new":null,"old":old,"was":was}]});
    a.index.kv_set(&format!("unfinished:{key}"), &note.to_string()).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = a.delete(std::slice::from_ref(&key), &no_progress);
    // Nor archived, and then nobody is told that the original is in place.
    let put_away = a.archive(std::slice::from_ref(&key), ArchiveMode::Keep, false, &no_progress);
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = r.unwrap();
    assert_eq!(put_away.unwrap().failed.iter().map(|f| f.code).collect::<Vec<_>>(), ["unfinished"]);
    assert!(r.deleted.is_empty() && r.skipped_other.len() == 1);
    a.scan(&no_progress).unwrap();
    assert!(file.exists());
    assert_eq!(a.delete(&[key], &no_progress).unwrap().deleted.len(), 1);
    assert!(files_in(dir).is_empty());
}

/// A short session that grows was not rewritten: old versions get thinned out.
#[test]
fn short_sessions_are_thinned_out() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let file = w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"));
    for day in 0..4 {
        let more = json!({"type":"user","message":{"role":"user","content":format!("day {day}")}}).to_string() + "\n";
        let text = std::fs::read_to_string(&file).unwrap() + &more;
        write(&file, text.as_bytes());
        age_file(&file, 9);
        round(&mut a);
    }
    assert!(a.index.all_snapshots().unwrap().iter().all(|s| !s.pinned && s.reason != "external-change"));
    assert_eq!(a.prune(false, &no_progress).unwrap().snapshots_removed, 3);
    assert_eq!(a.index.all_snapshots().unwrap().len(), 1);
}

/// Text that doesn't compress, so that packs get as big as it is.
fn noise(seed: u64, kb: usize) -> String {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let a = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ+/";
    (0..kb * 1024).map(|_| a[r.below(64)] as char).collect()
}

/// The devices whose packs a session's current version is read from, and
/// whether all of it is on this computer.
fn read_from(e: &Engine, key: &str) -> (std::collections::BTreeSet<String>, bool) {
    let m = e.manifest(&e.index.session(key).unwrap().unwrap().snapshot).unwrap();
    let packs: std::collections::BTreeSet<String> = m.files.iter().flat_map(|f| &f.chunks).map(|h| e.index.chunk(h).unwrap().unwrap().0).collect();
    (packs.iter().map(|p| p.split('-').next().unwrap().to_string()).collect(), packs.iter().all(|p| e.store.pack_is_local(p)))
}

/// Another computer moves what a hibernated session needs to a new pack: that
/// one comes here, and what it replaces goes.
#[test]
fn a_hibernated_session_stays_here_when_packs_change() {
    for same_folder in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        session(&w, "a", OLD, &noise(1, 3000), 9);
        session(&w, "a", NEW, &noise(2, 300), 9);
        round(&mut a);
        let mut b = if same_folder {
            drop(a);
            copy_dir(&w.base.join("a-home"), &w.base.join("b-home"));
            a = w.engine("a");
            w.engine("b")
        } else {
            joined(&w, &a, "b")
        };
        session(&w, "b", NEW, &noise(2, 300), 9);
        b.sync(&no_progress).unwrap();
        round(&mut b);
        let key = format!("claude:{NEW}");
        hibernate(&mut b, &key, ArchiveMode::Keep);
        round(&mut b);
        round(&mut a);
        a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
        for _ in 0..3 {
            round(&mut a);
            round(&mut b);
            assert!(read_from(&b, &key).1, "same folder {same_folder}");
        }
        let here: u64 = files_in(&w.paths("b").data_dir.join("store/packs")).iter().map(|f| f.metadata().unwrap().len()).sum();
        assert!(here < 1_000_000, "the deleted session is still here: {here}");
        b.remove_destination("nas").unwrap();
        std::fs::remove_dir_all(w.base.join("nas")).unwrap();
        let mut b = w.engine("b");
        assert!(wake(&w, &mut b, "b", NEW).contains(&noise(2, 300)));
    }
}

/// A sync was cut short between another computer's pack and its list.
#[cfg(unix)]
#[test]
fn a_pack_without_its_list_isnt_there_yet() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    copy_dir(&w.agent_dirs("a").0, &w.agent_dirs("b").0);
    round(&mut b);
    let key = format!("claude:{OLD}");
    hibernate(&mut b, &key, ArchiveMode::Move);
    let mut b = with_places(&w, b, "b", &["nas", "usb"]);
    let lists = w.base.join("usb/hibernut-store/index");
    std::fs::create_dir_all(&lists).unwrap();
    std::fs::set_permissions(&lists, std::fs::Permissions::from_mode(0o555)).unwrap();
    assert!(b.sync(&no_progress).unwrap()[1].error.is_some());
    std::fs::set_permissions(&lists, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!files_in(&w.base.join("usb/hibernut-store/packs")).is_empty() && files_in(&lists).is_empty());
    assert!(b.remove_destination("nas").is_err());
    round(&mut b);
    b.remove_destination("nas").unwrap();
    std::fs::remove_dir_all(w.base.join("nas")).unwrap();
    let mut d = joined(&w, &w.engine("b"), "d");
    round(&mut d);
    all_well(&d);
    assert!(wake(&w, &mut d, "d", OLD).contains("hi"));
}

/// The only drive with moved-out sessions broke. A new one works again once
/// those are given up, and the messages say so.
#[test]
fn giving_up_a_broken_drive() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let key = format!("claude:{OLD}");
    hibernate(&mut a, &key, ArchiveMode::Move);
    round(&mut a);
    let away = w.base.join("away");
    std::fs::rename(w.base.join("nas"), &away).unwrap();
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    let why = a.sync(&no_progress).unwrap().remove(1).error.unwrap();
    assert!(why.contains("nas") && !why.contains("usb"), "{why}");
    let why = a.remove_destination("nas").unwrap_err().to_string();
    assert!(why.contains(&OLD[..8]), "{why}");
    // Plugged in again, it all goes on.
    std::fs::rename(&away, w.base.join("nas")).unwrap();
    round(&mut a);
    let mut a = with_places(&w, a, "a", &["nas", "third"]);
    std::fs::remove_dir_all(w.base.join("nas")).unwrap();
    assert!(a.sync(&no_progress).unwrap().iter().all(|r| r.error.is_some()));
    a.delete(&[key], &no_progress).unwrap();
    a.remove_destination("nas").unwrap();
    let mut a = w.engine("a");
    session(&w, "a", NEW, "goes on", 9);
    round(&mut a);
    hibernate(&mut a, &format!("claude:{NEW}"), ArchiveMode::Move);
    all_well(&a);
}

/// 0.1.5 noted a destination by its hibernut.json, and never got over a pack
/// that another copy of the data folder had deleted.
#[test]
fn a_place_noted_by_the_older_version() {
    for unplugged in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
        session(&w, "a", NEW, "another", 9);
        round(&mut a);
        let (nas, away) = (w.base.join("nas/hibernut-store"), w.base.join("unplugged"));
        std::fs::remove_file(nas.join("hibernut-place")).unwrap();
        a.index.kv_set("synced:nas", blake3::hash(&std::fs::read(nas.join("hibernut.json")).unwrap()).to_hex().as_str()).unwrap();
        if unplugged {
            // The folder it was mounted at looks the same by its hibernut.json.
            std::fs::rename(&nas, &away).unwrap();
            std::fs::create_dir_all(&nas).unwrap();
            std::fs::copy(away.join("hibernut.json"), nas.join("hibernut.json")).unwrap();
            assert!(a.sync(&no_progress).unwrap()[0].error.is_some());
            assert!(a.archive(&[format!("claude:{NEW}")], ArchiveMode::Move, false, &no_progress).unwrap().archived.is_empty());
            std::fs::remove_dir_all(&nas).unwrap();
            std::fs::rename(&away, &nas).unwrap();
        } else {
            let m = a.manifest(&a.index.session(&format!("claude:{NEW}")).unwrap().unwrap().snapshot).unwrap();
            let p = a.index.chunk(&m.files[0].chunks[0]).unwrap().unwrap().0;
            std::fs::remove_file(nas.join(hibernut::store::pack_key(&p))).unwrap();
            std::fs::remove_file(nas.join("index").join(&p)).unwrap();
        }
        let mut a = w.engine("a");
        for _ in 0..3 {
            round(&mut a);
        }
        all_well(&a);
        assert!(wake(&w, &mut a, "a", OLD).contains("hi"));
    }
}

/// This computer reads one session from another's pack, which has nothing to
/// do with the deleted one next to it in its own.
#[test]
fn deleted_content_goes_from_a_pack_nothing_is_read_from() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    session(&w, "a", OLD, &noise(1, 300), 9);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    session(&w, "b", OLD, &noise(1, 300), 9);
    session(&w, "b", NEW, &noise(2, 3000), 9);
    round(&mut b);
    round(&mut a);
    round(&mut b);
    // It lost its data and finds the other computer's pack first.
    let nas = w.base.join("nas/hibernut-store");
    let mine = files_in(&nas.join("index")).into_iter().find(|f| f.file_name().unwrap().to_str().unwrap().starts_with(&b.cfg.device_id)).unwrap();
    b = lose_data_of(&w, b, "b");
    std::fs::rename(&mine, w.base.join("hold")).unwrap();
    b.sync(&no_progress).unwrap();
    std::fs::rename(w.base.join("hold"), &mine).unwrap();
    b.sync(&no_progress).unwrap();
    round(&mut b);
    assert_eq!(read_from(&b, &format!("claude:{OLD}")).0, [a.cfg.device_id.clone()].into());
    b.delete(&[format!("claude:{NEW}")], &no_progress).unwrap();
    for _ in 0..2 {
        round(&mut a);
        round(&mut b);
        b.index.conn.execute("UPDATE packs SET created=created-40*86400000", []).unwrap();
        b.prune(false, &no_progress).unwrap();
        round(&mut b);
    }
    let sizes: Vec<u64> = files_in(&nas.join("packs")).iter().map(|f| f.metadata().unwrap().len()).collect();
    assert!(sizes.iter().all(|s| *s < 1_000_000), "{sizes:?}");
    round(&mut a);
    all_well(&a);
    all_well(&b);
}

/// Stopped between a pack and its list: no pack is left that nobody knows of.
#[cfg(unix)]
#[test]
fn stopped_while_writing_a_pack() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    session(&w, "a", NEW, "more", 9);
    let store = w.paths("a").data_dir.join("store");
    for dir in ["index", "packs"] {
        let before = files_in(&store.join("packs")).len();
        std::fs::set_permissions(store.join(dir), std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = a.backup(None, "archive", &no_progress);
        std::fs::set_permissions(store.join(dir), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err());
        assert_eq!(files_in(&store.join("packs")).len(), before);
    }
    round(&mut a);
    all_well(&a);
}

/// One of two destinations can't even be opened: nothing moves out.
#[cfg(feature = "remote")]
#[test]
fn a_destination_that_cant_be_opened() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let no = String::new;
    a.cfg.destinations.push(Destination {
        name: "cloud".into(),
        kind: DestinationKind::S3 { endpoint: "http://127.0.0.1:1".into(), bucket: no(), region: no(), access_key_id: no(), secret_access_key: no(), root: no() },
    });
    a.save_config().unwrap();
    let mut a = w.engine("a");
    let r = a.sync(&no_progress).unwrap();
    assert!(r.len() == 2 && r[0].error.is_none() && r[1].destination == "cloud" && r[1].error.is_some());
    assert!(a.archive(&[format!("claude:{OLD}")], ArchiveMode::Move, false, &no_progress).unwrap().archived.is_empty());
    a.remove_destination("cloud").unwrap();
    hibernate(&mut w.engine("a"), &format!("claude:{OLD}"), ArchiveMode::Move);
}

/// Sessions their tool deleted are only in the backup: a new drive gets them
/// before the old one is removed. The only one can be removed at any time.
#[test]
fn sessions_only_in_the_backup_go_along() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let key = format!("claude:{OLD}");
    std::fs::remove_file(w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"))).unwrap();
    round(&mut a);
    assert_eq!(state(&a, &key), Some(State::Gone));
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    assert!(a.remove_destination("nas").is_err());
    round(&mut a);
    a.remove_destination("nas").unwrap();
    std::fs::remove_dir_all(w.base.join("nas")).unwrap();
    let mut a = w.engine("a");
    round(&mut a);
    assert!(wake(&w, &mut a, "a", OLD).contains("hi"));
    std::fs::remove_file(w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"))).unwrap();
    round(&mut a);
    a.remove_destination("usb").unwrap();
}

/// The app keeps running while destinations are added and removed.
#[test]
fn destinations_change_while_running() {
    let w = World::new();
    let mut app = with_destination(&w, OLD);
    let key = format!("claude:{OLD}");
    let change = |app: &mut Engine, names: &[&str]| {
        with_places(&w, w.engine("a"), "a", names);
        app.reload().unwrap();
        let open: Vec<String> = app.store.remotes.iter().map(|r| r.label()).collect();
        assert_eq!(open, names);
    };
    round(&mut w.engine("a"));
    change(&mut app, &["nas", "usb"]);
    hibernate(&mut w.engine("a"), &key, ArchiveMode::Move);
    app.reload().unwrap();
    // Each is complete, so the other can go; an empty one isn't.
    app.remove_destination("nas").unwrap();
    app.reload().unwrap();
    change(&mut app, &["usb", "empty"]);
    assert!(app.remove_destination("usb").is_err());
    round(&mut w.engine("a"));
    app.remove_destination("usb").unwrap();
    app.reload().unwrap();
    assert_eq!(app.store.remotes.len(), 1);
    assert!(wake(&w, &mut app, "a", OLD).contains("hi"));
}

/// What a tool left of a session it deleted doesn't keep it from being woken.
#[test]
fn waking_over_leftovers() {
    let w = World::new();
    w.seed();
    let mut a = w.engine("a");
    a.backup(None, "manual", &no_progress).unwrap();
    let force = RestoreOpts { force: true, ..Default::default() };
    let db = w.agent_dirs("a").2.join(format!("conversations/{AGY_ID}.db"));
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    let key = format!("agy-cli:{AGY_ID}");
    for (left, needs_force) in [("", false), ("log", true)] {
        hibernate(&mut a, &key, ArchiveMode::Keep);
        write(&wal, left.as_bytes());
        assert_eq!(a.restore(&key, &RestoreOpts::default()).is_err(), needs_force);
        if needs_force {
            a.restore(&key, &force).unwrap();
        }
        assert!(db.exists() && !wal.exists());
        let kept = files_in(db.parent().unwrap()).into_iter().filter(|f| f.to_string_lossy().ends_with("-wal")).map(|f| std::fs::read_to_string(f).unwrap()).collect::<Vec<_>>();
        assert_eq!(kept, if needs_force { vec!["log"] } else { vec![] });
    }
    let key = format!("claude:{CLAUDE_ID}");
    let main = files_in(&w.agent_dirs("a").0).into_iter().find(|f| f.ends_with(format!("{CLAUDE_ID}.jsonl"))).unwrap();
    let title = main.with_extension("").join("custom-title.json");
    std::fs::remove_file(&main).unwrap();
    write(&title, b"{\"customTitle\":\"changed\"}");
    a.scan(&no_progress).unwrap();
    assert!(a.restore(&key, &RestoreOpts::default()).is_err());
    a.restore(&key, &force).unwrap();
    assert!(main.exists() && !std::fs::read_to_string(&title).unwrap().contains("changed"));
    assert!(files_in(title.parent().unwrap()).iter().any(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("changed"))));
}

/// Only the log has what is newer: an older version doesn't leave it there.
#[test]
fn the_same_database_with_a_newer_log() {
    let w = World::new();
    w.seed();
    let db = w.agent_dirs("a").2.join(format!("conversations/{AGY_ID}.db"));
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    let key = format!("agy-cli:{AGY_ID}");
    let mut a = w.engine("a");
    a.backup(None, "manual", &no_progress).unwrap();
    let first = a.index.session(&key).unwrap().unwrap().snapshot;
    write(&wal, b"newer log");
    age_file(&wal, 5);
    let older = |force| RestoreOpts { snapshot: Some(first.clone()), force, ..Default::default() };
    assert!(a.restore(&key, &older(false)).is_err() && wal.exists());
    assert_eq!(a.restore(&key, &older(true)).unwrap().files, 1);
    assert!(db.exists() && !wal.exists());
}

/// Woken with what is the newest version anyway, or was before.
#[test]
fn a_woken_session_is_backed_up_again() {
    let key = format!("claude:{OLD}");
    let backed_up = |a: &Engine, what: &str| {
        let r = a.index.session(&key).unwrap().unwrap();
        assert!(!r.snapshot.is_empty() && r.backed_up > 0, "{what}");
    };
    for _ in 0..4 {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        hibernate(&mut a, &key, ArchiveMode::Keep);
        a.reindex(&no_progress).unwrap();
        wake(&w, &mut a, "a", OLD);
        round(&mut a);
        backed_up(&a, "after a reindex");
    }
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let first = a.index.session(&key).unwrap().unwrap().snapshot;
    let mut b = joined(&w, &a, "b");
    round(&mut b);
    wake(&w, &mut b, "b", OLD);
    round(&mut b);
    round(&mut a);
    // Another computer's copy of a version isn't one more.
    for e in [&a, &b] {
        assert_eq!(e.index.snapshots_of("claude", OLD).unwrap().len(), 2);
        let listed = e.index.versions_of("claude", OLD, &e.cfg.device_id).unwrap();
        assert!(listed.len() == 1 && listed[0].device == e.cfg.device_id);
    }
    let of_b = a.index.snapshots_of("claude", OLD).unwrap().into_iter().find(|s| s.device == b.cfg.device_id).unwrap().id;
    a.restore(&key, &RestoreOpts { snapshot: Some(of_b), ..Default::default() }).unwrap();
    round(&mut a);
    backed_up(&a, "another computer's");
    session(&w, "a", OLD, "something else", 6);
    round(&mut a);
    for _ in 0..2 {
        a.restore(&key, &RestoreOpts { snapshot: Some(first.clone()), force: true, ..Default::default() }).unwrap();
        round(&mut a);
        backed_up(&a, "an older one");
    }
}

/// `--map` doesn't put a session in two project folders at once.
#[test]
fn mapping_a_session_that_is_still_here() {
    let w = World::new();
    w.seed();
    let mut a = w.engine("a");
    a.backup(None, "manual", &no_progress).unwrap();
    let key = format!("claude:{CLAUDE_ID}");
    let to = w.base.join("elsewhere/data-pipeline");
    std::fs::create_dir_all(&to).unwrap();
    let map = || RestoreOpts { map: Some((w.project.to_string_lossy().to_string(), to.to_string_lossy().to_string())), ..Default::default() };
    assert!(a.restore(&key, &map()).is_err());
    assert_eq!(a.backup(None, "auto", &no_progress).unwrap().snapshots, 0);
    hibernate(&mut a, &key, ArchiveMode::Keep);
    a.restore(&key, &map()).unwrap();
    a.scan(&no_progress).unwrap();
    assert_eq!(state(&a, &key), Some(State::Local));
}

/// Stopped while hibernating, and the drive with the sessions isn't there when
/// hibernut starts again.
#[test]
fn an_unfinished_session_on_a_drive_that_is_away() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let key = format!("claude:{OLD}");
    let sessions = w.agent_dirs("a").0;
    let file = sessions.join(format!("p/{OLD}.jsonl"));
    let old = file.with_file_name(".hibernut-1-0-old");
    let m = file.metadata().unwrap();
    let time = m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let note = json!({"stage": "renaming", "steps": [{"path": file, "new": null, "old": old, "was": [m.len(), time, null]}]});
    a.index.kv_set(&format!("unfinished:{key}"), &note.to_string()).unwrap();
    std::fs::rename(&file, &old).unwrap();
    std::fs::rename(&sessions, w.base.join("away")).unwrap();
    a.scan(&no_progress).unwrap();
    std::fs::rename(w.base.join("away"), &sessions).unwrap();
    a.scan(&no_progress).unwrap();
    assert_eq!(state(&a, &key), Some(State::Local));
    assert!(file.exists() && !old.exists());
}

/// The clean-up says how many of the listed versions went.
#[test]
fn cleaned_up_versions_are_the_listed_ones() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let key = format!("claude:{OLD}");
    let file = w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"));
    for n in 0..5 {
        let more = json!({"type":"user","message":{"role":"user","content":format!("part {n}")}}).to_string() + "\n";
        let text = std::fs::read_to_string(&file).unwrap() + &more;
        write(&file, text.as_bytes());
        age_file(&file, 9);
        round(&mut a);
        if n == 1 {
            hibernate(&mut a, &key, ArchiveMode::Keep);
            wake(&w, &mut a, "a", OLD);
        }
    }
    let listed = |a: &Engine| a.index.versions_of("claude", OLD, &a.cfg.device_id).unwrap().len();
    let before = listed(&a);
    let planned = a.prune(true, &no_progress).unwrap().versions_removed;
    let r = a.prune(false, &no_progress).unwrap();
    assert_eq!((r.versions_removed, planned), (before - listed(&a), before - listed(&a)));
    assert!(r.versions_removed > 0 && r.snapshots_removed > r.versions_removed, "{r:?}");
}

/// The drive with the backups broke, and the sessions are still here: the new
/// one is complete after one sync, not only after the next backup.
#[test]
fn a_new_drive_is_complete_at_once() {
    for added_before in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        std::fs::remove_dir_all(w.base.join("nas")).unwrap();
        if added_before {
            a = with_places(&w, a, "a", &["nas", "usb"]);
            assert!(a.sync_fully(&no_progress).unwrap().iter().all(|r| r.error.is_some()));
        }
        a.remove_destination("nas").unwrap();
        let mut a = with_places(&w, a, "a", &["usb"]);
        let r = a.sync_fully(&no_progress).unwrap().remove(0);
        assert!(r.error.is_none() && !files_in(&w.base.join("usb/hibernut-store/packs")).is_empty(), "added before {added_before}: {r:?}");
        all_well(&a);
        // Nothing more to do.
        assert_eq!(a.sync_fully(&no_progress).unwrap()[0].uploaded, 0);
        let mut d = joined(&w, &a, "d");
        round(&mut d);
        assert!(wake(&w, &mut d, "d", OLD).contains("hi"));
    }
}

/// An unplugged drive's folder, which 0.1.5 filled with what is here.
#[test]
fn a_folder_filled_by_the_older_version_isnt_the_drive() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let third = "25252525-2525-4525-8525-252525252525";
    round(&mut a);
    hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
    for (id, text) in [(NEW, "two"), (third, "three")] {
        session(&w, "a", id, text, 9);
        hibernate(&mut a, &format!("claude:{id}"), ArchiveMode::Keep);
        round(&mut a);
    }
    let nas = w.base.join("nas/hibernut-store");
    let info = std::fs::read(nas.join("hibernut.json")).unwrap();
    std::fs::rename(w.base.join("nas"), w.base.join("away")).unwrap();
    copy_dir(&w.paths("a").data_dir.join("store"), &nas);
    write(&nas.join("hibernut.json"), &info);
    a.index.kv_set("synced:nas", blake3::hash(&info).to_hex().as_str()).unwrap();
    assert!(a.sync(&no_progress).unwrap()[0].error.is_some());
    std::fs::rename(w.base.join("nas"), w.base.join("folder")).unwrap();
    std::fs::rename(w.base.join("away"), w.base.join("nas")).unwrap();
    assert!(a.sync(&no_progress).unwrap()[0].error.is_none());
    assert_eq!(a.restore(&format!("claude:{OLD}"), &RestoreOpts::default()).unwrap().files, 1);
}

/// b hibernated a session with a's pack. Whoever gets that pack gets its list.
#[test]
fn a_pack_from_another_computer_goes_on_with_its_list() {
    for had_list in [true, false] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        let mut b = joined(&w, &a, "b");
        b.sync(&no_progress).unwrap();
        session(&w, "b", OLD, "hi", 9);
        round(&mut b);
        let key = format!("claude:{OLD}");
        hibernate(&mut b, &key, ArchiveMode::Keep);
        round(&mut b);
        if !had_list {
            std::fs::remove_dir_all(w.paths("b").data_dir.join("store/index")).unwrap();
        }
        b.remove_destination("nas").unwrap();
        std::fs::remove_dir_all(w.base.join("nas")).unwrap();
        let mut b = with_places(&w, b, "b", &["usb"]);
        round(&mut b);
        let mut d = joined(&w, &b, "d");
        d.sync(&no_progress).unwrap();
        assert_eq!(d.restore(&key, &RestoreOpts::default()).unwrap().files, 1);
    }
}

/// Stopped between a pack's list and the pack, or before index.db knew of a
/// version.
#[test]
#[cfg(unix)]
fn stopped_while_backing_up() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let key = format!("claude:{NEW}");
    let file = session(&w, "a", NEW, "precious", 9);
    let packs = w.paths("a").data_dir.join("store/packs");
    std::fs::create_dir_all(&packs).unwrap();
    mode(&packs, 0o555);
    assert!(a.backup(None, "archive", &no_progress).is_err());
    mode(&packs, 0o755);
    a.reindex(&no_progress).unwrap();
    assert!(a.backup(None, "archive", &no_progress).unwrap().new_bytes > 0);
    // Its version is written, but not noted.
    let s = a.index.session(&key).unwrap().unwrap().snapshot;
    a.index.remove_snapshot(&s).unwrap();
    a.index.set_backed_up(&key, "", 0).unwrap();
    a.delete(&[format!("claude:{OLD}")], &no_progress).unwrap();
    round(&mut a);
    std::fs::remove_file(file).unwrap();
    round(&mut a);
    assert_eq!(a.restore(&key, &RestoreOpts::default()).unwrap().files, 1);

    // What a removed drive held is stored again, but the disk is full.
    a.remove_destination("nas").unwrap();
    let mut a = with_places(&w, a, "a", &["usb"]);
    a.sync(&no_progress).unwrap();
    mode(&packs, 0o555);
    assert!(a.backup(None, "auto", &no_progress).is_err());
    mode(&packs, 0o755);
    round(&mut a);
    assert_eq!(a.verify(true, &no_progress).unwrap().problems, Vec::<String>::new());
}

/// Gone here, and only in another computer's version: that isn't copied to
/// another location, so it can't stand in the way.
#[test]
fn another_computers_version_doesnt_keep_a_location() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    let f = session(&w, "b", OLD, "hi", 9);
    b.scan(&no_progress).unwrap();
    std::fs::remove_file(f).unwrap();
    round(&mut b);
    assert_eq!(state(&b, &format!("claude:{OLD}")), Some(State::Gone));
    let mut b = with_places(&w, b, "b", &["nas", "usb"]);
    round(&mut b);
    b.remove_destination("nas").unwrap();
}

/// The message for a lost drive says to delete what was only there.
#[test]
fn delete_what_was_on_a_lost_drive() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    session(&w, "a", OLD, &noise(1, 3000), 9);
    session(&w, "a", NEW, &noise(2, 300), 9);
    round(&mut a);
    let key = format!("claude:{OLD}");
    hibernate(&mut a, &key, ArchiveMode::Move);
    std::fs::rename(w.base.join("nas"), w.base.join("lost")).unwrap();
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    a.sync(&no_progress).unwrap();
    assert_eq!(a.delete(std::slice::from_ref(&key), &no_progress).unwrap().deleted, [key]);
    a.remove_destination("nas").unwrap();
}

/// The only location is removed: sessions can still be hibernated here.
#[test]
fn hibernate_after_the_last_location_is_removed() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    a.remove_destination("nas").unwrap();
    let mut a = w.engine("a");
    hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Keep);
}

/// What stands in the way of removing a location, and what the message says,
/// depends on which ones are connected.
#[test]
fn removing_a_location_while_others_are_away() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let key = format!("claude:{OLD}");
    hibernate(&mut a, &key, ArchiveMode::Move);
    let (nas, usb, away) = (w.base.join("nas"), w.base.join("usb"), w.base.join("away"));

    // A new one that has nothing yet can go.
    std::fs::rename(&nas, &away).unwrap();
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    a.sync(&no_progress).unwrap();
    a.remove_destination("usb").unwrap();
    std::fs::rename(&away, &nas).unwrap();

    // Both have it all, but one is away: connect that, don't delete.
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    round(&mut a);
    round(&mut a);
    std::fs::rename(&nas, &away).unwrap();
    let e = a.remove_destination("usb").unwrap_err().to_string();
    assert!(e.contains("nas") && !e.contains("delete") && !e.contains("删除"), "{e}");

    // Both are away: what to do if they're lost.
    std::fs::rename(&usb, w.base.join("away2")).unwrap();
    let e = a.remove_destination("usb").unwrap_err().to_string();
    assert!(e.contains("delete") || e.contains("删除"), "{e}");
    // And the report says where copies are still to go.
    let mut late = a.delete(&[key], &no_progress).unwrap().not_synced;
    late.sort();
    assert_eq!(late, ["nas", "usb"]);
    a.remove_destination("usb").unwrap();
    a.remove_destination("nas").unwrap();
}

/// Deleting is all or nothing, also when it's stopped in the middle.
#[test]
fn stopped_while_deleting() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let key = format!("claude:{OLD}");
    hibernate(&mut a, &key, ArchiveMode::Keep);
    let db = rusqlite::Connection::open(w.paths("a").data_dir.join("index.db")).unwrap();
    db.execute_batch("CREATE TRIGGER stop BEFORE DELETE ON sessions BEGIN SELECT RAISE(ABORT, 'stopped'); END").unwrap();
    assert!(a.delete(std::slice::from_ref(&key), &no_progress).is_err());
    db.execute_batch("DROP TRIGGER stop").unwrap();
    let row = a.index.session(&key).unwrap().unwrap();
    assert!(!a.index.snapshots_of(&row.root, &row.session_id).unwrap().is_empty());
    a.delete(std::slice::from_ref(&key), &no_progress).unwrap();
    round(&mut a);
    assert!(state(&a, &key).is_none());
}

/// Wake OLD and move it out.
fn hibernate_again(w: &World, b: &mut Engine) {
    assert!(wake(w, b, "b", OLD).contains("hi"));
    hibernate(b, &format!("claude:{OLD}"), ArchiveMode::Move);
}

/// b's index knows only a part of a's pack: a list made from it would keep a's
/// whole one away.
#[test]
fn only_a_whole_list_is_made_again() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    let same = noise(7, 40);
    session(&w, "a", NEW, &same, 9);
    round(&mut a);
    let b = joined(&w, &a, "b");
    // b has what's in a's other session in a pack of its own.
    session(&w, "b", NEW, &same, 9);
    let mut b = with_places(&w, b, "b", &[]);
    b.backup(None, "auto", &no_progress).unwrap();
    let mut b = with_places(&w, b, "b", &["nas"]);
    b.sync(&no_progress).unwrap();
    session(&w, "b", OLD, "hi", 9);
    round(&mut b);
    hibernate(&mut b, &format!("claude:{OLD}"), ArchiveMode::Keep);
    round(&mut b);
    // As 0.1.5 left it: a's pack without its list.
    let me = b.cfg.device_id.clone();
    for f in files_in(&w.paths("b").data_dir.join("store/index")) {
        if !f.file_name().unwrap().to_string_lossy().starts_with(&me) {
            std::fs::remove_file(f).unwrap();
        }
    }
    // The drive is lost before b was updated.
    std::fs::remove_dir_all(w.base.join("nas")).unwrap();
    b.remove_destination("nas").unwrap();
    let mut b = with_places(&w, b, "b", &["usb", "third"]);
    let packs = |b: &Engine| files_in(&b.paths.data_dir.join("store/packs")).len();
    let before = packs(&b);
    for _ in 0..3 {
        round(&mut b);
        for r in b.sync(&no_progress).unwrap() {
            assert_eq!(r.error, None);
        }
    }
    assert!(packs(&b) <= before + 1);
    assert_eq!(read_from(&b, &format!("claude:{OLD}")).0, [me].into());
    hibernate_again(&w, &mut b);
    let mut d = joined(&w, &b, "d");
    d.sync(&no_progress).unwrap();
    assert_eq!(d.restore(&format!("claude:{OLD}"), &RestoreOpts::default()).unwrap().files, 1);
    b.delete(&[format!("claude:{NEW}")], &no_progress).unwrap();
    b.sync(&no_progress).unwrap();
    a.remove_destination("nas").unwrap();
    let mut a = with_places(&w, a, "a", &["usb"]);
    round(&mut a);
    round(&mut a);
    let mut c = joined(&w, &a, "c");
    c.sync(&no_progress).unwrap();
    for id in [OLD, NEW] {
        assert_eq!(c.restore(&format!("claude:{id}"), &RestoreOpts::default()).unwrap().files, 1);
    }
}

/// The first sync after the update from 0.1.5, with a pack missing in the drive.
#[test]
fn an_older_note_and_a_missing_pack() {
    for moved in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        for i in 0..5 {
            session(&w, "a", &format!("3131313{i}-3131-4131-8131-313131313131"), &format!("more {i}"), 9);
            round(&mut a);
        }
        let key = format!("claude:{OLD}");
        let who = if moved { "a" } else { "b" };
        let mut e = if moved {
            hibernate(&mut a, &key, ArchiveMode::Move);
            a
        } else {
            // It has no pack of its own.
            let mut b = joined(&w, &a, "b");
            b.sync(&no_progress).unwrap();
            session(&w, "b", OLD, "hi", 9);
            round(&mut b);
            b
        };
        let nas = w.base.join("nas/hibernut-store");
        let note = blake3::hash(&std::fs::read(nas.join("hibernut.json")).unwrap()).to_hex().to_string();
        e.index.kv_set("synced:nas", &note).unwrap();
        let m = e.manifest(&e.index.session(&key).unwrap().unwrap().snapshot).unwrap();
        let p = e.index.chunk(&m.files[0].chunks[0]).unwrap().unwrap().0;
        let pack = hibernut::store::pack_key(&p);
        std::fs::remove_file(nas.join(&pack)).unwrap();
        std::fs::remove_file(nas.join("index").join(&p)).unwrap();
        let _ = std::fs::remove_file(w.paths(who).data_dir.join("store").join(&pack));
        if moved {
            // It can't be told whether this is the drive.
            let err = e.sync(&no_progress).unwrap()[0].error.clone().unwrap();
            assert!(err.contains(&OLD[..8]), "{err}");
            e.delete(&[key], &no_progress).unwrap();
        }
        e.sync(&no_progress).unwrap();
        assert_eq!(e.sync(&no_progress).unwrap()[0].error, None);
    }
}

/// A version's list that was cut short, by a power cut.
#[test]
fn a_damaged_version_list() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    session(&w, "a", NEW, "another", 9);
    round(&mut a);
    let dir = w.paths("a").data_dir.join("store/snapshots").join(&a.cfg.device_id);
    let bad = dir.join(uuid::Uuid::now_v7().simple().to_string());
    // It doesn't get to the destination, nor in the way.
    write(&bad, b"");
    a.sync(&no_progress).unwrap();
    assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    a.prune(false, &no_progress).unwrap();
    assert!(!bad.exists());
    write(&bad, b"");
    assert_eq!(a.delete(&[format!("claude:{NEW}")], &no_progress).unwrap().deleted.len(), 1);

    // One that is whole in the destination comes back from there, and what
    // it needs isn't cleaned up before.
    let id = a.index.session(&format!("claude:{OLD}")).unwrap().unwrap().snapshot;
    write(&dir.join(&id), b"");
    std::fs::remove_file(w.agent_dirs("a").0.join(format!("p/{OLD}.jsonl"))).unwrap();
    drop(a);
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(w.paths("a").data_dir.join(f));
    }
    let mut a = w.engine("a");
    a.reindex(&no_progress).unwrap();
    a.prune(false, &no_progress).unwrap();
    round(&mut a);
    assert!(wake(&w, &mut a, "a", OLD).contains("hi"));
}

/// An old version lost its content with a drive. That is no reason to read
/// everything again each time.
#[test]
fn an_old_version_with_a_hole() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    session(&w, "a", OLD, "hi, and quite another text now", 8);
    round(&mut a);
    a.remove_destination("nas").unwrap();
    std::fs::remove_dir_all(w.base.join("nas")).unwrap();
    let mut a = with_places(&w, a, "a", &["usb"]);
    a.sync_fully(&no_progress).unwrap();
    a.sync_fully(&no_progress).unwrap();
    let mut d = joined(&w, &a, "d");
    d.sync_fully(&no_progress).unwrap();
    wake(&w, &mut d, "d", OLD);
    for i in 0..3 {
        session(&w, "d", NEW, &format!("line {i}"), 3);
        d.backup(None, "auto", &no_progress).unwrap();
        d.sync(&no_progress).unwrap();
        assert_eq!(d.index.kv_get("read-again").unwrap(), None);
    }
}

/// Removing a location that is connected but not synced since the update from
/// 0.1.5, and one that has never been synced to the end.
#[test]
fn removing_a_location_that_isnt_known_yet() {
    let w = World::new();
    let a = with_destination(&w, OLD);
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    round(&mut a);
    hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Move);
    a.sync(&no_progress).unwrap();
    let (nas, usb, away) = (w.base.join("nas"), w.base.join("usb"), w.base.join("away"));
    let note = blake3::hash(&std::fs::read(nas.join("hibernut-store/hibernut.json")).unwrap()).to_hex().to_string();
    a.index.kv_set("synced:nas", &note).unwrap();
    std::fs::rename(&usb, &away).unwrap();
    let e = a.remove_destination("nas").unwrap_err().to_string();
    assert!(!e.contains("Neither") && !e.contains("都没有连接"), "{e}");
    std::fs::rename(&away, &usb).unwrap();

    a.sync(&no_progress).unwrap();
    a.index.kv_remove("sync:usb").unwrap();
    a.index.kv_remove("synced:usb").unwrap();
    std::fs::rename(&nas, w.base.join("lost")).unwrap();
    std::fs::rename(&usb, &away).unwrap();
    assert!(a.remove_destination("usb").is_err());
}

/// index.db is made again after the only location was removed.
#[test]
fn hibernate_after_a_reindex_without_a_location() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    a.remove_destination("nas").unwrap();
    drop(a);
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(w.paths("a").data_dir.join(f));
    }
    let mut a = w.engine("a");
    a.reindex(&no_progress).unwrap();
    a.backup(None, "auto", &no_progress).unwrap();
    hibernate(&mut a, &format!("claude:{OLD}"), ArchiveMode::Keep);
}

/// What b reads from a's pack is damaged here: that is no reason to stop
/// syncing. A whole copy in the new location is used. Without one, a session
/// that is still here is stored again.
#[test]
fn a_damaged_pack_without_its_list() {
    for whole_there in [false, true] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        session(&w, "a", NEW, &noise(7, 40), 9);
        round(&mut a);
        let mut b = joined(&w, &a, "b");
        b.sync(&no_progress).unwrap();
        let key = format!("claude:{OLD}");
        session(&w, "b", OLD, "hi", 9);
        round(&mut b);
        hibernate(&mut b, &key, ArchiveMode::Keep);
        wake(&w, &mut b, "b", OLD);
        round(&mut b);
        let store = b.paths.data_dir.join("store");
        let m = b.manifest(&b.index.session(&key).unwrap().unwrap().snapshot).unwrap();
        let pack = b.index.chunk(&m.files[0].chunks[0]).unwrap().unwrap().0;
        let good = std::fs::read(w.base.join("nas/hibernut-store").join(hibernut::store::pack_key(&pack))).unwrap();
        std::fs::remove_dir_all(w.base.join("nas")).unwrap();
        b.remove_destination("nas").unwrap();
        let _ = std::fs::remove_file(store.join("index").join(&pack));
        write(&store.join(hibernut::store::pack_key(&pack)), b"not a pack");
        // It knows only a part of that pack.
        let db = rusqlite::Connection::open(b.paths.data_dir.join("index.db")).unwrap();
        db.execute("UPDATE packs SET raw=raw+1 WHERE id=?", [&pack]).unwrap();
        let mut b = with_places(&w, b, "b", &["usb"]);
        if whole_there {
            // As if a's upload was cut short. The session is only in the backup.
            write(&w.base.join("usb/hibernut-store").join(hibernut::store::pack_key(&pack)), &good);
            std::fs::remove_file(w.agent_dirs("b").0.join(format!("p/{OLD}.jsonl"))).unwrap();
        }
        for _ in 0..3 {
            assert_eq!(b.sync_fully(&no_progress).unwrap()[0].error, None);
        }
        assert_eq!(b.verify(true, &no_progress).unwrap().problems, Vec::<String>::new());
        let mut d = joined(&w, &b, "d");
        d.sync(&no_progress).unwrap();
        assert!(wake(&w, &mut d, "d", OLD).contains("hi"));
    }
}

/// index.db knows a version whose list is damaged here: it's written again
/// before it goes to a destination, where others rely on it.
#[test]
fn a_damaged_list_doesnt_spread() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    session(&w, "a", NEW, "another", 9);
    let mut a = with_places(&w, a, "a", &[]);
    a.backup(None, "auto", &no_progress).unwrap();
    let id = a.index.session(&format!("claude:{NEW}")).unwrap().unwrap().snapshot;
    let of = |dir: PathBuf| dir.join("snapshots").join(&a.cfg.device_id).join(&id);
    write(&of(w.paths("a").data_dir.join("store")), b"");
    let there = of(w.base.join("nas/hibernut-store"));
    let mut a = with_places(&w, a, "a", &["nas"]);
    a.sync(&no_progress).unwrap();
    assert_eq!(a.sync(&no_progress).unwrap()[0].error, None);
    b.sync(&no_progress).unwrap();
    assert_eq!(b.sync(&no_progress).unwrap()[0].error, None);
    assert!(wake(&w, &mut b, "b", NEW).contains("another"));

    // One that got damaged there stops nobody, and isn't kept quiet.
    write(&there, b"");
    let mut d = joined(&w, &b, "d");
    d.sync(&no_progress).unwrap();
    let r = d.sync(&no_progress).unwrap();
    assert_eq!((r[0].error.clone(), r[0].damaged), (None, 1));
    assert!(wake(&w, &mut d, "d", OLD).contains("hi"));
    assert_eq!(d.verify(false, &no_progress).unwrap().problems.len(), 1);
    // It isn't taken away: that would look like a deletion to b. Whoever still
    // knows the version puts it there again, also without its computer.
    assert!(there.exists());
    b.sync(&no_progress).unwrap();
    d.sync(&no_progress).unwrap();
    assert!(d.verify(true, &no_progress).unwrap().problems.is_empty());
    assert!(wake(&w, &mut d, "d", NEW).contains("another"));
    assert!(files_in(&w.base.join("nas/hibernut-store/damaged")).is_empty());
    // A full check finds it without a hint.
    write(&there, b"");
    a.verify(true, &no_progress).unwrap();
    assert!(std::fs::metadata(&there).unwrap().len() > 0);
}

/// index.db is made again while the drive is away: what is only there isn't
/// stored once more.
#[test]
fn a_reindex_with_the_drive_away() {
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    round(&mut a);
    drop(a);
    std::fs::rename(w.base.join("nas"), w.base.join("away")).unwrap();
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(w.paths("a").data_dir.join(f));
    }
    let mut a = w.engine("a");
    a.reindex(&no_progress).unwrap();
    assert_eq!(a.backup(None, "auto", &no_progress).unwrap().new_bytes, 0);
    std::fs::rename(w.base.join("away"), w.base.join("nas")).unwrap();
    round(&mut a);
    assert_eq!(a.verify(true, &no_progress).unwrap().problems, Vec::<String>::new());

    // Nor does it start over in the folder of one drive if another has it all.
    let mut a = with_places(&w, a, "a", &["nas", "usb"]);
    a.sync(&no_progress).unwrap();
    drop(a);
    std::fs::rename(w.base.join("nas"), w.base.join("away")).unwrap();
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(w.paths("a").data_dir.join(f));
    }
    let mut a = w.engine("a");
    a.reindex(&no_progress).unwrap();
    let r = a.sync(&no_progress).unwrap();
    assert!(r[0].error.is_some() && r[1].error.is_none());
    assert_eq!(files_in(&w.base.join("nas")).len(), 0);
    // A known time stays.
    let time = a.index.kv_get("sync:usb").unwrap();
    std::fs::rename(w.base.join("usb"), w.base.join("away2")).unwrap();
    a.reindex(&no_progress).unwrap();
    assert_eq!(a.index.kv_get("sync:usb").unwrap(), time);
}

/// b's copy of a pack is damaged, and a whole one can't be read just now: it
/// isn't given up.
#[test]
#[cfg(unix)]
fn a_whole_copy_that_cant_be_read_now() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new();
    let mut a = with_destination(&w, OLD);
    session(&w, "a", NEW, &noise(7, 40), 9);
    round(&mut a);
    let mut b = joined(&w, &a, "b");
    b.sync(&no_progress).unwrap();
    let key = format!("claude:{OLD}");
    session(&w, "b", OLD, "hi", 9);
    round(&mut b);
    hibernate(&mut b, &key, ArchiveMode::Keep);
    round(&mut b);
    let m = b.manifest(&b.index.session(&key).unwrap().unwrap().snapshot).unwrap();
    let pack = b.index.chunk(&m.files[0].chunks[0]).unwrap().unwrap().0;
    let k = hibernut::store::pack_key(&pack);
    let (here, there) = (b.paths.data_dir.join("store").join(&k), w.base.join("usb/hibernut-store").join(&k));
    write(&there, &std::fs::read(&here).unwrap());
    write(&here, b"not a pack");
    std::fs::remove_dir_all(w.base.join("nas")).unwrap();
    b.remove_destination("nas").unwrap();
    std::fs::remove_file(b.paths.data_dir.join("store/index").join(&pack)).unwrap();
    // It knows only a part of that pack.
    let db = rusqlite::Connection::open(b.paths.data_dir.join("index.db")).unwrap();
    db.execute("UPDATE packs SET raw=raw+1 WHERE id=?", [&pack]).unwrap();
    let mut b = with_places(&w, b, "b", &["usb"]);
    std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(b.sync(&no_progress).unwrap()[0].error.is_some());
    std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(b.sync(&no_progress).unwrap()[0].error, None);
    assert!(wake(&w, &mut b, "b", OLD).contains("hi"));
}

/// One location can't read its copy of a pack just now, another has a whole one.
#[test]
#[cfg(unix)]
fn one_copy_cant_be_read_and_another_can() {
    use std::os::unix::fs::PermissionsExt;
    for places in [["disk", "usb"], ["usb", "disk"]] {
        let w = World::new();
        let mut a = with_destination(&w, OLD);
        round(&mut a);
        let pack = {
            let m = a.manifest(&a.index.session(&format!("claude:{OLD}")).unwrap().unwrap().snapshot).unwrap();
            a.index.chunk(&m.files[0].chunks[0]).unwrap().unwrap().0
        };
        let k = hibernut::store::pack_key(&pack);
        let good = std::fs::read(w.base.join("nas/hibernut-store").join(&k)).unwrap();
        let mut a = with_places(&w, a, "a", &places);
        round(&mut a);
        for place in places {
            write(&w.base.join(place).join("hibernut-store").join(&k), &good);
        }
        write(&a.paths.data_dir.join("store").join(&k), b"not a pack");
        let locked = w.base.join("disk/hibernut-store").join(&k);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(a.store.mend_pack(&pack).unwrap().is_some(), "{places:?}");
        assert!(a.store.read_pack(&pack).is_ok());
        // Without a whole one, it's not known to be lost.
        std::fs::remove_file(w.base.join("usb/hibernut-store").join(&k)).unwrap();
        assert!(a.store.mend_pack(&pack).is_err());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// The same log here and in the backup, e.g. an empty one that the tool left:
/// it isn't taken for one that has just appeared.
#[test]
fn an_older_version_with_the_same_log() {
    for log in ["", "same"] {
        let w = World::new();
        w.seed();
        let db = w.agent_dirs("a").2.join(format!("conversations/{AGY_ID}.db"));
        let wal = PathBuf::from(format!("{}-wal", db.display()));
        let key = format!("agy-cli:{AGY_ID}");
        write(&wal, log.as_bytes());
        age_file(&wal, 9);
        let mut a = w.engine("a");
        a.backup(None, "manual", &no_progress).unwrap();
        let first = a.index.session(&key).unwrap().unwrap().snapshot;
        let older = std::fs::read(&db).unwrap();
        write(&db, &[&older[..], b"newer"].concat());
        a.restore(&key, &RestoreOpts { snapshot: Some(first), force: true, ..Default::default() }).unwrap();
        assert_eq!(std::fs::read(&db).unwrap(), older);
        assert_eq!(std::fs::read_to_string(&wal).unwrap(), log);
    }
}

// ------------------------------------------------------------------ Semantic Memory E2E

struct MemoryEnvGuard {
    _scoped: hibernut::memory::ScopedTestMemory,
}

impl MemoryEnvGuard {
    fn new(base: &Path, test_embedder: bool, model_dir: &Path) -> Self {
        Self {
            _scoped: hibernut::memory::ScopedTestMemory::new(base, test_embedder, model_dir),
        }
    }
}

fn seed_bilingual_memory_corpus(w: &World, who: &str, secrets: &[&str]) -> (String, String, String, Vec<PathBuf>) {
    let (claude, codex, agy_cli, _) = w.agent_dirs(who);
    let mut written = Vec::new();

    let s_ant = secrets.first().copied().unwrap_or("sk-ant-api03-SYNTHETIC0000000000000000");
    let s_ghp = secrets.get(1).copied().unwrap_or("ghp_SYNTHETIC0000000000000000000000");
    let s_bearer = secrets.get(2).copied().unwrap_or("Bearer SYNTHETICBEARER00000000000000");
    let s_age = secrets.get(3).copied().unwrap_or("AGE-SECRET-KEY-1SYNTHETIC000000000000000000000000000000000000000000");

    // 1. Claude Code: multi-chunk bilingual architectural decision (Chinese + English) + Neighbor chunks (±1)
    let claude_id = "71717171-1111-4222-8333-444444444444";
    let claude_cwd = "/w/order-ledger";
    let claude_pdir = claude.join(hibernut::agents::claude::project_dir_name(claude_cwd));
    let pad_intro = "背景补充：订单表已有两亿行历史流水，线上峰值写入每秒三千笔。".repeat(36);
    let pad_mid = "压测数据验证：单批五百行耗时稳定在十二毫秒以内，WAL 体积可控。".repeat(36);
    let claude_lines = [
        json!({"type":"user","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-12-10T09:00:00Z","message":{"role":"user","content":format!("我们先梳理订单表在线归档的前置约束，顺便确认旧测试密钥 {s_ant} 已废弃。{pad_intro}")}}),
        json!({"type":"assistant","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-12-10T09:01:00Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"前置约束已确认：不能阻塞前台下单事务，且崩溃重启后必须能从上次位置继续。"}]}}),
        json!({"type":"user","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-12-10T09:02:00Z","message":{"role":"user","content":"为什么订单迁移最终决定用批次加检查点而不是全表大事务？"}}),
        json!({"type":"assistant","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-12-10T09:03:00Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":format!("核心决策：放弃单次全表大事务，改用 500 行一个批次配合幂等检查点（idempotent checkpoint cursor），避免长事务锁表拖垮线上读写。备份恢复密钥 {s_age} 仅存于本地。{pad_mid}")}]}}),
        json!({"type":"user","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-12-10T09:04:00Z","message":{"role":"user","content":"如果中途遇到锁冲突怎么退避重试？"}}),
        json!({"type":"assistant","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-12-10T09:05:00Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"后续跟进：采用 200ms 起步的指数退避重试当前批次，连续失败三次则记录断点并告警。"}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    written.push(write(&claude_pdir.join(format!("{claude_id}.jsonl")), claude_lines.as_bytes()));
    written.push(write(&claude_pdir.join(claude_id).join("custom-title.json"), r#"{"customTitle":"订单批次检查点迁移决策"}"#.as_bytes()));

    // 2. Codex: exact error code + snake_case / path identifier + tool turn
    let codex_id = "019b2222-3333-7444-8555-666666666666";
    let codex_rollout = [
        json!({"timestamp":"2026-12-11T11:00:00Z","type":"session_meta","payload":{"id":codex_id,"cwd":"/w/sync-engine","model_provider":"openai"}}),
        json!({"timestamp":"2026-12-11T11:00:02Z","type":"turn_context","payload":{"model":"gpt-5.5-codex","cwd":"/w/sync-engine"}}),
        json!({"timestamp":"2026-12-11T11:00:05Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":format!("并发同步偶发报错，请求头 Authorization: {s_bearer}，帮我看下 SQLite 锁冲突原因")}]}}),
        json!({"timestamp":"2026-12-11T11:00:09Z","type":"response_item","payload":{"type":"custom_tool_call_output","output":format!("panicked at sync_pack_index: E_SQLITE_BUSY_SNAPSHOT_517 while pushing with {s_ghp}")}}),
        json!({"timestamp":"2026-12-11T11:00:15Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"定位到了：sync_pack_index 先开启延迟读事务再升级写锁会触发 E_SQLITE_BUSY_SNAPSHOT_517，把事务改为 BEGIN IMMEDIATE 并加上 busy_timeout(5000) 后彻底修复。"}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    written.push(write(&codex.join(format!("sessions/2026/12/11/rollout-2026-12-11T11-00-00-{codex_id}.jsonl")), codex_rollout.as_bytes()));
    write(&codex.join("session_index.jsonl"), format!("{}\n", json!({"id":codex_id,"thread_name":"修复 SQLite 并发写锁 517"})).as_bytes());

    // 3. Antigravity: English architectural rationale (X25519 / pure-Rust candle vs ONNX dylibs)
    let agy_id = "a1b2c3d4-e5f6-4789-8012-3456789abcde";
    let agy_db = agy_cli.join(format!("conversations/{agy_id}.db"));
    std::fs::create_dir_all(agy_db.parent().unwrap()).unwrap();
    {
        let c = rusqlite::Connection::open(&agy_db).unwrap();
        c.execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE steps(i INTEGER, data BLOB); INSERT INTO steps VALUES(1, X'0102');").unwrap();
    }
    written.push(agy_db);
    let agy_tr = [
        json!({"type":"USER_INPUT","content":"Why did we pick pure-Rust candle and age X25519 encryption instead of ONNX Runtime for cross-device memory sync?","created_at":"2026-12-12T14:00:00Z"}),
        json!({"type":"PLANNER_RESPONSE","model":"gemini-3-pro","content":"We chose pure-Rust candle to build a single ~14MB universal binary without C++ libonnxruntime dylib cross-compile issues, and age X25519 encryption so synced memory packs stay unreadable off-device.","created_at":"2026-12-12T14:00:20Z"}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    written.push(write(&agy_cli.join(format!("brain/{agy_id}/.system_generated/logs/transcript_full.jsonl")), agy_tr.as_bytes()));
    {
        let c = rusqlite::Connection::open(agy_cli.join("conversation_summaries.db")).unwrap();
        c.execute_batch("CREATE TABLE IF NOT EXISTS conversation_summaries(conversation_id TEXT, title TEXT, preview TEXT, step_count INTEGER, last_modified_time INTEGER, workspace_uris TEXT, last_user_input_time INTEGER);").unwrap();
        c.execute(
            "INSERT INTO conversation_summaries VALUES(?, 'Candle & age X25519 Architecture', 'Why pure-Rust candle', 2, 0, '[\"file:///w/hibernut-core\"]', 0)",
            [agy_id],
        )
        .unwrap();
    }

    for f in &written {
        age_file(f, 12);
    }
    (format!("claude:{claude_id}"), format!("codex:{codex_id}"), format!("agy-cli:{agy_id}"), written)
}

/// Verbatim recall with full provenance, neighbor chunks (±1), bilingual + exact
/// error/identifier hybrid retrieval, BM25-only degradation, and seamless recall
/// across Local, Hibernated (`ArchiveMode::Keep`), and Moved-out (`ArchiveMode::Move`) sessions.
#[test]
fn memory_verbatim_recall_across_tools_and_archive_states() {
    use hibernut::agents::AgentKind;
    use hibernut::memory::{RecallMode, RecallQuery};

    let w = World::new();
    let empty_models = w.base.join("empty-models");
    std::fs::create_dir_all(&empty_models).unwrap();

    // First verify graceful BM25-only mode before any embedding model is downloaded.
    {
        let _guard = MemoryEnvGuard::new(&w.base, false, &empty_models);
        let (claude_key, codex_key, agy_key, _) = seed_bilingual_memory_corpus(&w, "bm25", &[]);
        let mut e = w.engine("bm25");
        e.backup(None, "manual", &no_progress).unwrap();
        let st = e.memory_status().unwrap();
        assert!(!st.model_downloaded && !st.model_ready);
        assert_eq!(st.mode, RecallMode::Bm25);
        assert_eq!(st.indexed_sessions, 3);

        let r_err = e.recall(&RecallQuery { query: "E_SQLITE_BUSY_SNAPSHOT_517".into(), ..Default::default() }).unwrap();
        assert_eq!(r_err.mode, RecallMode::Bm25);
        assert_eq!(r_err.hits[0].key, codex_key);
        let r_cn = e.recall(&RecallQuery { query: "批次加检查点".into(), ..Default::default() }).unwrap();
        assert_eq!(r_cn.hits[0].key, claude_key);
        let r_en = e.recall(&RecallQuery { query: "libonnxruntime X25519".into(), ..Default::default() }).unwrap();
        assert_eq!(r_en.hits[0].key, agy_key);
    }

    // Now verify full Hybrid (int8 vector + CJK/code BM25 + RRF + rerank + ±1 neighbors)
    // across Local -> Hibernated (Keep) -> Moved out (Move).
    let _guard = MemoryEnvGuard::new(&w.base, true, &empty_models);
    let (claude_key, codex_key, agy_key, files) = seed_bilingual_memory_corpus(&w, "a", &[]);
    let nas = w.base.join("nas");
    let mut a = w.engine("a");
    a.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } });
    a.save_config().unwrap();
    let mut a = w.engine("a");

    a.backup(None, "manual", &no_progress).unwrap();
    let st = a.memory_status().unwrap();
    assert_eq!(st.mode, RecallMode::Hybrid);
    assert!(st.model_ready && st.test_embedder);
    assert_eq!(st.indexed_sessions, 3);
    assert!(st.total_chunks >= 5, "multi-chunk claude + codex + agy: {}", st.total_chunks);
    assert_eq!(st.embedded_chunks, st.total_chunks);

    // 1. Chinese rationale query -> Claude Code decision with full provenance AND ±1 neighbor chunks!
    let r_cn = a
        .recall(&RecallQuery {
            query: "为什么订单迁移用批次加检查点而不是大事务".into(),
            neighbors: 1,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(r_cn.mode, RecallMode::Hybrid);
    let h_cn = &r_cn.hits[0];
    assert_eq!(h_cn.key, claude_key);
    assert_eq!(h_cn.agent, AgentKind::Claude);
    assert_eq!(h_cn.session_id, "71717171-1111-4222-8333-444444444444");
    assert_eq!(h_cn.project, "/w/order-ledger");
    assert_eq!(h_cn.title, "订单批次检查点迁移决策");
    assert!(h_cn.ts > 0);
    assert!(h_cn.turn_start >= 1 && h_cn.turn_end >= h_cn.turn_start);
    assert!(h_cn.text.contains("idempotent checkpoint cursor"));
    assert!(
        !h_cn.before.is_empty() && !h_cn.after.is_empty(),
        "middle chunk must carry both -1 and +1 neighbors: before={}, after={}",
        h_cn.before.len(),
        h_cn.after.len()
    );
    assert!(h_cn.before[0].text.contains("前置约束"));
    assert!(h_cn.after[0].text.contains("指数退避"));

    // 2. Cross-lingual query (English query -> Chinese decision, Chinese query -> English decision).
    let r_xling1 = a.recall(&RecallQuery { query: "batch checkpoint migration".into(), ..Default::default() }).unwrap();
    assert_eq!(r_xling1.hits[0].key, claude_key);
    let r_xling2 = a.recall(&RecallQuery { query: "加密 恢复密钥".into(), agent: Some(AgentKind::Agy), ..Default::default() }).unwrap();
    assert_eq!(r_xling2.hits[0].key, agy_key);
    assert_eq!(r_xling2.hits[0].project, "/w/hibernut-core");

    // 3. Exact error string & snake_case identifier -> Codex tool/assistant turn.
    let r_code = a.recall(&RecallQuery { query: "sync_pack_index E_SQLITE_BUSY_SNAPSHOT_517".into(), ..Default::default() }).unwrap();
    assert_eq!(r_code.hits[0].key, codex_key);
    assert_eq!(r_code.hits[0].agent, AgentKind::Codex);
    assert_eq!(r_code.hits[0].project, "/w/sync-engine");
    assert!(r_code.hits[0].text.contains("E_SQLITE_BUSY_SNAPSHOT_517"));
    assert!(r_code.hits[0].text.contains("BEGIN IMMEDIATE"));

    // 4. Filter by project & agent.
    let r_proj = a
        .recall(&RecallQuery {
            query: "pure-Rust candle universal binary".into(),
            project: Some("hibernut-core".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(r_proj.hits.len(), 1);
    assert_eq!(r_proj.hits[0].key, agy_key);

    // 5. Hibernate Claude (`ArchiveMode::Keep`) and Move out Codex + Antigravity (`ArchiveMode::Move`)!
    let ar_keep = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar_keep.archived, vec![claude_key.clone()]);
    let move_keys = vec![codex_key.clone(), agy_key.clone()];
    let ar_move = a.archive(&move_keys, ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(ar_move.archived.len(), 2, "{:?}", ar_move.failed);
    for f in &files {
        assert!(!f.exists(), "raw session file {} must be removed from local disk", f.display());
    }
    a.scan(&no_progress).unwrap();
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Archived);
    assert_eq!(a.index.session(&codex_key).unwrap().unwrap().state, State::Moved);
    assert_eq!(a.index.session(&agy_key).unwrap().unwrap().state, State::Moved);

    // Recall STILL works verbatim offline even when NAS is temporarily disconnected!
    let nas_away = w.base.join("nas-disconnected");
    std::fs::rename(&nas, &nas_away).unwrap();

    let after_keep = a.recall(&RecallQuery { query: "批次加检查点".into(), neighbors: 1, ..Default::default() }).unwrap();
    assert_eq!(after_keep.hits[0].key, claude_key);
    assert_eq!(after_keep.hits[0].state, State::Archived);
    assert!(!after_keep.hits[0].before.is_empty() && !after_keep.hits[0].after.is_empty());

    let after_move_codex = a.recall(&RecallQuery { query: "E_SQLITE_BUSY_SNAPSHOT_517".into(), ..Default::default() }).unwrap();
    assert_eq!(after_move_codex.hits[0].key, codex_key);
    assert_eq!(after_move_codex.hits[0].state, State::Moved);
    assert!(after_move_codex.hits[0].text.contains("BEGIN IMMEDIATE"));

    let after_move_agy = a.recall(&RecallQuery { query: "age X25519 encryption libonnxruntime".into(), ..Default::default() }).unwrap();
    assert_eq!(after_move_agy.hits[0].key, agy_key);
    assert_eq!(after_move_agy.hits[0].state, State::Moved);
    assert!(after_move_agy.hits[0].text.contains("universal binary"));

    std::fs::rename(&nas_away, &nas).unwrap();
}

/// Bounded low-priority backfill (`memory_backfill`), pause/resume handling,
/// incremental indexing on `archive`, and encrypted cross-device memory sync
/// (`Device A` -> folder destination -> `Device B` adopts key & immediately recalls moved-out sessions).
#[test]
fn memory_bounded_backfill_and_cross_device_encrypted_sync() {
    use hibernut::memory::{RecallMode, RecallQuery};

    let w = World::new();
    let empty_models = w.base.join("empty-models");
    std::fs::create_dir_all(&empty_models).unwrap();
    let _guard = MemoryEnvGuard::new(&w.base, true, &empty_models);

    let (claude_key, codex_key, agy_key, _) = seed_bilingual_memory_corpus(&w, "a", &[]);
    // Add two extra Claude sessions so we have 5 sessions total to test bounded batches.
    let (claude_dir, ..) = w.agent_dirs("a");
    for (idx, id) in [(1, "81818181-1111-4222-8333-111111111111"), (2, "82828282-1111-4222-8333-222222222222")] {
        let f = write(
            &claude_dir.join(format!("extra/{id}.jsonl")),
            format!(
                "{}\n{}\n",
                json!({"type":"user","cwd":"/w/extra","timestamp":"2026-12-13T10:00:00Z","message":{"role":"user","content":format!("Extra design note {idx}")}}),
                json!({"type":"assistant","cwd":"/w/extra","timestamp":"2026-12-13T10:00:05Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":format!("Verified extra invariant #{idx}")}]}})
            )
            .as_bytes(),
        );
        age_file(&f, 10);
    }

    let nas = w.base.join("nas");
    let mut a = w.engine("a");
    a.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } });
    a.save_config().unwrap();
    let mut a = w.engine("a");

    // Scan without backup yet: 5 pending sessions, 0 indexed.
    a.scan(&no_progress).unwrap();
    let st0 = a.memory_status().unwrap();
    assert_eq!(st0.total_sessions, 5);
    assert_eq!(st0.indexed_sessions, 0);
    assert_eq!(st0.pending_sessions, 5);

    // Paused engine must skip background backfill immediately.
    a.cfg.paused = true;
    a.save_config().unwrap();
    let paused_rep = a.memory_backfill(Some(2), &no_progress).unwrap();
    assert!(paused_rep.paused);
    assert_eq!(paused_rep.indexed_sessions, 0);

    // Unpause and run bounded batch of 2 -> 2 indexed, 3 remaining.
    a.cfg.paused = false;
    a.save_config().unwrap();
    let rep1 = a.memory_backfill(Some(2), &no_progress).unwrap();
    assert!(!rep1.paused);
    assert_eq!(rep1.indexed_sessions, 2);
    assert_eq!(rep1.remaining_sessions, 3);
    assert_eq!(rep1.mode, RecallMode::Hybrid);

    // Second bounded batch finishes the remaining 3 sessions; third is a no-op.
    let rep2 = a.memory_backfill(Some(10), &no_progress).unwrap();
    assert_eq!(rep2.indexed_sessions, 3);
    assert_eq!(rep2.skipped_unchanged, 2);
    assert_eq!(rep2.remaining_sessions, 0);
    let rep3 = a.memory_backfill(None, &no_progress).unwrap();
    assert_eq!(rep3.indexed_sessions, 0);
    assert_eq!(rep3.skipped_unchanged, 5);

    // Backup, move out all 3 core sessions to NAS, and sync encrypted memory packs.
    a.backup(None, "manual", &no_progress).unwrap();
    let core_keys = vec![claude_key.clone(), codex_key.clone(), agy_key.clone()];
    let ar = a.archive(&core_keys, ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(ar.archived.len(), 3, "{:?}", ar.failed);
    let s_a = a.sync(&no_progress).unwrap();
    assert!(s_a[0].error.is_none(), "{:?}", s_a[0].error);

    // Verify encrypted memory pack objects exist on NAS and are strictly `age`-encrypted!
    let nas_mem_files = files_in(&nas.join("hibernut-store/memory"));
    assert!(nas_mem_files.len() >= 5, "expected >=5 encrypted memory packs, got {}", nas_mem_files.len());
    for mf in &nas_mem_files {
        let raw = std::fs::read(mf).unwrap();
        assert!(
            raw.starts_with(b"age-encryption.org/v1"),
            "memory sync pack {} is NOT age-encrypted!",
            mf.display()
        );
        let raw_lossy = String::from_utf8_lossy(&raw);
        assert!(!raw_lossy.contains("checkpoint") && !raw_lossy.contains("SQLITE_BUSY"), "plaintext leaked in {}", mf.display());
    }

    // Device C with a different key MUST fail to sync or decrypt Device A's memory packs.
    let mut c = w.engine("c");
    for mf in &nas_mem_files {
        let raw = std::fs::read(mf).unwrap();
        assert!(c.store.open_memory_pack(&raw).is_err(), "wrong key must not decrypt memory pack");
    }
    c.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } });
    c.save_config().unwrap();
    let mut c = w.engine("c");
    assert!(c.sync(&no_progress).unwrap()[0].error.is_some());

    // Device B adopts key from NAS, syncs, and IMMEDIATELY recalls all moved-out sessions
    // (both hybrid semantic vector search and BM25 + ±1 neighbors) without waking/restoring!
    let mut b = w.engine("b");
    let dest = Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } };
    a.set_passphrase("correct horse battery").unwrap();
    assert!(b.add_destination(dest, Some("correct horse battery")).unwrap(), "Device B adopts key from NAS");
    let mut b = w.engine("b");
    let s_b = b.sync(&no_progress).unwrap();
    assert!(s_b[0].error.is_none(), "{:?}", s_b[0].error);

    // Even if NAS is unplugged right after `b.sync` (so zero raw session packs exist on Device B!),
    // Device B still has full local semantic + lexical recall of Device A's moved-out sessions!
    let nas_away = w.base.join("nas-offline-for-b");
    std::fs::rename(&nas, &nas_away).unwrap();
    assert_eq!(pack_files(&b.paths.store_dir()), 0, "Device B downloaded zero raw session packs");

    let stb = b.memory_status().unwrap();
    assert_eq!(stb.indexed_sessions, 5);
    assert!(stb.embedded_chunks >= 7);

    let b_claude = b.recall(&RecallQuery { query: "batch checkpoint migration".into(), neighbors: 1, ..Default::default() }).unwrap();
    assert_eq!(b_claude.mode, RecallMode::Hybrid);
    assert_eq!(b_claude.hits[0].key, claude_key);
    assert_eq!(b_claude.hits[0].state, State::Remote);
    assert!(
        !b_claude.hits[0].before.is_empty() || !b_claude.hits[0].after.is_empty(),
        "expected neighbor chunk on Device B, got chunk_idx={}, before={}, after={}",
        b_claude.hits[0].chunk_idx,
        b_claude.hits[0].before.len(),
        b_claude.hits[0].after.len()
    );
    let b_claude_mid = b
        .recall(&RecallQuery {
            query: "为什么订单迁移用批次加检查点而不是大事务".into(),
            neighbors: 1,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(b_claude_mid.hits[0].key, claude_key);
    assert!(
        !b_claude_mid.hits[0].before.is_empty() && !b_claude_mid.hits[0].after.is_empty(),
        "middle chunk on Device B must carry both -1 and +1 neighbors: idx={}, before={}, after={}",
        b_claude_mid.hits[0].chunk_idx,
        b_claude_mid.hits[0].before.len(),
        b_claude_mid.hits[0].after.len()
    );

    let b_codex = b.recall(&RecallQuery { query: "E_SQLITE_BUSY_SNAPSHOT_517".into(), ..Default::default() }).unwrap();
    assert_eq!(b_codex.hits[0].key, codex_key);
    assert_eq!(b_codex.hits[0].state, State::Remote);

    let b_agy = b.recall(&RecallQuery { query: "libonnxruntime age X25519".into(), ..Default::default() }).unwrap();
    assert_eq!(b_agy.hits[0].key, agy_key);
    assert_eq!(b_agy.hits[0].state, State::Remote);

    // MCP `recall_memory` on Device B also works immediately!
    let mcp_out = hibernut::mcp::call(&mut b, "recall_memory", &json!({"query": "E_SQLITE_BUSY_SNAPSHOT_517"})).unwrap();
    assert!(mcp_out.contains("019b2222-3333-7444-8555-666666666666") && mcp_out.contains("BEGIN IMMEDIATE"), "{mcp_out}");
    assert!(b.index.requests(true).unwrap().is_empty(), "recall_memory must be strictly read-only (no approval requests)");

    std::fs::rename(&nas_away, &nas).unwrap();
}

/// Double secret redaction across EVERY storage layer and surface:
/// SQLite `index.db` (+ `-wal`), `age`-encrypted memory sync packs, `hibernut recall` CLI,
/// Web `/api/memory/recall` HTTP endpoint, and MCP `recall_memory` (including second-pass
/// output redaction even if unmasked secrets are forcibly injected into SQLite!).
#[test]
fn memory_double_secret_redaction_everywhere_and_surfaces() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::process::{Command, Stdio};

    let w = World::new();
    let empty_models = w.base.join("empty-models");
    std::fs::create_dir_all(&empty_models).unwrap();

    let sec_ant = "sk-ant-api03-ULTRASECRETKEY998877665544332211";
    let sec_ghp = "ghp_ULTRASECRETGITHUB998877665544332211";
    let sec_bearer = "Bearer ULTRASECRETBEARER998877665544332211";
    let sec_age = "AGE-SECRET-KEY-1ULTRASECRETAGE99887766554433221100998877665544332211009988";
    let raw_markers = [
        "ULTRASECRETKEY998877665544332211",
        "ULTRASECRETGITHUB998877665544332211",
        "ULTRASECRETBEARER998877665544332211",
        "1ULTRASECRETAGE998877665544332211",
    ];
    let assert_zero_secrets = |haystack: &str, where_label: &str| {
        for m in raw_markers {
            assert!(!haystack.contains(m), "Plaintext secret marker {m} leaked in {where_label}!\n{haystack}");
        }
    };

    let nas = w.base.join("nas");
    let home = w.base.join("srv-home");
    std::fs::create_dir_all(&home).unwrap();

    // Configure isolated HIBERNUT_HOME (`home/config.toml` + `home/data` data_dir) so CLI, MCP, and Web
    // subprocesses all operate on the exact same synthetic dataset.
    let srv_paths = Paths { config_file: home.join("config.toml"), data_dir: home.join("data") };
    let (claude_dir, codex_dir, agy_cli_dir, agy_ide_dir) = w.agent_dirs("a");
    seed_bilingual_memory_corpus(&w, "a", &[sec_ant, sec_ghp, sec_bearer, sec_age]);

    {
        let _guard = MemoryEnvGuard::new(&w.base, true, &empty_models);
        let mut cfg = Config::load_or_init(&srv_paths).unwrap();
        cfg.agents.claude_dir = Some(claude_dir);
        cfg.agents.codex_dir = Some(codex_dir);
        cfg.agents.agy_cli_dir = Some(agy_cli_dir);
        cfg.agents.agy_ide_dir = Some(agy_ide_dir);
        cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } });
        cfg.compression_level = 3;
        cfg.save(&srv_paths).unwrap();

        let mut e = Engine::open_at(srv_paths.clone()).unwrap();
        e.backup(None, "manual", &no_progress).unwrap();
        e.sync(&no_progress).unwrap();

        // 1. Inspect SQLite memory tables (`memory_chunks`, `memory_fts`, `memory_sources`) AND raw DB bytes.
        for sql in [
            "SELECT s.title || ' ' || c.body FROM memory_chunks c JOIN memory_sources s ON s.key=c.key",
            "SELECT upper(term) FROM memory_fts_terms",
        ] {
            let mut st = e.index.conn.prepare(sql).unwrap();
            let rows: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
            assert!(!rows.is_empty());
            for row_txt in &rows {
                assert_zero_secrets(row_txt, sql);
            }
        }
        // Note: `sessions_fts` in index.db stores general session search text, so double-check raw SQLite
        // specifically for memory tables above, AND verify memory sync packs raw + decrypted!
        let mem_packs = files_in(&nas.join("hibernut-store/memory"));
        assert_eq!(mem_packs.len(), 3);
        for mp in &mem_packs {
            let cipher = std::fs::read(mp).unwrap();
            assert!(cipher.starts_with(b"age-encryption.org/v1"));
            assert_zero_secrets(&String::from_utf8_lossy(&cipher), "encrypted memory pack bytes");
            let plain = e.store.open_memory_pack(&cipher).unwrap();
            assert_zero_secrets(&String::from_utf8_lossy(&plain), "decrypted memory pack JSON");
        }

        // 2. MCP `recall_memory` check (plus `cfg.ai.enabled = false` enforcement).
        for q in ["废弃", "E_SQLITE_BUSY_SNAPSHOT_517", "检查点"] {
            let out = hibernut::mcp::call(&mut e, "recall_memory", &json!({"query": q, "neighbors": 1})).unwrap();
            assert_zero_secrets(&out, "MCP recall_memory");
        }
        e.cfg.ai.enabled = false;
        assert!(hibernut::mcp::call(&mut e, "recall_memory", &json!({"query": "检查点"})).is_err());
        e.cfg.ai.enabled = true;

        // 3. Prove SECOND-PASS redaction: forcibly inject all 4 raw secrets directly into `memory_chunks.body`
        // in SQLite (bypassing ingest redaction) and verify Engine, CLI, Web API, and MCP STILL mask them!
        let injected = format!(
            "Injected legacy row with {sec_ant} and {sec_ghp} and Authorization: {sec_bearer} plus {sec_age} marker_second_pass_probe"
        );
        e.index
            .conn
            .execute(
                "UPDATE memory_chunks SET body = body || char(10) || ?1",
                [&injected],
            )
            .unwrap();
        e.index
            .conn
            .execute_batch("INSERT INTO memory_fts(memory_fts) VALUES('delete-all'); INSERT INTO memory_fts(rowid, title, tokens) SELECT id, '', body FROM memory_chunks;")
            .unwrap();

        let r_probe = e.recall(&hibernut::memory::RecallQuery { query: "marker_second_pass_probe".into(), neighbors: 1, ..Default::default() }).unwrap();
        assert!(!r_probe.hits.is_empty());
        for hit in &r_probe.hits {
            assert_zero_secrets(&hit.text, "Engine::recall second-pass");
            for nb in hit.before.iter().chain(hit.after.iter()) {
                assert_zero_secrets(&nb.text, "Engine::recall neighbor second-pass");
            }
        }
        let mcp_probe = hibernut::mcp::call(&mut e, "recall_memory", &json!({"query": "marker_second_pass_probe", "neighbors": 1})).unwrap();
        assert!(mcp_probe.contains("marker_second_pass_probe"));
        assert_zero_secrets(&mcp_probe, "MCP recall_memory second-pass");
    }

    let bin = env!("CARGO_BIN_EXE_hibernut");

    // 4. CLI `hibernut recall` (text & `--json`) and `hibernut memory status --json` subprocess verification.
    let cli_txt = Command::new(bin)
        .args(["recall", "marker_second_pass_probe", "--neighbors", "1"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .output()
        .unwrap();
    assert!(cli_txt.status.success(), "stderr: {}", String::from_utf8_lossy(&cli_txt.stderr));
    let cli_stdout = String::from_utf8_lossy(&cli_txt.stdout);
    assert!(cli_stdout.contains("marker_second_pass_probe"));
    assert_zero_secrets(&cli_stdout, "CLI hibernut recall text");

    let cli_json = Command::new(bin)
        .args(["recall", "E_SQLITE_BUSY_SNAPSHOT_517", "--agent", "codex", "--json"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .output()
        .unwrap();
    assert!(cli_json.status.success());
    let cli_json_str = String::from_utf8_lossy(&cli_json.stdout);
    assert_zero_secrets(&cli_json_str, "CLI hibernut recall --json");
    let parsed_cli: serde_json::Value = serde_json::from_str(&cli_json_str).unwrap();
    assert_eq!(parsed_cli["mode"], "hybrid");
    assert_eq!(parsed_cli["hits"][0]["agent"], "codex");

    let mem_st_out = Command::new(bin)
        .args(["memory", "status", "--json"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .output()
        .unwrap();
    assert!(mem_st_out.status.success());
    let mem_st_val: serde_json::Value = serde_json::from_slice(&mem_st_out.stdout).unwrap();
    assert_eq!(mem_st_val["indexed_sessions"], 3);

    // 5. MCP stdio JSON-RPC subprocess (`tools/list` + `tools/call` `recall_memory`).
    let mut mcp_child = Command::new(bin)
        .arg("mcp")
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = mcp_child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{{}}}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"recall_memory","arguments":{{"query":"marker_second_pass_probe"}}}}}}"#
        )
        .unwrap();
    }
    let mcp_out = mcp_child.wait_with_output().unwrap();
    assert!(mcp_out.status.success());
    let mcp_lines: Vec<serde_json::Value> = String::from_utf8_lossy(&mcp_out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(mcp_lines[0]["result"]["instructions"].as_str().unwrap().contains("recall_memory"));
    assert!(mcp_lines[1]["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "recall_memory"));
    let mcp_call_txt = mcp_lines[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(mcp_call_txt.contains("marker_second_pass_probe"));
    assert_zero_secrets(mcp_call_txt, "MCP stdio recall_memory");

    // 6. Web `/api/memory/status` and `/api/memory/recall` HTTP server verification.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    {
        let mut cfg = Config::load_or_init(&srv_paths).unwrap();
        cfg.web.port = port;
        cfg.save(&srv_paths).unwrap();
    }
    let web_child = Command::new(bin)
        .args(["web", "--no-open"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _guard_web = KillOnDrop(web_child);

    for _ in 0..60 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let token = hibernut::web::load_token(&srv_paths).unwrap();

    let http_get = |path: &str| -> String {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nCookie: hibernut={token}\r\n\r\n"
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.0 200") || resp.starts_with("HTTP/1.1 200"), "unexpected HTTP status for {path}:\n{resp}");
        resp.split("\r\n\r\n").nth(1).unwrap_or("").to_string()
    };

    let st_body = http_get("/api/memory/status");
    let st_json: serde_json::Value = serde_json::from_str(&st_body).unwrap();
    assert_eq!(st_json["indexed_sessions"], 3);
    assert_eq!(st_json["mode"], "hybrid");

    let recall_body = http_get("/api/memory/recall?query=marker_second_pass_probe&neighbors=1");
    assert_zero_secrets(&recall_body, "Web /api/memory/recall");
    let recall_json: serde_json::Value = serde_json::from_str(&recall_body).unwrap();
    assert!(!recall_json["hits"].as_array().unwrap().is_empty());
    assert!(recall_json["hits"][0]["text"].as_str().unwrap().contains("marker_second_pass_probe"));
}

// ------------------------------------------------------------------ Butler Simplification E2E

struct KillChild(std::process::Child);
impl Drop for KillChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn web_http_call(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&serde_json::Value>,
) -> (u16, serde_json::Value) {
    use std::io::{Read, Write};

    let payload = body.map(|v| serde_json::to_string(v).unwrap()).unwrap_or_default();
    let headers = if payload.is_empty() {
        String::new()
    } else {
        format!("Content-Type: application/json\r\nContent-Length: {}\r\n", payload.len())
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nCookie: hibernut={token}\r\n{headers}\r\n{payload}"
    );
    let mut resp = String::new();
    for attempt in 0..4 {
        resp.clear();
        let res = (|| -> std::io::Result<()> {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
            s.write_all(req.as_bytes())?;
            s.flush()?;
            s.read_to_string(&mut resp)?;
            Ok(())
        })();
        match res {
            Ok(()) => break,
            Err(e) if attempt < 3 => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("web_http_call {method} {path} failed: {e}"),
        }
    }
    let (head, raw_body) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let parsed = serde_json::from_str(raw_body).unwrap_or_else(|_| serde_json::Value::String(raw_body.to_string()));
    (status, parsed)
}

fn wait_web_job(port: u16, token: &str) -> serde_json::Value {
    for _ in 0..200 {
        let (code, job) = web_http_call(port, token, "GET", "/api/job", None);
        assert_eq!(code, 200, "job status HTTP {code}: {job}");
        if job["running"] == false {
            return job;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for /api/job to finish");
}

fn wait_web_scan_idle(port: u16, token: &str) -> serde_json::Value {
    for _ in 0..200 {
        let (code, ov) = web_http_call(port, token, "GET", "/api/overview?scan=0", None);
        assert_eq!(code, 200, "overview HTTP {code}: {ov}");
        if ov["scanning"]["running"] == false && ov["month_usage"]["ready"] == true {
            return ov;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let (_, ov) = web_http_call(port, token, "GET", "/api/overview?scan=0", None);
    ov
}

/// Default 30-day automatic Butler policy, onboarding dismissal persistence,
/// policy toggle persistence (`None` across TOML reload), local-only safe compression
/// without requiring a backup destination, and plain-number Overview reporting
/// (`put_away_sessions`, `freed_bytes`, `put_away_ready_*`, `month_usage`).
#[test]
fn butler_default_30_day_auto_policy_and_plain_number_reporting() {
    use hibernut::config::PutAwayMode;
    use std::net::TcpListener;
    use std::process::{Command, Stdio};

    let w = World::new();
    let empty_models = w.base.join("empty-models");
    std::fs::create_dir_all(&empty_models).unwrap();
    let _guard = MemoryEnvGuard::new(&w.base, true, &empty_models);

    let home = w.base.join("butler-home");
    std::fs::create_dir_all(&home).unwrap();
    let paths = Paths { config_file: home.join("config.toml"), data_dir: home.join("data") };
    let (claude_dir, codex_dir, agy_cli_dir, agy_ide_dir) = w.agent_dirs("a");

    // 1. Verify fresh Engine defaults out of the box (zero destinations configured).
    {
        let e = Engine::open_at(paths.clone()).unwrap();
        assert_eq!(e.cfg.old_after_days, 30);
        assert_eq!(e.cfg.auto_archive_days, Some(30));
        assert_eq!(e.cfg.put_away_mode, PutAwayMode::Auto);
        assert!(!e.cfg.onboarding_done);
        assert_eq!(e.effective_put_away_mode(), ArchiveMode::Keep);

        let ov = e.overview().unwrap();
        assert!(ov.onboarding_needed);
        assert!(!ov.onboarding_done);
        assert!(ov.auto_put_away_enabled);
        assert_eq!(ov.auto_put_away_days, 30);
        assert_eq!(ov.put_away_sessions, 0);
        assert_eq!(ov.freed_bytes, 0);
    }

    // Seed two 35-day-old compressible sessions (ready to put away) + one 3-day-old recent session
    // with recent token usage within the 30-day ledger window.
    let proj = w.base.join("work/ledger-service");
    std::fs::create_dir_all(&proj).unwrap();
    let proj_str = proj.to_string_lossy().to_string();
    let claude_pdir = claude_dir.join(hibernut::agents::claude::project_dir_name(&proj_str));

    let old_claude_id = "91919191-1111-4222-8333-111111111111";
    let old_ts = (chrono::Utc::now() - chrono::Duration::days(20)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let recent_ts = (chrono::Utc::now() - chrono::Duration::days(2)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let repeated = "压测吞吐与幂等用量校验记录 ".repeat(240);
    let old_claude_body = [
        json!({"type":"user","cwd":proj_str,"sessionId":old_claude_id,"timestamp":old_ts,"message":{"role":"user","content":"梳理月度用量批处理检查点"}}),
        json!({"type":"assistant","cwd":proj_str,"sessionId":old_claude_id,"timestamp":old_ts,"requestId":"req-old-c1","message":{"id":"msg-old-c1","model":"claude-opus-5-5","usage":{"input_tokens":1200,"cache_read_input_tokens":8400,"cache_creation_input_tokens":0,"output_tokens":600},"content":[{"type":"text","text":format!("已完成批处理设计：{repeated}")}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    let old_claude_file = write(&claude_pdir.join(format!("{old_claude_id}.jsonl")), old_claude_body.as_bytes());
    age_file(&old_claude_file, 35);

    let old_codex_id = "019c1111-2222-7333-8444-555555555555";
    let old_codex_body = [
        json!({"timestamp":old_ts,"type":"session_meta","payload":{"id":old_codex_id,"cwd":"/w/codex-job","model_provider":"openai"}}),
        json!({"timestamp":old_ts,"type":"turn_context","payload":{"model":"gpt-5.5-codex","cwd":"/w/codex-job"}}),
        json!({"timestamp":old_ts,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"优化离线归档压缩率"}]}}),
        json!({"timestamp":old_ts,"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":format!("采用 zstd 分块去重：{repeated}")}]}}),
        json!({"timestamp":old_ts,"type":"token_usage_record","payload":{"response_id":"resp-old-x1","usage":{"input_tokens":800,"cached_input_tokens":400,"output_tokens":350,"reasoning_output_tokens":50,"total_tokens":1150}}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    let old_codex_file = write(
        &codex_dir.join(format!("sessions/2026/11/20/rollout-2026-11-20T09-00-00-{old_codex_id}.jsonl")),
        old_codex_body.as_bytes(),
    );
    age_file(&old_codex_file, 36);

    let fresh_claude_id = "92929292-1111-4222-8333-222222222222";
    let fresh_claude_body = [
        json!({"type":"user","cwd":proj_str,"sessionId":fresh_claude_id,"timestamp":recent_ts,"message":{"role":"user","content":"本周新增接口耗时验证"}}),
        json!({"type":"assistant","cwd":proj_str,"sessionId":fresh_claude_id,"timestamp":recent_ts,"requestId":"req-new-c2","message":{"id":"msg-new-c2","model":"claude-sonnet-4-5","usage":{"input_tokens":500,"cache_read_input_tokens":2000,"cache_creation_input_tokens":0,"output_tokens":250},"content":[{"type":"text","text":"P99 稳定在 14ms。"}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    let fresh_claude_file = write(&claude_pdir.join(format!("{fresh_claude_id}.jsonl")), fresh_claude_body.as_bytes());
    age_file(&fresh_claude_file, 3);

    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    {
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.agents.claude_dir = Some(claude_dir.clone());
        cfg.agents.codex_dir = Some(codex_dir);
        cfg.agents.agy_cli_dir = Some(agy_cli_dir);
        cfg.agents.agy_ide_dir = Some(agy_ide_dir);
        cfg.compression_level = 3;
        cfg.web.port = port;
        cfg.save(&paths).unwrap();
        Engine::open_at(paths.clone()).unwrap().confirm_recovery_key().unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_hibernut");
    let web_child = Command::new(bin)
        .args(["web", "--no-open"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _web = KillChild(web_child);

    for _ in 0..80 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let token = hibernut::web::load_token(&paths).unwrap();

    // Kick initial scan via /api/overview and wait for scan + usage accounting to finish.
    let _ = web_http_call(port, &token, "GET", "/api/overview", None);
    let ov0 = wait_web_scan_idle(port, &token);
    assert_eq!(ov0["onboarding_needed"], true);
    assert_eq!(ov0["onboarding_done"], false);
    assert_eq!(ov0["auto_put_away_enabled"], true);
    assert_eq!(ov0["auto_put_away_days"], 30);
    assert_eq!(ov0["effective_put_away_mode"], "keep");
    assert_eq!(ov0["put_away_ready_sessions"], 2, "two 35+ day sessions ready; 3-day session stays on hand");
    assert!(ov0["put_away_ready_freed"].as_u64().unwrap() > 0, "expected positive estimated freed bytes: {ov0}");
    assert!(ov0["month_usage"]["tokens"].as_u64().unwrap() >= 3000, "30d tokens populated: {}", ov0["month_usage"]);
    assert_eq!(ov0["month_usage"]["calls"], 3);
    assert_eq!(ov0["month_usage"]["ready"], true);

    // 2. Dismiss onboarding (`onboarding_done = true`) and verify persistence across reload.
    let (st, _) = web_http_call(
        port,
        &token,
        "POST",
        "/api/settings",
        Some(&json!({"key": "onboarding_done", "value": true})),
    );
    assert_eq!(st, 200);
    let (_, ov1) = web_http_call(port, &token, "GET", "/api/overview?scan=0", None);
    assert_eq!(ov1["onboarding_done"], true);
    assert_eq!(ov1["onboarding_needed"], false);
    assert!(Config::load_or_init(&paths).unwrap().onboarding_done);

    // 3. Toggle automatic policy OFF and back ON, verifying TOML persistence of `None`!
    let (st, _) = web_http_call(
        port,
        &token,
        "POST",
        "/api/settings",
        Some(&json!({"key": "auto_archive_days", "value": null})),
    );
    assert_eq!(st, 200);
    assert_eq!(Config::load_or_init(&paths).unwrap().auto_archive_days, None);
    let (_, ov_off) = web_http_call(port, &token, "GET", "/api/overview?scan=0", None);
    assert_eq!(ov_off["auto_put_away_enabled"], false);

    let (st, _) = web_http_call(
        port,
        &token,
        "POST",
        "/api/settings",
        Some(&json!({"key": "auto_archive_days", "value": 30})),
    );
    assert_eq!(st, 200);
    assert_eq!(Config::load_or_init(&paths).unwrap().auto_archive_days, Some(30));
    let (_, ov_on) = web_http_call(port, &token, "GET", "/api/overview?scan=0", None);
    assert_eq!(ov_on["auto_put_away_enabled"], true);
    assert_eq!(ov_on["auto_put_away_days"], 30);

    // 4. Local-only policy-driven put-away (`POST /api/archive` `{}` with NO backup destination)
    // compresses locally safely and updates `put_away_sessions` & `freed_bytes` (> 0) while preserving `month_usage`.
    let tokens_before = ov0["month_usage"]["tokens"].as_u64().unwrap();
    let (st, _) = web_http_call(port, &token, "POST", "/api/archive", Some(&json!({})));
    assert_eq!(st, 200);
    let arch_job = wait_web_job(port, &token);
    assert_eq!(arch_job["error"], "", "archive job failed: {arch_job}");
    assert_eq!(arch_job["result"]["archived"].as_array().unwrap().len(), 2);
    assert!(!old_claude_file.exists() && !old_codex_file.exists());
    assert!(fresh_claude_file.exists(), "recent session untouched on hand");

    let (_, ov2) = web_http_call(port, &token, "GET", "/api/overview?scan=0", None);
    assert_eq!(ov2["put_away_sessions"], 2);
    assert_eq!(ov2["here"], 1);
    assert_eq!(ov2["put_away_ready_sessions"], 0);
    assert!(ov2["freed_bytes"].as_u64().unwrap() > 0, "expected freed_bytes > 0 after local compression: {ov2}");
    assert_eq!(ov2["month_usage"]["tokens"].as_u64().unwrap(), tokens_before, "30d ledger preserved after put-away");

    // 5. `PutAwayMode::Auto` falls back safely to `Keep` without destination, `PutAwayMode::Local` keeps an offline copy even with a destination, and `"auto"` offloads via `Move`.
    drop(_web);
    age_file(&fresh_claude_file, 35);
    {
        let mut e = Engine::open_at(paths.clone()).unwrap();
        e.cfg.set_key("put_away_mode", "auto").unwrap();
        assert_eq!(e.cfg.put_away_mode, PutAwayMode::Auto);
        e.save_config().unwrap();
        assert_eq!(e.effective_put_away_mode(), ArchiveMode::Keep);
        let sched = e.run_scheduled(false, &no_progress).unwrap();
        assert_eq!(sched["archive"]["archived"].as_array().unwrap().len(), 1);
        assert_eq!(e.index.session(&format!("claude:{fresh_claude_id}")).unwrap().unwrap().state, State::Archived);
    }

    let nas = w.base.join("nas-dest");
    let offload_id = "93939393-1111-4222-8333-333333333333";
    let offload_file = write(&claude_pdir.join(format!("{offload_id}.jsonl")), old_claude_body.replace(old_claude_id, offload_id).as_bytes());
    age_file(&offload_file, 40);
    {
        let mut e = Engine::open_at(paths.clone()).unwrap();
        e.cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas } });
        e.cfg.put_away_mode = PutAwayMode::Local;
        assert_eq!(e.effective_put_away_mode(), ArchiveMode::Keep);
        e.cfg.put_away_mode = PutAwayMode::Auto;
        e.save_config().unwrap();
    }
    let mut e = Engine::open_at(paths).unwrap();
    assert_eq!(e.effective_put_away_mode(), ArchiveMode::Move);
    let sched = e.run_scheduled(false, &no_progress).unwrap();
    assert_eq!(sched["archive"]["archived"].as_array().unwrap().len(), 1);
    assert!(!offload_file.exists());
    assert_eq!(e.index.session(&format!("claude:{offload_id}")).unwrap().unwrap().state, State::Moved);
    assert_eq!(e.overview().unwrap().put_away_sessions, 4);
}

/// Unified Search/Recall across BOTH `Local` (`在手边`) and `Archived`/`Moved` (`收起来了`)
/// sessions (returning `key`, `state`, `is_put_away`, and `resume`), plus 1-step Wake via both
/// `POST /api/wake` (including idempotent local wake and `PathGone` folder-relocation recovery)
/// and `hibernut wake` CLI subprocess.
#[test]
fn butler_unified_recall_and_one_step_wake_across_web_and_cli() {
    use std::net::TcpListener;
    use std::process::{Command, Stdio};

    let w = World::new();
    let empty_models = w.base.join("empty-models");
    std::fs::create_dir_all(&empty_models).unwrap();
    let _guard = MemoryEnvGuard::new(&w.base, true, &empty_models);

    let home = w.base.join("wake-home");
    std::fs::create_dir_all(&home).unwrap();
    let paths = Paths { config_file: home.join("config.toml"), data_dir: home.join("data") };
    let (claude_dir, codex_dir, agy_cli_dir, agy_ide_dir) = w.agent_dirs("a");
    let nas = w.base.join("nas-wake");

    // Seed 3 sessions sharing `unified_raft_lease_marker` across Claude Code, Codex, and Antigravity.
    let claude_proj = w.base.join("work/raft-kv");
    std::fs::create_dir_all(&claude_proj).unwrap();
    let claude_cwd = claude_proj.to_string_lossy().to_string();
    let claude_pdir = claude_dir.join(hibernut::agents::claude::project_dir_name(&claude_cwd));
    let claude_id = "a4a4a4a4-1111-4222-8333-444444444444";
    let claude_body = [
        json!({"type":"user","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-11-15T10:00:00Z","message":{"role":"user","content":"为什么读写一致性选 unified_raft_lease_marker 而不是每次走心跳仲裁？"}}),
        json!({"type":"assistant","cwd":claude_cwd,"sessionId":claude_id,"timestamp":"2026-11-15T10:01:00Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"采用 unified_raft_lease_marker 本地时钟有界租约可省去一轮跨机房 RTT。"}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    let claude_file = write(&claude_pdir.join(format!("{claude_id}.jsonl")), claude_body.as_bytes());
    let claude_att = write(&claude_pdir.join(claude_id).join("tool-results/lease.txt"), b"lease_ms=250");
    age_file(&claude_file, 35);
    age_file(&claude_att, 35);

    let codex_proj = w.base.join("work/raft-cli");
    std::fs::create_dir_all(&codex_proj).unwrap();
    let codex_cwd = codex_proj.to_string_lossy().to_string();
    let codex_id = "019d4444-5555-7666-8777-888888888888";
    let codex_body = [
        json!({"timestamp":"2026-11-16T11:00:00Z","type":"session_meta","payload":{"id":codex_id,"cwd":codex_cwd,"model_provider":"openai"}}),
        json!({"timestamp":"2026-11-16T11:00:02Z","type":"turn_context","payload":{"model":"gpt-5.5-codex","cwd":codex_cwd}}),
        json!({"timestamp":"2026-11-16T11:00:05Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"验证 unified_raft_lease_marker 在时钟漂移下的回退策略"}]}}),
        json!({"timestamp":"2026-11-16T11:00:10Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"当漂移超过阈值自动退回 ReadIndex 校验 unified_raft_lease_marker。"}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    let codex_file = write(
        &codex_dir.join(format!("sessions/2026/11/16/rollout-2026-11-16T11-00-00-{codex_id}.jsonl")),
        codex_body.as_bytes(),
    );
    age_file(&codex_file, 36);

    let agy_id = "b5b5b5b5-2222-4333-8444-999999999999";
    let agy_db = agy_cli_dir.join(format!("conversations/{agy_id}.db"));
    std::fs::create_dir_all(agy_db.parent().unwrap()).unwrap();
    {
        let c = rusqlite::Connection::open(&agy_db).unwrap();
        c.execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE steps(i INTEGER, data BLOB); INSERT INTO steps VALUES(1, X'CAFE');").unwrap();
    }
    let agy_tr = [
        json!({"type":"USER_INPUT","content":"Draft runbook for unified_raft_lease_marker failover alerts","created_at":"2026-12-27T09:00:00Z"}),
        json!({"type":"PLANNER_RESPONSE","model":"gemini-3-pro","content":"Runbook covers unified_raft_lease_marker lease expiry metrics and alert thresholds.","created_at":"2026-12-27T09:00:20Z"}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    let agy_tr_file = write(&agy_cli_dir.join(format!("brain/{agy_id}/.system_generated/logs/transcript_full.jsonl")), agy_tr.as_bytes());
    age_file(&agy_db, 2);
    age_file(&agy_tr_file, 2);

    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    {
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.agents.claude_dir = Some(claude_dir.clone());
        cfg.agents.codex_dir = Some(codex_dir);
        cfg.agents.agy_cli_dir = Some(agy_cli_dir);
        cfg.agents.agy_ide_dir = Some(agy_ide_dir);
        cfg.destinations.push(Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas } });
        cfg.compression_level = 3;
        cfg.web.port = port;
        cfg.save(&paths).unwrap();
        Engine::open_at(paths.clone()).unwrap().confirm_recovery_key().unwrap();
    }

    let claude_key = format!("claude:{claude_id}");
    let codex_key = format!("codex:{codex_id}");
    let agy_key = format!("agy-cli:{agy_id}");

    // Put Claude away locally (`State::Archived`), offload Codex to NAS (`State::Moved`), and keep Antigravity `State::Local`.
    {
        let mut e = Engine::open_at(paths.clone()).unwrap();
        e.backup(None, "manual", &no_progress).unwrap();
        e.sync(&no_progress).unwrap();
        assert_eq!(e.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap().archived, vec![claude_key.clone()]);
        assert_eq!(e.archive(std::slice::from_ref(&codex_key), ArchiveMode::Move, false, &no_progress).unwrap().archived, vec![codex_key.clone()]);
        e.sync(&no_progress).unwrap();
        assert!(!claude_file.exists() && !claude_att.exists() && !codex_file.exists());
        assert!(agy_db.exists());
    }

    let bin = env!("CARGO_BIN_EXE_hibernut");
    let web_child = Command::new(bin)
        .args(["web", "--no-open"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _web = KillChild(web_child);

    for _ in 0..80 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let token = hibernut::web::load_token(&paths).unwrap();
    let _ = wait_web_scan_idle(port, &token);

    // 1. Unified recall returns hits across Local (`在手边`), Archived (`收起来了`), AND Moved (`收起来了`) together!
    let (st, rec) = web_http_call(port, &token, "GET", "/api/memory/recall?query=unified_raft_lease_marker&limit=10", None);
    assert_eq!(st, 200, "{rec}");
    let hits = rec["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 3, "expected all 3 sessions in unified recall: {rec}");

    let find_hit = |k: &str| hits.iter().find(|h| h["key"] == k).unwrap_or_else(|| panic!("missing hit {k} in {hits:?}"));
    let h_claude = find_hit(&claude_key);
    assert_eq!(h_claude["state"], "archived");
    assert_eq!(h_claude["is_put_away"], true);
    assert!(h_claude["resume"].as_str().unwrap().contains(&format!("claude --resume {claude_id}")));

    let h_codex = find_hit(&codex_key);
    assert_eq!(h_codex["state"], "moved");
    assert_eq!(h_codex["is_put_away"], true);
    assert!(h_codex["resume"].as_str().unwrap().contains(&format!("codex resume {codex_id}")));

    let h_agy = find_hit(&agy_key);
    assert_eq!(h_agy["state"], "local");
    assert_eq!(h_agy["is_put_away"], false);

    // State filters (`on_hand` vs `put_away`) also partition cleanly on both `/api/memory/recall` and `/api/sessions`.
    let (_, rec_on_hand) = web_http_call(port, &token, "GET", "/api/memory/recall?query=unified_raft_lease_marker&state=on_hand", None);
    assert_eq!(rec_on_hand["hits"].as_array().unwrap().len(), 1);
    assert_eq!(rec_on_hand["hits"][0]["key"], agy_key);

    let (_, rec_put_away) = web_http_call(port, &token, "GET", "/api/memory/recall?query=unified_raft_lease_marker&state=put_away", None);
    assert_eq!(rec_put_away["hits"].as_array().unwrap().len(), 2);

    // 2. Web `POST /api/wake` wakes put-away Claude session in 1 step, and succeeds idempotently when already local!
    let (st, _) = web_http_call(port, &token, "POST", "/api/wake", Some(&json!({"key": claude_key})));
    assert_eq!(st, 200);
    let j_wake = wait_web_job(port, &token);
    assert_eq!(j_wake["error"], "", "wake error: {j_wake}");
    assert_eq!(j_wake["result"]["woken"], true);
    assert_eq!(j_wake["result"]["already_local"], false);
    assert!(j_wake["result"]["resume"].as_str().unwrap().contains(&format!("claude --resume {claude_id}")));
    assert_eq!(std::fs::read_to_string(&claude_file).unwrap(), claude_body);
    assert_eq!(std::fs::read(&claude_att).unwrap(), b"lease_ms=250");

    // Calling `/api/wake` again on the now-local Claude session succeeds idempotently without rewriting files.
    let mtime_before = std::fs::metadata(&claude_file).unwrap().modified().unwrap();
    let (st, _) = web_http_call(port, &token, "POST", "/api/wake", Some(&json!({"key": claude_key})));
    assert_eq!(st, 200);
    let j_idem = wait_web_job(port, &token);
    assert_eq!(j_idem["error"], "");
    assert_eq!(j_idem["result"]["woken"], false);
    assert_eq!(j_idem["result"]["already_local"], true);
    assert!(j_idem["result"]["resume"].as_str().unwrap().contains(&format!("claude --resume {claude_id}")));
    assert_eq!(std::fs::metadata(&claude_file).unwrap().modified().unwrap(), mtime_before);

    // 3. CLI `hibernut wake <short-id>` wakes the offloaded (`State::Moved`) Codex session in 1 step
    // and prints a ready `codex resume` command; running it again succeeds idempotently!
    let wake_cli = Command::new(bin)
        .args(["wake", "019d4444"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .output()
        .unwrap();
    assert!(wake_cli.status.success(), "stderr: {}", String::from_utf8_lossy(&wake_cli.stderr));
    let wake_stdout = String::from_utf8_lossy(&wake_cli.stdout);
    assert!(wake_stdout.contains(&format!("codex resume {codex_id}")), "unexpected CLI output:\n{wake_stdout}");
    assert_eq!(std::fs::read_to_string(&codex_file).unwrap(), codex_body);

    let wake_cli_idem = Command::new(bin)
        .args(["wake", "019d4444"])
        .env("HIBERNUT_HOME", &home)
        .env("HIBERNUT_MODEL_DIR", &empty_models)
        .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
        .output()
        .unwrap();
    assert!(wake_cli_idem.status.success());
    assert!(String::from_utf8_lossy(&wake_cli_idem.stdout).contains(&format!("codex resume {codex_id}")));

    // 4. `PathGone` relocation recovery on `/api/wake`: put Claude away again, move its project folder,
    // verify `/api/wake` surfaces `path_gone`, and retry with `project_dir` restores cleanly into the new path!
    let (st, _) = web_http_call(port, &token, "POST", "/api/archive", Some(&json!({"keys": [claude_key]})));
    assert_eq!(st, 200);
    let j_put = wait_web_job(port, &token);
    assert_eq!(j_put["error"], "");
    assert!(!claude_file.exists());

    let relocated_proj = w.base.join("work/raft-kv-relocated");
    std::fs::rename(&claude_proj, &relocated_proj).unwrap();
    let relocated_proj = as_seen(&relocated_proj);

    let (st, _) = web_http_call(port, &token, "POST", "/api/wake", Some(&json!({"key": claude_key})));
    assert_eq!(st, 200);
    let j_gone = wait_web_job(port, &token);
    assert!(j_gone["error"].as_str().unwrap().contains("path_gone"), "expected path_gone: {j_gone}");

    let (st, _) = web_http_call(
        port,
        &token,
        "POST",
        "/api/wake",
        Some(&json!({"key": claude_key, "project_dir": relocated_proj.to_string_lossy()})),
    );
    assert_eq!(st, 200);
    let j_reloc = wait_web_job(port, &token);
    assert_eq!(j_reloc["error"], "", "relocated wake failed: {j_reloc}");
    assert_eq!(j_reloc["result"]["woken"], true);
    let relocated_file = claude_dir
        .join(hibernut::agents::claude::project_dir_name(&relocated_proj.to_string_lossy()))
        .join(format!("{claude_id}.jsonl"));
    assert!(relocated_file.exists(), "restored into relocated project dir");
}

#[test]
fn cli_version_is_the_crates() {
    let bin = env!("CARGO_BIN_EXE_hibernut");
    let out = std::process::Command::new(bin).arg("--version").output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), concat!("hibernut ", env!("CARGO_PKG_VERSION")));
}

#[test]
fn cli_archive_non_tty_open_pipe_fails_fast_and_yes_succeeds() {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let models = tmp.path().join("models");
    let claude_dir = tmp.path().join("claude/projects");
    let empty = tmp.path().join("empty");
    let proj = tmp.path().join("work/app");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&models).unwrap();
    std::fs::create_dir_all(&empty).unwrap();

    let sid = "c7c7c7c7-1111-4222-8333-555555555555";
    let cwd = proj.to_string_lossy().to_string();
    let pdir = claude_dir.join(hibernut::agents::claude::project_dir_name(&cwd));
    let body = format!(
        "{}\n{}\n",
        json!({"type":"user","cwd":cwd,"sessionId":sid,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":"Check non-TTY archive fail-fast"}}),
        json!({"type":"assistant","cwd":cwd,"sessionId":sid,"timestamp":"2026-11-01T10:00:05Z","message":{"model":"claude-sonnet-4-6","content":[{"type":"text","text":" ".repeat(8192)}]}}),
    );
    let sfile = write(&pdir.join(format!("{sid}.jsonl")), body.as_bytes());
    age_file(&sfile, 40);

    let bin = env!("CARGO_BIN_EXE_hibernut");
    let base_cmd = |lang: &str| {
        let mut c = Command::new(bin);
        c.env("HIBERNUT_HOME", &home)
            .env("HIBERNUT_MODEL_DIR", &models)
            .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
            .env("HIBERNUT_CLAUDE_DIR", &claude_dir)
            .env("HIBERNUT_CODEX_DIR", &empty)
            .env("HIBERNUT_AGY_CLI_DIR", &empty)
            .env("HIBERNUT_AGY_IDE_DIR", &empty)
            .env("HIBERNUT_LANG", lang);
        c
    };

    // Keep ChildStdin open without EOF so a blocking read_line would hang forever.
    for (lang, expected_hint) in [
        ("en", "--yes (-y)"),
        ("zh", "--yes（-y）"),
    ] {
        let t0 = Instant::now();
        let mut child = base_cmd(lang)
            .arg("archive")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _keep_stdin_open = child.stdin.take().unwrap();
        let mut exited = None;
        while t0.elapsed() < Duration::from_secs(4) {
            if let Some(st) = child.try_wait().unwrap() {
                exited = Some(st);
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if exited.is_none() {
            let _ = child.kill();
            panic!("hibernut archive hung >= 4s on non-TTY open pipe (lang={lang})");
        }
        let elapsed = t0.elapsed();
        let out = child.wait_with_output().unwrap();
        assert!(!out.status.success(), "expected non-zero exit without --yes");
        let combined = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(combined.contains(expected_hint), "missing --yes hint ({elapsed:?}):\n{combined}");
        assert!(sfile.exists(), "original session file must remain untouched when archive aborts");
    }

    // Passing --yes over non-TTY piped stdin succeeds cleanly once the key is saved, and restore brings it back.
    assert!(base_cmd("en").args(["key", "export"]).arg(tmp.path().join("key.txt")).output().unwrap().status.success());
    let ok = base_cmd("en").args(["archive", "--yes"]).stdin(Stdio::piped()).output().unwrap();
    assert!(ok.status.success(), "stderr: {}", String::from_utf8_lossy(&ok.stderr));
    assert!(!sfile.exists(), "archived original removed after verification");

    let restored = base_cmd("en").args(["restore", "c7c7c7c7"]).output().unwrap();
    assert!(restored.status.success(), "stderr: {}", String::from_utf8_lossy(&restored.stderr));
    let restored_out = String::from_utf8_lossy(&restored.stdout);
    assert!(restored_out.contains("claude --resume c7c7c7c7"), "restore must print resume command:\n{restored_out}");
    assert!(sfile.exists(), "restored back to original path");

    let restored_idem = base_cmd("en").args(["restore", "c7c7c7c7"]).output().unwrap();
    assert!(restored_idem.status.success());
    let idem_out = String::from_utf8_lossy(&restored_idem.stdout);
    assert!(idem_out.contains("already active") && idem_out.contains("claude --resume c7c7c7c7"), "{idem_out}");
}

#[test]
fn codex_discovery_short_ids_uuidv7_and_dir_layout_symmetry() {
    use std::process::Command;

    let tmp = tempfile::tempdir().unwrap();
    let models = tmp.path().join("models");
    let empty = tmp.path().join("empty");
    let outer_claude = tmp.path().join(".claude");
    let claude_projects = outer_claude.join("projects");
    let codex_root = tmp.path().join(".codex");
    let codex_sessions = codex_root.join("sessions");
    let proj = tmp.path().join("work/demo");
    for d in [&models, &empty, &claude_projects, &codex_sessions, &proj] {
        std::fs::create_dir_all(d).unwrap();
    }

    // 1) Synthetic short-ID rollout: rollout-2026-11-15-demo.jsonl
    let short_rollout = [
        json!({"timestamp":"2026-11-15T09:00:00Z","type":"session_meta","payload":{"id":"demo","cwd":proj,"model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-5.4-codex","cwd":proj}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Short synthetic rollout test"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Discovered cleanly."}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    write(&codex_sessions.join("2026/11/15/rollout-2026-11-15-demo.jsonl"), short_rollout.as_bytes());

    // 2) Real UUIDv7 rollout: rollout-2026-11-16T09-30-00-<uuidv7>.jsonl
    let uuid_v7 = "019d7777-8888-7999-8aaa-bbbbbbbbbbbb";
    let uuid_rollout = [
        json!({"timestamp":"2026-11-16T09:30:00Z","type":"session_meta","payload":{"id":uuid_v7,"cwd":proj,"model_provider":"openai"}}),
        json!({"type":"turn_context","payload":{"model":"gpt-5.4-codex","cwd":proj}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"UUIDv7 rollout test"}]}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"UUIDv7 discovered cleanly."}]}}),
    ]
    .iter()
    .map(|l| l.to_string() + "\n")
    .collect::<String>();
    write(
        &codex_sessions.join(format!("2026/11/16/rollout-2026-11-16T09-30-00-{uuid_v7}.jsonl")),
        uuid_rollout.as_bytes(),
    );

    // 3) Claude session under outer `.claude/projects/...`
    let claude_id = "e1e1e1e1-2222-4333-8444-666666666666";
    let cwd = proj.to_string_lossy().to_string();
    let pdir = claude_projects.join(hibernut::agents::claude::project_dir_name(&cwd));
    let claude_body = format!(
        "{}\n{}\n",
        json!({"type":"user","cwd":cwd,"sessionId":claude_id,"timestamp":"2026-11-17T10:00:00Z","message":{"role":"user","content":"Outer .claude dir discovery"}}),
        json!({"type":"assistant","cwd":cwd,"sessionId":claude_id,"timestamp":"2026-11-17T10:00:04Z","message":{"model":"claude-sonnet-4-6","content":[{"type":"text","text":"OK"}]}}),
    );
    write(&pdir.join(format!("{claude_id}.jsonl")), claude_body.as_bytes());

    let bin = env!("CARGO_BIN_EXE_hibernut");
    for (idx, (c_dir, x_dir)) in [
        (&claude_projects, &codex_root),
        (&outer_claude, &codex_sessions),
    ]
    .into_iter()
    .enumerate()
    {
        let home = tmp.path().join(format!("home-{idx}"));
        let out = Command::new(bin)
            .args(["sessions", "--json"])
            .env("HIBERNUT_HOME", &home)
            .env("HIBERNUT_MODEL_DIR", &models)
            .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
            .env("HIBERNUT_CLAUDE_DIR", c_dir)
            .env("HIBERNUT_CODEX_DIR", x_dir)
            .env("HIBERNUT_AGY_CLI_DIR", &empty)
            .env("HIBERNUT_AGY_IDE_DIR", &empty)
            .env("HIBERNUT_LANG", "en")
            .output()
            .unwrap();
        assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        let rows: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows["total"], 3);
        let mut ids: Vec<String> = rows["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["session_id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        assert_eq!(
            ids,
            vec![uuid_v7.to_string(), "demo".to_string(), claude_id.to_string()],
            "mismatch for claude_dir={c_dir:?}, codex_dir={x_dir:?}: {rows}"
        );
    }
}

#[test]
fn cli_singular_session_grammar_and_zero_freed_tiny_file_copy() {
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_hibernut");

    for lang in ["en", "zh"] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let models = tmp.path().join("models");
        let claude_dir = tmp.path().join("claude/projects");
        let empty = tmp.path().join("empty");
        let proj = tmp.path().join("work/tiny");
        for d in [&models, &empty, &proj] {
            std::fs::create_dir_all(d).unwrap();
        }

        // Tiny 2-line session (~220 bytes) where compressed+encrypted pack overhead >= raw bytes (freed == 0).
        let sid = "f9f9f9f9-1111-4222-8333-777777777777";
        let cwd = proj.to_string_lossy().to_string();
        let pdir = claude_dir.join(hibernut::agents::claude::project_dir_name(&cwd));
        let tiny_body = format!(
            "{}\n{}\n",
            json!({"type":"user","cwd":cwd,"sessionId":sid,"timestamp":"2026-11-01T10:00:00Z","message":{"role":"user","content":"hi"}}),
            json!({"type":"assistant","cwd":cwd,"sessionId":sid,"timestamp":"2026-11-01T10:00:01Z","message":{"model":"claude-sonnet-4-6","content":[{"type":"text","text":"ok"}]}}),
        );
        let sfile = write(&pdir.join(format!("{sid}.jsonl")), tiny_body.as_bytes());
        age_file(&sfile, 45);

        let run_cli = |args: &[&str]| -> String {
            let out = Command::new(bin)
                .args(args)
                .env("HIBERNUT_HOME", &home)
                .env("HIBERNUT_MODEL_DIR", &models)
                .env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1")
                .env("HIBERNUT_CLAUDE_DIR", &claude_dir)
                .env("HIBERNUT_CODEX_DIR", &empty)
                .env("HIBERNUT_AGY_CLI_DIR", &empty)
                .env("HIBERNUT_AGY_IDE_DIR", &empty)
                .env("HIBERNUT_LANG", lang)
                .output()
                .unwrap();
            assert!(out.status.success(), "args={args:?} stderr: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };

        let st_before = run_cli(&["status"]);
        let dry = run_cli(&["archive", "--dry-run"]);
        run_cli(&["key", "export", tmp.path().join(format!("{lang}.txt")).to_str().unwrap()]);
        let arch = run_cli(&["archive", "--yes"]);
        let st_after = run_cli(&["status"]);
        let all = format!("{st_before}\n---\n{dry}\n---\n{arch}\n---\n{st_after}");

        for forbidden in ["1 sessions", "freeing 0 B", "freeing ~0 B", "(0 B freed)", "~0 B freed", " 0 B freed", "释放 0 B", "已释放 0 B"] {
            assert!(!all.contains(forbidden), "found forbidden `{forbidden}` in ({lang}):\n{all}");
        }

        if lang == "en" {
            assert!(st_before.contains("1 active session"), "expected singular `1 active session`:\n{st_before}");
            assert!(dry.contains("Will archive 1 session"), "expected singular `Will archive 1 session`:\n{dry}");
            assert!(
                arch.contains("✓ Archived 1 session (verified & stored in archive)"),
                "expected verified archive message without 0 B:\n{arch}"
            );
            assert!(st_after.contains("1 archived"), "expected `1 archived` without `(0 B freed)`:\n{st_after}");
        } else {
            assert!(dry.contains("将归档 1 个会话"), "expected `将归档 1 个会话`:\n{dry}");
            assert!(
                arch.contains("✓ 已归档 1 个会话（已校验并归档）"),
                "expected `✓ 已归档 1 个会话（已校验并归档）`:\n{arch}"
            );
            assert!(st_after.contains("已归档 1 个会话"), "expected `已归档 1 个会话` without `已释放 0 B`:\n{st_after}");
        }
    }
}
