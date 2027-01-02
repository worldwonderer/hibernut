//! What the background scheduler is doing, for whoever asks (CLI, web UI).
//!
//! The scheduler runs in one process (`hibernut daemon`, the desktop app) and
//! is asked about from others, so it leaves a small note in the data folder
//! every few seconds. A file, not the index: the note must also get out while
//! a long backup has the index busy.

use crate::config::{Config, Paths};
use crate::util::now_ms;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A note older than this was left by a scheduler that is gone.
pub const FRESH_MS: i64 = 90_000;

/// Paused in settings.
pub const PAUSED: &str = "paused";
/// Nothing to back up or archive, or neither is switched on.
pub const NOTHING_TO_DO: &str = "nothing_to_do";
/// No background process is running.
pub const NO_SCHEDULER: &str = "no_scheduler";
/// Something else is running (a manual job, a scan).
pub const WAITING_FOR_JOB: &str = "waiting_for_job";
/// The user hasn't chosen yet what happens to old sessions.
pub const ONBOARDING: &str = "onboarding";
/// Old sessions wait until the user has saved the recovery key.
pub const RECOVERY_KEY: &str = "recovery_key_unconfirmed";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Heartbeat {
    pub at: i64,
    pub pid: u32,
    /// Its own job is running right now.
    pub working: bool,
    pub reason: String,
    pub next_check: i64,
    pub last_success: i64,
    pub last_error: String,
    /// The same one by one: a problem may have any separator in it.
    pub last_problems: Vec<String>,
    pub last_error_at: i64,
}

fn file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("scheduler.json")
}

impl Heartbeat {
    pub fn load(paths: &Paths) -> Heartbeat {
        std::fs::read(file(paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Say "still here". Failing to is no reason to stop working.
    pub fn beat(&mut self, paths: &Paths) {
        self.at = now_ms();
        self.pid = std::process::id();
        if let Ok(b) = serde_json::to_vec(self) {
            let _ = crate::util::write_atomic(&file(paths), &b);
        }
    }

    fn alive(&self, now: i64) -> bool {
        // The clock may have been set back.
        (now - self.at).abs() <= FRESH_MS && crate::lock::pid_alive(self.pid)
    }

    /// Take in how a check ended, from what `Engine::run_scheduled` returned.
    pub fn finished(&mut self, result: &serde_json::Value, error: &str) {
        let problems = problems(result, error);
        self.working = false;
        self.reason = String::new();
        if problems.is_empty() {
            self.last_success = now_ms();
            self.last_error.clear();
            self.last_problems.clear();
            self.last_error_at = 0;
            let did = |step: &str, field: &str| result[step][field].as_u64().unwrap_or(0) > 0;
            let archived = result["archive"]["archived"].as_array().is_some_and(|a| !a.is_empty());
            if result["archive_skipped"] == RECOVERY_KEY {
                self.reason = RECOVERY_KEY.into();
            } else if !did("backup", "snapshots") && !archived {
                self.reason = NOTHING_TO_DO.into();
            }
        } else {
            self.last_error = problems.join(crate::i18n::s("；", "; "));
            self.last_problems = problems;
            self.last_error_at = now_ms();
        }
    }
}

/// What went wrong in a check: steps that failed, sessions that couldn't be
/// archived, backup locations that couldn't be reached.
pub fn problems(result: &serde_json::Value, error: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut add = |s: &str| {
        if !s.is_empty() && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    };
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    for e in list(&result["errors"]) {
        add(e["error"].as_str().unwrap_or_default());
    }
    if result["errors"].is_null() {
        add(error);
    }
    let synced = list(&result["sync"]);
    for r in &synced {
        if let Some(why) = r["error"].as_str() {
            add(&format!("{}: {why}", r["destination"].as_str().unwrap_or_default()));
        }
    }
    for f in list(&result["archive"]["failed"]) {
        let reason = f["reason"].as_str().unwrap_or_default();
        // Sessions that stayed because of a backup location repeat its error.
        if !synced.iter().any(|r| r["error"].as_str().is_some_and(|why| reason.contains(why))) {
            add(reason);
        }
    }
    for f in list(&result["backup"]["failed"]) {
        add(f[1].as_str().unwrap_or_default());
    }
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct SchedulerStatus {
    pub configured_interval_min: u64,
    /// A background process is alive and doing its rounds.
    pub running: bool,
    /// Its own check is in progress.
    pub working: bool,
    pub last_success: Option<i64>,
    pub last_error: Option<String>,
    pub last_problems: Vec<String>,
    pub last_error_at: Option<i64>,
    pub next_check: Option<i64>,
    /// Why nothing happens, if so: one of the constants above.
    pub reason: Option<String>,
}

/// Is there anything switched on for it to do?
pub fn has_work(cfg: &Config) -> bool {
    (cfg.auto_backup && !cfg.destinations.is_empty()) || (cfg.auto_archive_days.is_some() && !cfg.onboarding_pending())
}

pub fn status(paths: &Paths, cfg: &Config) -> SchedulerStatus {
    let hb = Heartbeat::load(paths);
    let running = hb.alive(now_ms());
    let reason = if !running {
        NO_SCHEDULER
    } else if cfg.paused {
        PAUSED
    } else if cfg.onboarding_pending() && cfg.auto_archive_days.is_some() {
        ONBOARDING
    } else if !has_work(cfg) {
        NOTHING_TO_DO
    } else {
        // What was noted before a setting changed may not hold any more.
        Some(hb.reason.as_str()).filter(|r| matches!(*r, WAITING_FOR_JOB | NOTHING_TO_DO) || *r == RECOVERY_KEY && !cfg.recovery_key_saved).unwrap_or_default()
    };
    let some = |t: i64| Some(t).filter(|t| *t > 0);
    // Without work no check clears what the last one ran into, e.g. with a
    // location that has been removed since.
    let failed = has_work(cfg) && !hb.last_error.is_empty();
    SchedulerStatus {
        configured_interval_min: cfg.backup_interval_min.max(1),
        running,
        working: running && hb.working,
        last_success: some(hb.last_success),
        last_error: Some(hb.last_error).filter(|_| failed),
        last_problems: if failed { hb.last_problems } else { vec![] },
        last_error_at: some(hb.last_error_at).filter(|_| failed),
        next_check: some(hb.next_check).filter(|_| running && !cfg.paused && has_work(cfg)),
        reason: Some(reason.to_string()).filter(|r| !r.is_empty()),
    }
}

/// One line for `hibernut status`.
pub fn status_line(st: &SchedulerStatus) -> String {
    use crate::i18n::s;
    let every = st.configured_interval_min;
    let head = match st.reason.as_deref() {
        Some(NO_SCHEDULER) => {
            return s(
                "后台未运行，不会自动备份或归档（打开桌面应用，或运行 hibernut service install）",
                "Not running in the background, so nothing is backed up or archived automatically (open the desktop app, or run hibernut service install)",
            )
            .into()
        }
        Some(PAUSED) => return s("已暂停", "Paused").into(),
        Some(ONBOARDING) => s("后台运行中，等你选择如何归档旧会话（运行 hibernut init）", "Running; waiting for you to choose how old sessions are archived (run hibernut init)").to_string(),
        Some(RECOVERY_KEY) => s("后台运行中，保存恢复密钥后才会自动归档（运行 hibernut key export <文件>）", "Running; archiving waits until you save the recovery key (run hibernut key export <file>)").to_string(),
        Some(WAITING_FOR_JOB) => s("后台运行中，正在等另一项任务结束", "Running; waiting for another task to finish").to_string(),
        _ if st.working => s("后台运行中，正在检查", "Running; checking now").to_string(),
        _ => crate::t!("后台运行中，每 {every} 分钟检查一次", "Running; checks every {every} min"),
    };
    let last = match (&st.last_error, st.last_success) {
        (Some(e), _) => crate::t!(" · 上次出错：{e}", " · last problem: {e}"),
        (None, Some(t)) => crate::t!(" · 上次成功 {}", " · last success {}", crate::util::ago(t)),
        _ => String::new(),
    };
    head + &last
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn setup() -> (tempfile::TempDir, Paths, Config) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths { config_file: tmp.path().join("config.toml"), data_dir: tmp.path().join("data") };
        let cfg = Config { onboarding_done: true, ..Config::default() };
        (tmp, paths, cfg)
    }

    #[test]
    fn says_running_only_while_it_is() {
        let (_tmp, paths, mut cfg) = setup();
        let st = status(&paths, &cfg);
        assert!(!st.running && st.reason.as_deref() == Some(NO_SCHEDULER) && st.next_check.is_none());

        let mut hb = Heartbeat { next_check: now_ms() + 60_000, ..Default::default() };
        hb.beat(&paths);
        let st = status(&paths, &cfg);
        assert!(st.running && st.reason.is_none() && st.next_check.is_some());

        // The location it complains about was the only one and is removed.
        hb.finished(&json!({"sync": [{"destination": "nas", "error": "gone"}]}), "");
        hb.beat(&paths);
        let st = status(&paths, &cfg);
        assert!(st.last_error.as_deref() == Some("nas: gone") && st.last_problems == ["nas: gone"] && st.last_error_at.is_some());
        let st = status(&paths, &Config { auto_archive_days: None, ..cfg.clone() });
        assert!(st.last_error.is_none() && st.last_problems.is_empty() && st.last_error_at.is_none());

        cfg.paused = true;
        let st = status(&paths, &cfg);
        assert!(st.running && st.reason.as_deref() == Some(PAUSED) && st.next_check.is_none());
        cfg.paused = false;
        cfg.onboarding_done = false;
        assert_eq!(status(&paths, &cfg).reason.as_deref(), Some(ONBOARDING));
        cfg.set_key("auto-archive", "off").unwrap();
        assert_eq!(status(&paths, &cfg).reason.as_deref(), Some(NOTHING_TO_DO));

        // Left behind by one that was killed long ago.
        cfg.set_key("auto-archive", "on").unwrap();
        hb.at = now_ms() - FRESH_MS - 1_000;
        std::fs::write(file(&paths), serde_json::to_vec(&hb).unwrap()).unwrap();
        assert_eq!(status(&paths, &cfg).reason.as_deref(), Some(NO_SCHEDULER));
    }

    #[test]
    fn problems_are_kept_until_a_check_goes_well() {
        let mut hb = Heartbeat::default();
        hb.finished(&json!({"backup": {"snapshots": 2, "failed": []}, "sync": [{"destination": "nas", "error": "gone"}]}), "");
        assert!(hb.last_success == 0 && hb.last_error == "nas: gone");
        hb.finished(&json!({"errors": [{"step": "backup", "error": "full"}], "archive": {"archived": [], "failed": [{"reason": "full"}]}}), "full");
        assert_eq!(hb.last_error, "full", "each problem once");
        hb.finished(&json!({"archive": {"archived": [], "failed": [{"reason": "Sync to nas failed: gone"}]}, "sync": [{"destination": "nas", "error": "gone"}]}), "");
        assert_eq!(hb.last_error, "nas: gone", "the same problem in other words");
        hb.finished(&json!({"errors": [{"step": "backup", "error": "full; really"}], "sync": [{"destination": "nas", "error": "gone; look"}]}), "");
        assert_eq!(hb.last_problems, ["full; really", "nas: gone; look"]);
        hb.finished(&json!(null), "boom");
        assert_eq!(hb.last_error, "boom");
        hb.finished(&json!({"backup": {"snapshots": 0, "failed": []}, "sync": [{"destination": "nas", "error": null}]}), "");
        assert!(hb.last_success > 0 && hb.last_error.is_empty() && hb.last_problems.is_empty() && hb.reason == NOTHING_TO_DO);
        hb.finished(&json!({"archive": {"archived": ["a"], "failed": []}}), "");
        assert!(hb.reason.is_empty());
        hb.finished(&json!({"backup": {"snapshots": 1, "failed": []}, "archive_skipped": "recovery_key_unconfirmed"}), "");
        assert!(hb.last_error.is_empty() && hb.reason == RECOVERY_KEY);
    }
}
