//! Codex threads whose earlier turns are in another file: forks, and threads
//! that went on in a new file after an earlier prompt was edited.

use hibernut::archive::{ArchiveSelect, NEEDED};
use hibernut::config::{Config, Paths};
use hibernut::engine::{no_progress, ArchiveMode, Engine, RestoreOpts};
use hibernut::index::{Filter, State};
use hibernut::usage::{report, Range};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

const Z: &str = "019a0000-0000-7000-8000-000000000001";
const A: &str = "019a0000-0000-7000-8000-000000000002";
const F: &str = "019a0000-0000-7000-8000-000000000003";
/// Rollouts of A after its prompts were edited.
const V1: &str = "019a0000-0000-7000-8000-0000000000a1";
const V2: &str = "019a0000-0000-7000-8000-0000000000a2";

struct Pc {
    _tmp: tempfile::TempDir,
    base: PathBuf,
}

impl Pc {
    fn new() -> Pc {
        std::env::set_var("HIBERNUT_LANG", "en");
        let tmp = tempfile::tempdir().unwrap();
        let pc = Pc { base: tmp.path().to_path_buf(), _tmp: tmp };
        for d in ["claude", "codex", "agy-cli", "agy-ide", "home"] {
            std::fs::create_dir_all(pc.base.join(d)).unwrap();
        }
        let mut cfg = Config::load_or_init(&pc.paths()).unwrap();
        cfg.agents.claude_dir = Some(pc.base.join("claude"));
        cfg.agents.codex_dir = Some(pc.base.join("codex"));
        cfg.agents.agy_cli_dir = Some(pc.base.join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(pc.base.join("agy-ide"));
        cfg.check_updates = false;
        cfg.onboarding_done = true;
        cfg.save(&pc.paths()).unwrap();
        pc
    }

    fn paths(&self) -> Paths {
        Paths { config_file: self.base.join("home/config.toml"), data_dir: self.base.join("home/data") }
    }

    fn engine(&self) -> Engine {
        let mut e = Engine::open_at(self.paths()).unwrap();
        e.confirm_recovery_key().unwrap();
        e
    }

    /// The real program; its one JSON value, or its text.
    fn run(&self, args: &[&str]) -> String {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
        c.args(args).env("HIBERNUT_HOME", self.base.join("home")).env("HIBERNUT_LANG", "en").env("HIBERNUT_MEMORY_TEST_EMBEDDER", "1");
        c.env("HIBERNUT_MODEL_DIR", self.base.join("models"));
        for (var, dir) in [("CLAUDE", "claude"), ("CODEX", "codex"), ("AGY_CLI", "agy-cli"), ("AGY_IDE", "agy-ide")] {
            c.env(format!("HIBERNUT_{var}_DIR"), self.base.join(dir));
        }
        let out = c.stdin(std::process::Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{args:?}\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.run(&[args, &["--json"]].concat())).unwrap()
    }

    /// Writes a rollout. `hour` puts it in order, `ids` is `<thread>[_<rollout>]`.
    fn rollout(&self, hour: u32, ids: &str, lines: &[Value], days: u64) -> PathBuf {
        let p = self.base.join(format!("codex/sessions/2026/09/01/rollout-2026-09-01T{hour:02}-00-00-{ids}.jsonl"));
        write(&p, &lines.iter().map(|l| format!("{l}\n")).collect::<String>(), days);
        p
    }

    /// A thread of its own with two questions; the second begins at ordinal 3.
    fn thread(&self, hour: u32, id: &str, name: &str, days: u64) -> PathBuf {
        self.rollout(hour, id, &[meta(0, id, None), user(1, &format!("{name} first")), ai(2, "done"), user(3, &format!("{name} second")), ai(4, "done")], days)
    }

    /// A fork of `of` (a rollout) before its second question.
    fn fork(&self, hour: u32, id: &str, of: &str, name: &str, days: u64) -> PathBuf {
        let mut head = meta(3, id, Some((of, 3)));
        head["payload"]["forked_from_id"] = json!(of);
        self.rollout(hour, id, &[head, user(4, &format!("{name} first")), ai(5, "done"), user(6, &format!("{name} second"))], days)
    }
}

fn write(p: &Path, text: &str, days: u64) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
    let t = SystemTime::now() - Duration::from_secs(days * 86_400 + 60);
    std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
}

fn meta(ordinal: u64, id: &str, base: Option<(&str, u64)>) -> Value {
    let mut v = json!({"timestamp":"2026-09-01T00:00:00Z","ordinal":ordinal,"type":"session_meta","payload":{"id":id,"cwd":"/w/app","source":"cli","model_provider":"openai","history_mode":"paginated"}});
    if let Some((rollout, end)) = base {
        v["payload"]["history_base"] = json!({"thread_id":rollout,"end_ordinal_exclusive":end,"end_byte_offset":1});
    }
    v
}

fn say(ordinal: u64, role: &str, text: &str) -> Value {
    json!({"timestamp":format!("2026-09-01T00:00:{:02}Z", ordinal % 60),"ordinal":ordinal,"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":"input_text","text":text}]}})
}
fn user(ordinal: u64, text: &str) -> Value {
    say(ordinal, "user", text)
}
fn ai(ordinal: u64, text: &str) -> Value {
    say(ordinal, "assistant", text)
}

fn key(id: &str) -> String {
    format!("codex:{id}")
}

fn keys(items: &Value) -> Vec<String> {
    items.as_array().unwrap().iter().map(|i| i["key"].as_str().or(i.as_str()).unwrap().to_string()).collect()
}

fn state(e: &Engine, id: &str) -> State {
    e.index.session(&key(id)).unwrap().unwrap().state
}

/// The conversation as it's shown, one text per message.
fn texts(e: &Engine, id: &str) -> Vec<String> {
    e.transcript(&key(id), None).unwrap().1.into_iter().map(|t| t.text).collect()
}

/// However archiving is asked for, a conversation stays while a fork that stays
/// goes on from it, and it says why.
#[test]
fn what_a_newer_fork_needs_stays() {
    let pc = Pc::new();
    let a = pc.thread(1, A, "parent", 90);
    pc.fork(2, F, A, "fork", 10);
    let reason = "A newer fork still needs this conversation";
    let held = |v: &Value| {
        assert_eq!((keys(&v["archived"]), keys(&v["skipped"])), (vec![], vec![key(A)]), "{v}");
        assert_eq!((&v["skipped"][0]["code"], &v["skipped"][0]["reason"]), (&json!(NEEDED), &json!(reason)));
    };
    held(&pc.json(&["archive", "--dry-run"]));
    held(&pc.json(&["archive", "--dry-run", A]));
    assert!(pc.run(&["archive", "--dry-run", A]).contains(reason));

    let mut e = pc.engine();
    held(&pc.json(&["archive", "--yes", A]));
    let can = pc.json(&["sessions", "--can-archive"]);
    assert_eq!((can["total"].as_u64(), keys(&can["skipped"])), (Some(0), vec![key(A)]), "{can}");
    // Asked of the engine directly, with nothing picked before.
    let rep = e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap();
    assert!(rep.archived.is_empty() && rep.skipped[0].code == NEEDED && rep.failed.is_empty(), "{rep:?}");
    // By an AI tool, once approved.
    e.index.add_request("r1", "archive", &json!({"keys": [key(A)], "named": true}).to_string(), "").unwrap();
    assert!(hibernut::mcp::execute_request(&mut e, "r1").unwrap().contains(reason));
    // In the background.
    e.cfg.auto_archive_days = Some(30);
    e.cfg.save(&e.paths).unwrap();
    let out = e.run_scheduled(false, &no_progress).unwrap();
    assert!(out["errors"].is_null() && out["archive"].is_null(), "{out}");
    let o = e.overview().unwrap();
    assert_eq!((o.archivable, o.archivable_held), (0, 1));
    assert!(a.exists());
    assert_eq!(state(&e, A), State::Local);
}

/// A fork of a fork: all of them go, forks first, and come back with the newest.
#[test]
fn forks_and_what_they_need_go_and_come_back_together() {
    let pc = Pc::new();
    let files = [pc.thread(1, Z, "root", 90), pc.fork(2, A, Z, "middle", 80), pc.fork(3, F, A, "leaf", 70)];
    let before: Vec<_> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();

    // The middle one can't go alone, nor with its parent.
    for some in [vec![key(A)], vec![key(Z), key(A)]] {
        let rep = e.archive(&some, ArchiveMode::Keep, false, &no_progress).unwrap();
        assert!(rep.archived.is_empty() && rep.skipped.len() == some.len(), "{rep:?}");
    }
    let rep = e.archive(&[key(Z), key(A), key(F)], ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(rep.archived, [key(F), key(A), key(Z)], "{rep:?}");
    assert!(files.iter().all(|f| !f.exists()));

    let plan = e.restore(&key(F), &RestoreOpts { dry_run: true, ..Default::default() }).unwrap();
    let also = |r: &hibernut::engine::RestoreReport| r.also_restored.iter().map(|a| a.key.clone()).collect::<Vec<_>>();
    assert_eq!(also(&plan), [key(Z), key(A)]);
    assert!(files.iter().all(|f| !f.exists()));

    let v = pc.json(&["restore", F]);
    assert_eq!(keys(&v["also_restored"]), [key(Z), key(A)], "{v}");
    assert_eq!(files.iter().map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>(), before);
    for id in [Z, A, F] {
        assert_eq!(state(&e, id), State::Local);
        assert!(e.protected_until(&key(id)).is_some());
    }

    // The fork is here and only what it needs is away.
    std::fs::remove_file(&files[0]).unwrap();
    e.scan(&no_progress).unwrap();
    assert_eq!(state(&e, Z), State::Gone);
    let rep = e.wake(&key(F), None, false).unwrap();
    assert!(rep.already_local && also(&rep) == [key(Z)], "{rep:?}");
    assert!(rep.also_text().unwrap().contains("“root first”"));
    assert_eq!(std::fs::read(&files[0]).unwrap(), before[0]);
    // All here: nothing else to say.
    assert!(pc.json(&["restore", F])["also_restored"].as_array().unwrap().is_empty());
}

/// With a limit the fork may be past it. Then the next one in line goes.
#[test]
fn a_limit_doesnt_part_a_fork_from_what_it_needs() {
    let pc = Pc::new();
    let long = "x".repeat(4000);
    pc.rollout(1, A, &[meta(0, A, None), user(1, "parent"), ai(2, &long)], 90);
    pc.fork(2, F, A, "fork", 80);
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    let pick = |limit| {
        let p = e.select_archive(&ArchiveSelect { idle_ms: Some(30 * 86_400_000), sort_size: true, limit, ..Default::default() }).unwrap();
        (p.keys(), p.total, p.skipped.len())
    };
    assert_eq!(pick(None), (vec![key(A), key(F)], 2, 0));
    assert_eq!(pick(Some(1)), (vec![key(F)], 2, 0));
}

/// Forked while it was being archived: the original stays.
#[test]
fn a_fork_made_meanwhile_counts() {
    let pc = Pc::new();
    let a = pc.thread(1, A, "parent", 90);
    let mut e = pc.engine();
    let rep = e
        .archive(&[key(A)], ArchiveMode::Keep, false, &|stage: &str, _: usize, _: usize, _: &str| {
            if stage == "verify" {
                pc.fork(2, F, A, "fork", 0);
            }
        })
        .unwrap();
    assert!(rep.archived.is_empty() && rep.skipped[0].code == NEEDED, "{rep:?}");
    assert!(a.exists());
}

/// Deleting can't be undone, so there a fork that is put away counts too.
#[test]
fn what_a_fork_needs_isnt_deleted() {
    let pc = Pc::new();
    let a = pc.thread(1, A, "parent", 90);
    // The fork goes on from a later file of A.
    let v = pc.rollout(2, &format!("{A}_{V1}"), &[meta(3, A, Some((A, 3))), user(4, "edited"), ai(5, "done")], 90);
    pc.fork(3, F, V1, "fork", 80);
    let mut e = pc.engine();
    let refused = |e: &mut Engine| {
        let rep = e.delete(&[key(A)], &no_progress).unwrap();
        assert!(rep.deleted.is_empty() && rep.skipped_other[0].1.contains("fork still needs"), "{rep:?}");
    };
    refused(&mut e);
    assert!(a.exists() && v.exists());
    assert_eq!(e.archive(&[key(F)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(F)]);
    refused(&mut e);
    assert_eq!(e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(A)]);
    refused(&mut e);
    // Restoring finds it by the later file as well.
    let rep = e.restore(&key(F), &RestoreOpts::default()).unwrap();
    assert_eq!(rep.also_restored[0].key, key(A));
    assert!(a.exists() && v.exists());
    let rep = e.delete(&[key(A), key(F)], &no_progress).unwrap();
    assert_eq!(rep.deleted, [key(F), key(A)], "{rep:?}");
}

/// After an earlier prompt was edited, a thread reads as one conversation:
/// without what was taken back, and the same from disk and from a backup.
#[test]
fn an_edited_thread_reads_as_one() {
    let pc = Pc::new();
    let a = pc.rollout(1, A, &[meta(0, A, None), user(1, "alpha question"), ai(2, "alpha answer"), user(3, "omega withdrawn"), ai(4, "omega answer")], 90);
    pc.rollout(2, &format!("{A}_{V1}"), &[meta(3, A, Some((A, 3))), user(4, "beta question"), ai(5, "beta answer"), user(6, "psi withdrawn")], 90);
    let newest = pc.rollout(3, &format!("{A}_{V2}"), &[meta(6, A, Some((V1, 6))), user(7, "gamma question"), ai(8, "gamma answer")], 90);
    // Codex compresses files it no longer writes to.
    let zst = a.with_extension("jsonl.zst");
    std::fs::write(&zst, zstd::encode_all(&std::fs::read(&a).unwrap()[..], 3).unwrap()).unwrap();
    std::fs::remove_file(&a).unwrap();
    std::fs::File::options().write(true).open(&zst).unwrap().set_modified(SystemTime::now() - Duration::from_secs(90 * 86_400)).unwrap();

    let whole = ["alpha question", "alpha answer", "beta question", "beta answer", "gamma question", "gamma answer"];
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    let row = e.index.session(&key(A)).unwrap().unwrap();
    assert_eq!((row.meta.title.as_str(), row.meta.last_reply.as_str(), row.meta.turns, row.files), ("alpha question", "gamma answer", 3, 3));
    assert_eq!(texts(&e, A), whole);
    let hits = |e: &Engine, q: &str| e.index.list_sessions(&Filter { query: Some(q.into()), ..Default::default() }).unwrap().1;
    assert_eq!(["alpha", "beta", "gamma", "omega", "psi with"].map(|q| hits(&e, q)), [1, 1, 1, 0, 0]);
    // Messages have the same numbers everywhere.
    let md = pc.run(&["export", A]);
    assert!(md.contains("**You** · #5\n\ngamma question") && !md.contains("withdrawn"), "{md}");
    assert!(!md.contains("Continues from"), "it goes on from itself");

    assert_eq!(e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(A)]);
    assert!(!zst.exists() && !newest.exists());
    assert_eq!(texts(&e, A), whole);
    assert_eq!(e.restore(&key(A), &RestoreOpts::default()).unwrap().path, newest.to_string_lossy());
}

/// Two edits from the same place, and a file that is missing.
#[test]
fn an_edited_thread_with_loose_ends() {
    let pc = Pc::new();
    let a = pc.thread(1, A, "parent", 90);
    pc.rollout(2, &format!("{A}_{V1}"), &[meta(3, A, Some((A, 3))), user(4, "one way")], 90);
    pc.rollout(3, &format!("{A}_{V2}"), &[meta(3, A, Some((A, 3))), user(4, "another way")], 90);
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    assert_eq!(texts(&e, A), ["parent first", "done", "another way"], "the newest counts");
    std::fs::remove_file(&a).unwrap();
    e.scan(&no_progress).unwrap();
    assert_eq!(texts(&e, A), ["one way\n\nanother way"], "all there is, in order");
}

/// A fork starts where it left its parent, and says whose conversation that was.
#[test]
fn a_fork_says_what_it_continues() {
    let pc = Pc::new();
    pc.thread(1, A, "parent", 90);
    pc.fork(2, F, A, "fork", 80);
    let mut e = pc.engine();
    e.scan(&no_progress).unwrap();
    let line = format!("Continues from “parent first” ({A})");
    let check = || {
        for cmd in ["show", "export"] {
            let out = pc.run(&[cmd, F]);
            assert_eq!(out.matches(&line).count(), 1, "{out}");
            assert!(out.contains("fork first") && !out.contains("parent second"), "{out}");
            assert!(!pc.run(&[cmd, A]).contains("Continues from"));
        }
        let brief = pc.run(&["export", F, "--brief"]);
        assert!(brief.contains(&format!("\n- {line}\n")), "{brief}");
    };
    check();
    e.archive(&[key(A), key(F)], ArchiveMode::Keep, false, &no_progress).unwrap();
    assert_eq!(state(&e, F), State::Archived);
    check();
    let read = hibernut::mcp::call(&mut e, "read_session", &json!({"id": F})).unwrap();
    assert!(read.contains(&line) && read.contains("fork first"), "{read}");
    // Its parent's text isn't found twice.
    assert_eq!(e.index.list_sessions(&Filter { query: Some("parent first".into()), ..Default::default() }).unwrap().1, 1);
}

/// A copy of an edited thread points to its own files, not the original's.
#[test]
fn a_copy_of_an_edited_thread_stands_alone() {
    let pc = Pc::new();
    pc.thread(1, A, "parent", 90);
    pc.rollout(2, &format!("{A}_{V1}"), &[meta(3, A, Some((A, 3))), user(4, "edited"), ai(5, "done"), user(6, "more")], 90);
    pc.rollout(3, &format!("{A}_{V2}"), &[meta(6, A, Some((V1, 6))), user(7, "again")], 90);
    let mut e = pc.engine();
    e.backup(None, "manual", &no_progress).unwrap();
    let copy = e.restore(&key(A), &RestoreOpts { as_new: true, ..Default::default() }).unwrap();
    assert_eq!(copy.files, 3);
    e.scan(&no_progress).unwrap();
    assert_eq!(texts(&e, &copy.session_id), ["parent first", "done", "edited", "done", "again"]);
    for f in walkdir::WalkDir::new(pc.base.join("codex")).into_iter().flatten().filter(|f| f.path().to_string_lossy().contains(&copy.session_id)) {
        let text = std::fs::read_to_string(f.path()).unwrap() + &f.path().to_string_lossy();
        assert!([A, V1, V2].iter().all(|id| !text.contains(id)), "{text}");
    }
    // So the original can go without it.
    age_all(&pc);
    assert_eq!(e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(A)]);
}

fn age_all(pc: &Pc) {
    for f in walkdir::WalkDir::new(pc.base.join("codex")).into_iter().flatten().filter(|f| f.file_type().is_file()) {
        std::fs::File::options().write(true).open(f.path()).unwrap().set_modified(SystemTime::now() - Duration::from_secs(90 * 86_400)).unwrap();
    }
}

/// Tokens of every file of a thread count towards the thread, each request once,
/// also those of turns that were taken back.
#[test]
fn an_edited_threads_tokens_are_its_own() {
    let pc = Pc::new();
    let usage = |n: u64| json!({"input_tokens":n,"cached_input_tokens":0,"output_tokens":1,"total_tokens":n + 1});
    let record = |o: u64, id: &str, n: u64| json!({"timestamp":"2026-09-01T00:00:05Z","ordinal":o,"type":"token_usage_record","payload":{"response_id":id,"model":"gpt-6.2-sol","usage":usage(n)}});
    let count = |o: u64, total: u64, last: u64| {
        json!({"timestamp":"2026-09-01T00:00:06Z","ordinal":o,"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":usage(total),"last_token_usage":usage(last)}}})
    };
    pc.rollout(1, A, &[meta(0, A, None), user(1, "one"), ai(2, "a"), record(3, "r1", 100), count(4, 100, 100), user(5, "two"), ai(6, "b"), record(7, "r2", 200), count(8, 300, 200)], 90);
    pc.rollout(
        2,
        &format!("{A}_{V1}"),
        // Codex says again how much there was before it asks for more.
        &[meta(5, A, Some((A, 5))), user(6, "two, edited"), count(7, 100, 100), ai(8, "c"), record(9, "r3", 400), count(10, 500, 400)],
        90,
    );
    let mut e = pc.engine();
    e.scan_usage(&no_progress).unwrap();
    let total = |s: Option<&str>| {
        let t = report(&e.index, Range::All, None, s, hibernut::util::now_ms()).unwrap().total;
        (t.calls, t.input, t.output)
    };
    assert_eq!(total(None), (3, 700, 3));
    assert_eq!(total(Some(&key(A))), (3, 700, 3));

    // Read before the later file was known to be A's: put right.
    let wrong = format!("{}_{V1}", key(A));
    e.index.conn.execute("UPDATE usage_events SET session=?1 WHERE input=400", [&wrong]).unwrap();
    e.index.kv_set("usage_version", "1").unwrap();
    e.scan_usage(&no_progress).unwrap();
    let total = |s: &str| report(&e.index, Range::All, None, Some(s), hibernut::util::now_ms()).unwrap().total.calls;
    assert_eq!((total(&key(A)), total(&wrong)), (3, 0));
}

// ------------------------------------------------ folders that can't be read

#[cfg(unix)]
fn chmod(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Moves a rollout to the folder of another day.
#[cfg(unix)]
fn to_day(pc: &Pc, file: &Path, day: &str) -> PathBuf {
    let to = pc.base.join("codex/sessions/2026/09").join(day).join(file.file_name().unwrap());
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(file, &to).unwrap();
    to
}

/// Only some of the files of a thread can be read: it isn't taken for the whole
/// one, while others are archived as usual.
#[test]
#[cfg(unix)]
fn a_part_of_a_thread_is_not_the_thread() {
    // The newer file is away, and the older one; with the index as it was, and
    // made again meanwhile.
    for (hidden, anew) in [("02", false), ("01", false), ("02", true), ("01", true)] {
        let pc = Pc::new();
        let first = pc.thread(1, A, "first", 90);
        let second = pc.rollout(2, &format!("{A}_{V1}"), &[meta(3, A, Some((A, 3))), user(4, "second edited"), ai(5, "ok")], 90);
        let second = to_day(&pc, &second, "02");
        let other = to_day(&pc, &pc.thread(3, Z, "other", 90), "03");
        let mut e = pc.engine();
        e.backup(None, "manual", &no_progress).unwrap();
        let whole = ["first first", "done", "second edited", "ok"];
        assert_eq!(texts(&e, A), whole);

        let dir = pc.base.join("codex/sessions/2026/09").join(hidden);
        chmod(&dir, 0o000);
        if std::fs::read_dir(&dir).is_ok() {
            return; // root may read everything
        }
        if anew {
            drop(e);
            std::fs::remove_file(pc.paths().index_db()).unwrap();
            e = pc.engine();
        }
        e.scan(&no_progress).unwrap();
        let backed_up = e.backup(None, "manual", &no_progress).unwrap();
        let read = e.transcript(&key(A), None).map(|t| t.1.into_iter().map(|t| t.text).collect::<Vec<_>>());
        let sel = ArchiveSelect { idle_ms: Some(30 * 86_400_000), ..Default::default() };
        let rep = e.archive_selected(&sel, ArchiveMode::Keep, false, &no_progress).unwrap();
        let deleted = e.delete(&[key(A)], &no_progress).unwrap();
        chmod(&dir, 0o755);

        assert_eq!(backed_up.snapshots, 0);
        // Its backup has all of it.
        assert_eq!(read.unwrap(), whole, "{hidden} {anew}");
        assert!(rep.failed.iter().any(|f| f.key == key(A) && f.reason.contains("can't be read")), "{rep:?}");
        // With a new index nobody knows whether a fork in there needs it.
        assert_eq!(rep.archived, if anew { vec![] } else { vec![key(Z)] }, "{rep:?}");
        assert_eq!(other.exists(), anew);
        assert!(deleted.deleted.is_empty() && deleted.skipped_other[0].1.contains("can't be read"), "{deleted:?}");
        assert!(first.exists() && second.exists());
        assert_eq!((state(&e, A), e.index.session(&key(A)).unwrap().unwrap().files), (State::Local, 2));
        e.scan(&no_progress).unwrap();
        assert_eq!(texts(&e, A), whole);
        let rep = e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap();
        assert_eq!(rep.archived, [key(A)], "{rep:?}");
        assert!(!first.exists() && !second.exists());
    }
}

/// Without a backup there is no whole conversation to show, and it says why.
#[test]
#[cfg(unix)]
fn a_part_of_a_thread_isnt_shown_as_all_of_it() {
    for hidden in ["01", "02"] {
        let pc = Pc::new();
        pc.thread(1, A, "first", 90);
        let second = pc.rollout(2, &format!("{A}_{V1}"), &[meta(3, A, Some((A, 3))), user(4, "second edited"), ai(5, "ok")], 90);
        to_day(&pc, &second, "02");
        let mut e = pc.engine();
        e.scan(&no_progress).unwrap();
        let dir = pc.base.join("codex/sessions/2026/09").join(hidden);
        chmod(&dir, 0o000);
        if std::fs::read_dir(&dir).is_ok() {
            return; // root may read everything
        }
        let (shown, brief) = (e.transcript(&key(A), None), e.brief(&key(A)));
        chmod(&dir, 0o755);
        for err in [shown.map(|_| ()).unwrap_err(), brief.map(|_| ()).unwrap_err()] {
            assert!(err.to_string().contains("folder can't be read (permission denied)"), "{hidden}: {err}");
        }
        assert_eq!(texts(&e, A).len(), 4);
    }
}

/// A fork that was archived needs nothing here any more, also while some folder
/// can't be read.
#[test]
#[cfg(unix)]
fn an_archived_fork_holds_nothing_back() {
    let pc = Pc::new();
    pc.thread(1, A, "parent", 90);
    to_day(&pc, &pc.fork(2, F, A, "fork", 80), "02");
    let other = to_day(&pc, &pc.thread(3, Z, "other", 90), "03");
    let mut e = pc.engine();
    assert_eq!(e.archive(&[key(F)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(F)]);
    chmod(other.parent().unwrap(), 0o000);
    let rep = e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress);
    chmod(other.parent().unwrap(), 0o755);
    assert_eq!(rep.unwrap().archived, [key(A)]);
}

/// The index is made again while the folder of a fork can't be read: what it
/// goes on from still stays.
#[test]
#[cfg(unix)]
fn a_fork_out_of_sight_still_counts() {
    for saved in [true, false] {
        // Never backed up, backed up, or archived once and here again.
        for before in ["", "backup", "archive"] {
            let pc = Pc::new();
            let a = pc.thread(1, A, "parent", 90);
            let f = to_day(&pc, &pc.fork(2, F, A, "fork", 80), "02");
            let dir = f.parent().unwrap().to_path_buf();
            let mut e = pc.engine();
            e.scan(&no_progress).unwrap();
            match before {
                "" => {}
                "backup" => _ = e.backup(None, "manual", &no_progress).unwrap(),
                _ => {
                    assert_eq!(e.archive(&[key(F)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(F)]);
                    e.wake(&key(F), None, false).unwrap();
                }
            }
            chmod(&dir, 0o000);
            if std::fs::read_dir(&dir).is_ok() {
                return; // root may read everything
            }
            e.index.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
            let page: u64 = e.index.conn.query_row("SELECT rootpage FROM sqlite_schema WHERE name='sessions'", [], |r| r.get(0)).unwrap();
            drop(e);
            // Its notes can be read, or nothing at all.
            let mut db = std::fs::read(pc.paths().index_db()).unwrap();
            let at = if saved { (page as usize - 1) * 4096 } else { 0 };
            db[at..at + 100].fill(0xa5);
            std::fs::write(pc.paths().index_db(), db).unwrap();

            let mut e = Engine::open_at(pc.paths()).or_else(|x| Engine::mended(&pc.paths(), &x).and_then(|_| Engine::open_at(pc.paths()))).unwrap();
            for _ in 0..2 {
                e.scan(&no_progress).unwrap();
            }
            assert!(e.overview().unwrap().index_rebuilt.is_some_and(|r| r.damaged));
            e.confirm_recovery_key().unwrap();
            let rep = e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap();
            let deleted = e.delete(&[key(A)], &no_progress).unwrap();
            chmod(&dir, 0o755);
            assert!(rep.archived.is_empty(), "{saved} {before} {rep:?}");
            if saved {
                assert_eq!(rep.skipped[0].code, NEEDED);
            } else {
                assert!(rep.failed[0].reason.contains("can't be read"), "{rep:?}");
            }
            assert!(deleted.deleted.is_empty(), "{saved} {before}");
            assert!(a.exists());
            // Once it can be read there is no doubt any more.
            let rep = e.delete(&[key(F)], &no_progress).unwrap();
            assert_eq!(rep.deleted, [key(F)], "{rep:?}");
            assert_eq!(e.archive(&[key(A)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(A)]);
        }
    }
}

/// A fork comes back although what it goes on from can't be read right now: it
/// is here all the same.
#[test]
#[cfg(unix)]
fn a_fork_is_restored_beside_a_parent_that_cant_be_read() {
    // With the index as it was, and made again meanwhile.
    for anew in [false, true] {
        let pc = Pc::new();
        let a = to_day(&pc, &pc.thread(1, A, "alpha", 90), "02");
        let f = pc.fork(2, F, A, "fork", 80);
        let mut e = pc.engine();
        e.backup(None, "manual", &no_progress).unwrap();
        assert_eq!(e.archive(&[key(F)], ArchiveMode::Keep, false, &no_progress).unwrap().archived, [key(F)]);
        let dir = a.parent().unwrap();
        chmod(dir, 0o000);
        if std::fs::read_dir(dir).is_ok() {
            return; // root may read everything
        }
        if anew {
            drop(e);
            std::fs::remove_file(pc.paths().index_db()).unwrap();
            e = pc.engine();
        }
        let rep = e.wake(&key(F), None, false);
        chmod(dir, 0o755);
        let rep = rep.unwrap();
        assert!(rep.verified && rep.also_restored.is_empty(), "{rep:?}");
        assert!(f.exists() && a.exists());
    }
}
