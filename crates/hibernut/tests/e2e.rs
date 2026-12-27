//! End-to-end: synthetic Claude Code / Codex / Antigravity sessions go
//! through backup → archive → restore → versions → sync to a second
//! computer → prune → reindex → MCP, checking bytes at every step.

use hibernut::config::{Config, Destination, DestinationKind, Paths};
use hibernut::engine::{no_progress, ArchiveMode, Engine, RestoreOpts};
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
        Engine::open_at(paths).unwrap()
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
    assert_eq!(o.archivable, 4);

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
    let keys: Vec<String> = a.archive_candidates(7 * 86_400_000).unwrap().into_iter().map(|r| r.key).collect();
    assert_eq!(keys.len(), 4);
    let ar = a.archive(&keys, ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(ar.archived.len(), 4, "{:?}", ar.skipped_other);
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
    assert_eq!(ar.skipped_in_use, vec![claude_key.clone()]);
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
    assert!(out.contains("已收起"));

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
    // A new computer that just adds the same folder picks up the key kept
    // there, with nothing to type.
    let mut d = w.engine("d");
    let dest = Destination { name: "nas".into(), kind: DestinationKind::Folder { path: shared.clone() } };
    let backend = hibernut::backend::open_destination(&dest).unwrap();
    assert!(d.adopt_key_from(backend.as_ref()).unwrap(), "switches to the key stored in the backup location");
    assert!(!d.adopt_key_from(backend.as_ref()).unwrap(), "same key now");
    d.cfg.destinations.push(dest);
    d.save_config().unwrap();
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
    let paths = a.paths.clone();
    drop(a);
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(paths.data_dir.join(f));
    }
    let mut a = w.engine("a");
    a.reindex(&no_progress).unwrap();
    assert_eq!(a.index.all_snapshots().unwrap().len(), n_snaps);
    assert_eq!(a.index.session(&format!("codex:{CODEX_OLD}")).unwrap().unwrap().state, State::Gone);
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
    assert_eq!(ar.archived, vec![claude_key.clone()], "{:?}", ar.skipped_other);
    assert!(!files[0].exists());
    assert!(pack_files(&local_store) > 0, "收起 keeps its packs here");
    a.sync(&no_progress).unwrap();
    assert!(pack_files(&local_store) > 0, "sync doesn't evict what 收起 needs");
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Archived);

    // ---- 移走: only the NAS has it
    let codex_key = format!("codex:{CODEX_ID}");
    let codex_file = files.iter().find(|f| f.to_string_lossy().contains(CODEX_ID)).unwrap().clone();
    let ar = a.archive(std::slice::from_ref(&codex_key), ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(ar.archived, vec![codex_key.clone()], "{:?}", ar.skipped_other);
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
    assert_eq!(r.archived.len(), 1, "{:?}", r.skipped_other);
    assert!(pack_files(&local_store) > 0, "hibernated: compressed copy here");
    assert_eq!(a.hibernated_keys().unwrap(), vec![claude_key.clone()]);
    let r = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Move, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.skipped_other);
    assert_eq!(a.index.session(&claude_key).unwrap().unwrap().state, State::Moved);
    assert_eq!(pack_files(&local_store), 0, "moved out: nothing left here");
    assert!(r.freed > 0);
    let again = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Move, false, &no_progress).unwrap();
    assert!(again.archived.is_empty() && again.skipped_other.len() == 1, "already moved out");
    let r = a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(r.archived.len(), 1, "{:?}", r.skipped_other);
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
    assert_eq!(ar.archived, vec![claude_key.clone()], "{:?}", ar.skipped_other);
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
    assert_eq!(ar.archived, vec![key.clone()], "{:?}", ar.skipped_other);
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
            assert_eq!(ar.archived.len(), 2, "{:?}", ar.skipped_other);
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
    assert_eq!(ar.archived, vec![key.clone()], "{:?}", ar.skipped_other);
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
        assert_eq!(rep.skipped_other.len(), 1);
        assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Local);
        assert!(!a.index.change_state(&key, State::Archived, State::Moved).unwrap());
        assert_eq!(a.index.session(&key).unwrap().unwrap().state, State::Local);
    }
}

/// Run `work` while another process holds the lock, and `finish` what that
/// process was doing before it lets go.
fn while_another_process_works<T: Send>(paths: &Paths, work: impl FnOnce() -> T + Send, finish: impl FnOnce()) -> T {
    #[cfg(unix)]
    let other = std::os::unix::process::parent_id();
    #[cfg(not(unix))]
    let other = std::process::id() + 1;
    std::fs::write(paths.lock_file(), other.to_string()).unwrap();
    std::thread::scope(|s| {
        let h = s.spawn(work);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!h.is_finished(), "should wait for the other process");
        finish();
        std::fs::remove_file(paths.lock_file()).unwrap();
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
    assert!(a.index.session(&key).unwrap().is_none());
    assert_eq!(a.sync(&no_progress).unwrap()[0].deleted, 0);
    a.reindex(&no_progress).unwrap();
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

/// Deleted with 0.1.4 while the drive was unplugged, then updated: still
/// deleted there on the next sync.
#[test]
fn deletions_from_before_the_update_still_count() {
    let w = World::new();
    let id = "14141414-1414-4414-8414-141414141414";
    let mut a = with_destination(&w, id);
    a.backup(None, "auto", &no_progress).unwrap();
    a.sync(&no_progress).unwrap();
    a.store.remotes.clear();
    a.delete(&[format!("claude:{id}")], &no_progress).unwrap();
    a.index.conn.execute("DELETE FROM kv WHERE k LIKE 'synced:%'", []).unwrap();
    let rep = w.engine("a").sync(&no_progress).unwrap().remove(0);
    assert_eq!((rep.error, rep.imported_snapshots), (None, 0));
    assert!(files_in(&w.base.join("nas/hibernut-store/packs")).is_empty());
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
