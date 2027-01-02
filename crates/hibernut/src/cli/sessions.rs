//! Commands that list, archive, restore, back up and sync sessions, and what
//! they print. With `--json`, stdout holds one JSON value, also when it fails;
//! progress and messages for people go to stderr.

use super::{agent_mark, confirm, confirm_recovery_key, en_sessions, en_sessions_u64, only_the_user, parse_agent, progress, resolve_version, state_tag};
use crate::agents::AgentKind;
use crate::archive::{self, sync_problems};
use crate::crypto::KeyError;
use crate::engine::{ArchiveItem, ArchiveMode, ArchiveReport, ArchiveSelect, Engine, PathGone, RestoreOpts, RestoreReport, ShortIds, SyncReport};
use crate::i18n::s;
use crate::index::{Filter, SessionRow, State};
use crate::t;
use crate::util::{ago, human_bytes, parse_duration_ms};
use anyhow::{Context, Result};
use serde_json::{json, Value};

/// The command did what it could and has printed a full report, but something
/// in it failed. Only the exit code and a line on stderr are left to do.
#[derive(Debug)]
pub struct Partly(pub String);

impl std::fmt::Display for Partly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Partly {}

/// What `--json` prints when a command fails altogether.
pub fn error_json(e: &anyhow::Error) -> Value {
    match e.downcast_ref::<PathGone>() {
        Some(g) => json!({"error": g.to_string(), "code": "path_gone", "project": g.project}),
        None => json!({"error": format!("{e:#}"), "code": archive::code_of(e)}),
    }
}

fn print_json(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

/// Exit code of a command that may have worked only in part.
fn outcome(problems: &[String]) -> Result<()> {
    if problems.is_empty() {
        return Ok(());
    }
    Err(Partly(problems.join("\n  ")).into())
}

/// `error` of a report: null when all went well.
fn problem_json(problems: &[String]) -> Value {
    if problems.is_empty() { Value::Null } else { json!(problems.join("\n")) }
}

/// How wide the column of ids has to be.
fn id_width(ids: &ShortIds, rows: &[SessionRow]) -> usize {
    rows.iter().map(|r| ids.of(&r.session_id).len()).max().unwrap_or(0).max(9)
}

fn legend(rows: &[SessionRow]) {
    let mut kinds: Vec<AgentKind> = rows.iter().map(|r| r.agent).collect();
    kinds.sort();
    kinds.dedup();
    if !kinds.is_empty() {
        println!("\n{}", kinds.iter().map(|k| format!("{} {}", agent_mark(*k), k.name())).collect::<Vec<_>>().join(" · "));
    }
}

/// A computer by id, start of its id, or name.
fn device_id(e: &Engine, needle: String) -> Result<String> {
    let all = e.index.devices()?;
    let found = all.iter().find(|d| d.0 == needle || d.1.eq_ignore_ascii_case(&needle)).or_else(|| all.iter().find(|d| needle.len() >= 4 && d.0.starts_with(&needle)));
    found.map(|d| d.0.clone()).with_context(|| t!("没有这台电脑：{needle}。运行 `hibernut devices` 查看", "No such computer: {needle}. Run `hibernut devices` to list them"))
}

fn text(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.trim().is_empty())
}

// ---------------------------------------------------------------- backup, sync

pub fn backup(as_json: bool) -> Result<()> {
    let mut e = Engine::open()?;
    e.require_destination()?;
    let rep = e.backup(None, "manual", &progress)?;
    if !as_json {
        let snap_noun = en_sessions(rep.snapshots);
        println!(
            "{}",
            t!(
                "✓ 备份完成：{} 个会话有变化，新增 {}，压缩加密后 {}",
                "✓ Backed up {} changed {snap_noun}: {} new, {} compressed & encrypted",
                rep.snapshots,
                human_bytes(rep.new_bytes),
                human_bytes(rep.stored_bytes)
            )
        );
        for (k, err) in &rep.failed {
            println!("{}", t!("  ✗ {k}：{err}", "  ✗ {k}: {err}"));
        }
    }
    let mut problems: Vec<String> = rep.failed.iter().map(|(k, err)| t!("{k} 没有备份：{err}", "{k} wasn't backed up: {err}")).collect();
    // The report on what was backed up must come out even if this fails.
    let (sync, bad) = sync_all(&mut e);
    problems.extend(bad);
    if as_json {
        let mut v = serde_json::to_value(&rep)?;
        v["sync"] = json!(sync);
        v["error"] = problem_json(&problems);
        print_json(&v)?;
    } else {
        print_sync(&sync);
    }
    outcome(&problems)
}

/// Sync with every destination; what went wrong, as sentences.
fn sync_all(e: &mut Engine) -> (Vec<SyncReport>, Vec<String>) {
    if e.cfg.destinations.is_empty() {
        return (vec![], vec![]);
    }
    match e.sync_fully(&progress) {
        Ok(reps) => {
            let bad = sync_problems(&reps);
            (reps, bad)
        }
        Err(err) => (vec![], vec![format!("{err:#}")]),
    }
}

fn print_sync(reps: &[SyncReport]) {
    for r in reps {
        let versions = if r.imported_snapshots == 1 { "version" } else { "versions" };
        match &r.error {
            Some(err) => println!("{}", t!("  ✗ {}：{err}", "  ✗ {}: {err}", r.destination)),
            None => println!(
                "{}",
                t!(
                    "  ✓ {}：上传 {} 个（{}），获取 {} 个版本",
                    "  ✓ {}: uploaded {} ({}), fetched {} {versions}",
                    r.destination,
                    r.uploaded,
                    human_bytes(r.uploaded_bytes),
                    r.imported_snapshots
                )
            ),
        }
        if r.damaged > 0 {
            println!("    {}", crate::engine::damaged_text(r.damaged));
        }
        if r.newer > 0 {
            println!("    {}", crate::engine::newer_text(r.newer));
        }
    }
}

/// Sync, say how it went, and fail if any destination did.
pub fn sync_print(e: &mut Engine) -> Result<()> {
    let (reps, bad) = sync_all(e);
    print_sync(&reps);
    outcome(&bad)
}

pub fn sync(as_json: bool) -> Result<()> {
    let mut e = Engine::open()?;
    if as_json {
        let (reps, bad) = sync_all(&mut e);
        print_json(&json!({"sync": reps, "error": problem_json(&bad)}))?;
        return outcome(&bad);
    }
    if e.cfg.destinations.is_empty() {
        println!(
            "{}",
            s(
                "还没有添加备份位置。用 `hibernut dest add folder <路径>` 添加。",
                "No backup locations yet. Add one with `hibernut dest add folder <path>`."
            )
        );
        return Ok(());
    }
    sync_print(&mut e)
}

pub fn devices(as_json: bool) -> Result<()> {
    let e = Engine::open()?;
    let all = e.index.devices()?;
    if as_json {
        let items: Vec<Value> =
            all.into_iter().map(|(id, name, os, updated, n)| json!({"this": id == e.cfg.device_id, "id": id, "name": name, "os": os, "updated": updated, "sessions": n})).collect();
        return print_json(&json!({"items": items}));
    }
    for (id, name, os, updated, n) in all {
        let me = if id == e.cfg.device_id { s("（这台）", " (this one)") } else { "" };
        let noun = en_sessions_u64(n);
        println!("{}", t!("{name}{me}  {os}  {n} 个会话  {}", "{name}{me}  {os}  {n} {noun}  {}", ago(updated)));
    }
    Ok(())
}

// -------------------------------------------------------------------- listing

/// Filters that `sessions` and `archive` share, so both mean the same by them.
#[derive(Default)]
pub struct Pick {
    pub agent: Option<String>,
    pub device: Option<String>,
    pub account: Option<String>,
    pub query: Option<String>,
    pub limit: Option<usize>,
    pub by_size: bool,
}

impl Pick {
    fn select(self, e: &Engine, idle_ms: Option<i64>) -> Result<ArchiveSelect> {
        Ok(ArchiveSelect {
            agent: self.agent.as_deref().map(parse_agent).transpose()?,
            device: text(self.device).map(|d| device_id(e, d)).transpose()?,
            account: text(self.account),
            query: text(self.query),
            idle_ms,
            limit: self.limit,
            sort_size: self.by_size,
            ..Default::default()
        })
    }
}

/// How many sessions a listing shows on screen unless told otherwise.
const SCREEN: usize = 30;

pub fn sessions(mut pick: Pick, archived: bool, can_archive: bool, all: bool, as_json: bool) -> Result<()> {
    let mut e = Engine::open()?;
    e.scan(&progress)?;
    // A script gets everything unless it asks for less; a screen a page.
    if pick.limit.is_none() && !all && !as_json {
        pick.limit = Some(SCREEN);
    }
    let idle = e.default_idle_ms();
    let sel = pick.select(&e, Some(idle))?;
    let mut held = None;
    let (rows, total) = if can_archive {
        let p = e.select_archive(&sel)?;
        held = Some((p.skipped_in_use, p.skipped_grace, p.skipped));
        (p.candidates, p.total)
    } else {
        let f = Filter {
            agent: sel.agent,
            states: if archived { vec![State::Archived, State::Moved, State::Gone, State::Remote] } else { vec![] },
            device: sel.device,
            account: sel.account,
            query: sel.query,
            limit: sel.limit,
            sort_size: sel.sort_size,
            ..Default::default()
        };
        let (mut rows, total) = e.index.list_sessions(&f)?;
        e.mark_protected(&mut rows)?;
        (rows, total)
    };
    let rows: Vec<_> = rows.into_iter().map(|r| r.masked()).collect();
    if as_json {
        let mut v = json!({"total": total, "items": rows});
        if let Some((in_use, grace, other)) = held {
            v["skipped_in_use"] = json!(in_use);
            v["skipped_grace"] = json!(grace);
            v["skipped"] = json!(other);
        }
        return print_json(&v);
    }
    if rows.is_empty() {
        println!("{}", s("没有会话。", "No sessions."));
    }
    let ids = e.short_ids()?;
    let w = id_width(&ids, &rows);
    for r in &rows {
        println!(
            "{:<w$} {} {} {:>9}  {} {}",
            ids.of(&r.session_id),
            agent_mark(r.agent),
            crate::util::fit(&r.meta.title, 40),
            human_bytes(r.size),
            crate::util::fit(&ago(r.mtime), 14),
            state_tag(&e, r)
        );
    }
    legend(&rows);
    if total > rows.len() {
        println!("{}", t!("显示 {} 个，共 {total} 个。加 --all 查看全部。", "Showing {} of {total}. Add --all to see every one.", rows.len()));
    }
    if let Some((in_use, grace, other)) = held {
        print_skipped(&ids, in_use.iter().chain(&grace).chain(&other));
    }
    Ok(())
}

pub fn search(words: &[String], limit: usize, as_json: bool) -> Result<()> {
    let q = words.join(" ");
    let mut e = Engine::open()?;
    e.scan(&progress)?;
    let f = Filter { query: Some(q.clone()), limit: Some(limit), ..Default::default() };
    let (mut rows, total) = e.index.list_sessions(&f)?;
    rows = rows.into_iter().map(|r| r.masked()).collect();
    if as_json {
        e.mark_protected(&mut rows)?;
        let mut items = vec![];
        for r in &rows {
            let mut v = serde_json::to_value(r)?;
            v["snippet"] = json!(e.index.snippet(&r.key, &q)?);
            items.push(v);
        }
        return print_json(&json!({"total": total, "items": items}));
    }
    let total_noun = en_sessions(total);
    println!("{}", t!("找到 {total} 个会话", "Found {total} {total_noun}"));
    let ids = e.short_ids()?;
    let w = id_width(&ids, &rows);
    for r in &rows {
        println!("{:<w$} {} {} {}", ids.of(&r.session_id), agent_mark(r.agent), crate::util::fit(&r.meta.title, 50), ago(r.mtime));
        let snip = e.index.snippet(&r.key, &q)?;
        if !snip.is_empty() {
            println!("    …{snip}…");
        }
    }
    legend(&rows);
    Ok(())
}

// -------------------------------------------------------------------- archive

pub struct ArchiveArgs {
    pub ids: Vec<String>,
    pub older_than: Option<String>,
    pub pick: Pick,
    pub move_away: bool,
    pub hibernated: bool,
    pub dry_run: bool,
    pub yes: bool,
    pub json: bool,
}

fn print_skipped<'a>(ids: &ShortIds, items: impl Iterator<Item = &'a ArchiveItem>) {
    for i in items {
        let name = format!("{} {}", ids.of(&i.id), crate::util::short(&i.title, 40));
        let name = name.trim_end();
        match i.protected_until {
            Some(until) => {
                let min = ((until - crate::util::now_ms()) / 60_000).max(0) + 1;
                println!("{}", t!("  跳过（刚恢复，{min} 分钟内不归档）：{name}", "  Skipped (just restored, left alone for {min} min): {name}"));
            }
            None if i.code == archive::IN_USE => println!("{}", t!("  跳过（正在使用）：{name}", "  Skipped (in use): {name}")),
            None => println!("{}", t!("  跳过 {name}：{}", "  Skipped {name}: {}", i.reason)),
        }
    }
}

pub fn archive(a: ArchiveArgs) -> Result<()> {
    let mut e = Engine::open()?;
    let mode = if a.move_away { ArchiveMode::Move } else { e.effective_put_away_mode() };
    let older = a.older_than.as_deref().map(parse_duration_ms).transpose()?;
    e.scan(&progress)?;
    let mut held: Vec<ArchiveItem> = vec![];
    // Naming a session is enough; its age only matters if that was given too.
    let idle = older.or(a.ids.is_empty().then(|| e.default_idle_ms()));
    let named = a.hibernated || !a.ids.is_empty();
    let keys = if a.hibernated {
        e.hibernated_keys()?
    } else {
        let mut sel = a.pick.select(&e, idle)?;
        sel.ids = Some(a.ids).filter(|i| !i.is_empty());
        let picked = e.select_archive(&sel)?;
        let keys = picked.keys();
        held.extend(picked.skipped_in_use.into_iter().chain(picked.skipped_grace).chain(picked.skipped));
        keys
    };
    let mut plan = e.archive_scanned(&keys, mode, true, &progress)?;
    let n = plan.archived.len();
    // What the plan can't promise: moving needs every location to be there.
    let away = if mode == ArchiveMode::Move { e.not_connected()? } else { vec![] };
    let ids = e.short_ids()?;
    if !a.json {
        let noun = en_sessions(n);
        if n == 0 {
            println!("{}", s("没有待归档的会话。", "No old sessions ready to archive."));
        } else if plan.freed > 0 {
            let freed = human_bytes(plan.freed);
            println!("{}", t!("将归档 {n} 个会话，预计释放 {freed}。", "Will archive {n} {noun}, freeing ~{freed}."));
        } else {
            println!("{}", t!("将归档 {n} 个会话。", "Will archive {n} {noun}."));
        }
        print_skipped(&ids, held.iter().chain(plan.not_archived()));
        if n > 0 && !away.is_empty() {
            let away = away.join(s("、", ", "));
            println!("{}", t!("  现在连不上 {away}，连接后才能归档到那里。", "  {away} can't be reached now. Connect it first, or nothing can be archived there."));
        }
        if a.dry_run {
            let rows: Vec<SessionRow> = plan.archived.iter().filter_map(|k| e.index.session(k).ok().flatten()).collect();
            let w = id_width(&ids, &rows);
            for r in &rows {
                println!("  {:<w$} {} {} {:>9}  {}", ids.of(&r.session_id), agent_mark(r.agent), crate::util::fit(&r.meta.title, 40), human_bytes(r.size), ago(r.mtime));
            }
            legend(&rows);
        }
    }
    if a.dry_run || n == 0 {
        held.into_iter().for_each(|i| plan.add(i));
        if a.json {
            print_archive_json(&e, &plan, &[], &[], Some(&away))?;
        }
        return Ok(());
    }
    let ask = s("会先压缩/备份并校验，确认完整后才移除原文件。继续？", "Sessions will be verified before originals are removed. Continue?");
    only_the_user(false)?;
    if !a.yes && !confirm(ask)? {
        return if a.json { Err(archive::why("cancelled", s("已取消", "Cancelled"))) } else { Ok(()) };
    }
    if e.check_recovery_key(&plan.archived).is_err() && !confirm_recovery_key(&mut e)? {
        return if a.json { Err(KeyError::RecoveryKeyUnconfirmed.into()) } else { Ok(()) };
    }
    let mut rep = if named {
        e.archive(&plan.archived, mode, false, &progress)?
    } else {
        // The question may have been answered much later: one that was restored
        // or used since stays.
        let sel = ArchiveSelect { ids: Some(plan.archived.clone()), batch: true, idle_ms: idle, ..Default::default() };
        e.archive_selected(&sel, mode, false, &progress)?
    };
    let (sync, bad) = sync_all(&mut e);
    let mut problems: Vec<String> = rep.failed.iter().map(|f| t!("{} 没有归档：{}", "{} wasn't archived: {}", ids.of(&f.id), f.reason)).collect();
    problems.extend(bad.into_iter().filter(|b| !rep.failed.iter().any(|f| f.reason == *b)));
    if a.json {
        // The dry run lists these too.
        held.into_iter().chain(plan.skipped_in_use).chain(plan.skipped).for_each(|i| rep.add(i));
        print_archive_json(&e, &rep, &sync, &problems, None)?;
        return outcome(&problems);
    }
    let n = rep.archived.len();
    let noun = en_sessions(n);
    if n == 0 {
        println!("{}", s("✗ 没有归档任何会话，原文件都还在。", "✗ Nothing was archived. The originals are all still here."));
    } else if rep.freed > 0 {
        let freed = human_bytes(rep.freed);
        println!("{}", t!("✓ 已归档 {n} 个会话，释放 {freed}", "✓ Archived {n} {noun}, freeing {freed}"));
    } else {
        println!("{}", t!("✓ 已归档 {n} 个会话（已校验并归档）", "✓ Archived {n} {noun} (verified & stored in archive)"));
    }
    if n > 0 && mode == ArchiveMode::Keep {
        let at = crate::util::tilde(&e.paths.store_dir());
        println!("{}", t!("  压缩存在 {at}，随时用 hibernut restore <id> 恢复", "  Compressed in {at}; restore anytime with hibernut restore <id>"));
    } else if n > 0 {
        println!("{}", s("  已安全存入备份位置，随时用 hibernut restore <id> 恢复", "  Stored in your backup location; restore anytime with hibernut restore <id>"));
    }
    for f in &rep.failed {
        let name = format!("{} {}", ids.of(&f.id), crate::util::short(&f.title, 40));
        println!("{}", t!("  ✗ {name}：{}", "  ✗ {name}: {}", f.reason));
    }
    print_skipped(&ids, rep.skipped_in_use.iter().chain(&rep.skipped_grace).chain(&rep.skipped));
    print_sync(&sync);
    outcome(&problems)
}

fn print_archive_json(e: &Engine, rep: &ArchiveReport, sync: &[SyncReport], problems: &[String], away: Option<&[String]>) -> Result<()> {
    let mut v = serde_json::to_value(rep)?;
    if let Some(away) = away {
        v["not_connected"] = json!(away);
    }
    v["items"] = json!(e.archive_rows(&rep.archived, rep.mode)?);
    v["destination"] = json!(e.archive_place(rep.mode));
    v["sync"] = json!(sync);
    v["error"] = problem_json(problems);
    print_json(&v)
}

// -------------------------------------------------------------------- restore

#[derive(Default)]
pub struct RestoreArgs {
    pub id: String,
    pub version: Option<String>,
    pub as_new: bool,
    pub map: Option<String>,
    pub project_dir: Option<String>,
    pub force: bool,
    pub dry_run: bool,
    pub json: bool,
}

/// A folder as typed: `~` and relative paths are taken from here, not from
/// where a restored session would look.
pub fn folder_arg(p: &str) -> Result<String> {
    let p = p.trim();
    let full = match p.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => dirs::home_dir().map(|h| h.join(rest.trim_start_matches(['/', '\\']))).unwrap_or_else(|| p.into()),
        _ => std::path::absolute(p)?,
    };
    Ok(full.to_string_lossy().into_owned())
}

pub fn restore(a: RestoreArgs) -> Result<()> {
    let map = match &a.map {
        Some(m) => {
            let (from, to) = m.split_once('=').filter(|(from, to)| !from.trim().is_empty() && !to.trim().is_empty()).context(s("--map 的格式是 旧路径=新路径", "--map takes OLD_PATH=NEW_PATH"))?;
            Some((from.trim().to_string(), folder_arg(to)?))
        }
        None => None,
    };
    let project_dir = text(a.project_dir).map(|d| folder_arg(&d)).transpose()?;
    let mut e = Engine::open()?;
    let row = e.resolve_new(&a.id, &progress)?;
    // Never backed up: there is nothing to restore from, and no need to.
    let only_here = row.state == State::Local && row.snapshot.is_empty();
    let plan = if only_here && a.dry_run && !a.as_new && map.is_none() { e.already_here(&row, project_dir.as_deref())? } else { None };
    let rep = if let Some(here) = plan.filter(|_| a.version.is_none()) {
        here.planned()
    } else if only_here && a.version.is_none() && !a.as_new && map.is_none() && !a.dry_run {
        e.wake(&row.key, project_dir.as_deref(), a.force)?
    } else {
        let snapshot = a.version.map(|v| resolve_version(&e, &row, &v)).transpose()?;
        e.restore(&row.key, &RestoreOpts { snapshot, map, project_dir, as_new: a.as_new, force: a.force, dry_run: a.dry_run })?
    };
    print_restored(&rep, a.json)
}

/// The older, hidden name of `restore`, which skips what is here already.
pub fn wake(id: &str, project_dir: Option<String>, force: bool, as_json: bool) -> Result<()> {
    let project_dir = text(project_dir).map(|d| folder_arg(&d)).transpose()?;
    let mut e = Engine::open()?;
    e.scan(&progress)?;
    let row = e.resolve(id)?;
    let rep = e.wake(&row.key, project_dir.as_deref(), force)?;
    print_restored(&rep, as_json)
}

fn print_restored(rep: &RestoreReport, as_json: bool) -> Result<()> {
    if as_json {
        let mut v = serde_json::to_value(rep)?;
        v["error"] = Value::Null;
        return print_json(&v);
    }
    let fnoun = if rep.files == 1 { "file" } else { "files" };
    let (title, size) = (crate::util::short(&rep.title, 60), human_bytes(rep.bytes));
    if rep.dry_run {
        println!(
            "{}",
            t!("将写入 {} 个文件（{size}），{} 个已是最新。", "Would restore {} {fnoun} ({size}), {} already up to date.", rep.files, rep.skipped_same)
        );
    } else if rep.files == 0 {
        println!("{}", t!("✓ 「{title}」处于活跃状态（{}）", "✓ “{title}” is already active ({})", rep.agent.name()));
    } else {
        println!("{}", t!("✓ 已恢复「{title}」：{} 个文件，{size}", "✓ Restored “{title}”: {} {fnoun}, {size}", rep.files));
        if rep.verified {
            println!("{}", t!("  已逐字节校验：{}", "  Verified byte for byte: {}", crate::util::tilde(std::path::Path::new(&rep.path))));
        }
    }
    if let Some(also) = rep.also_text() {
        println!("  {also}");
    }
    if let Some(cmd) = &rep.resume {
        println!("{}", t!("  {}：{cmd}", "  {}: {cmd}", crate::agents::resume_label()));
    }
    if let Some(days) = rep.cleanup_days {
        println!("{}", t!("  请尽快继续：Claude Code 会删除超过 {days} 天未修改的会话。已归档的副本会保留。", "  Continue it soon: Claude Code deletes sessions unused for {days} days. The archived copy stays."));
    }
    Ok(())
}
