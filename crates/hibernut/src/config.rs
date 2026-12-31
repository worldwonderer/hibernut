//! Settings and file locations.
//!
//! Settings and data live in the platform's usual place (see `Paths::resolve`),
//! or under `$HIBERNUT_HOME/{config.toml,data}` when that variable is set
//! (handy for tests and portable installs).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Result<Self> {
        if let Ok(h) = std::env::var("HIBERNUT_HOME") {
            let h = PathBuf::from(h);
            return Ok(Paths { config_file: h.join("config.toml"), data_dir: h.join("data") });
        }
        let home = dirs::home_dir().with_context(|| crate::t!("找不到用户主目录", "Can't find the home folder"))?;
        // macOS: ~/Library/Application Support/hibernut; Windows: %LOCALAPPDATA%\hibernut
        // (never the roaming profile); Linux: the XDG folders.
        if cfg!(any(target_os = "macos", windows)) {
            let dir = dirs::data_local_dir().unwrap_or(home).join("hibernut");
            return Ok(Paths { config_file: dir.join("config.toml"), data_dir: dir });
        }
        let config = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
        let data = dirs::data_local_dir().unwrap_or_else(|| home.join(".local/share"));
        Ok(Paths { config_file: config.join("hibernut/config.toml"), data_dir: data.join("hibernut") })
    }
    pub fn index_db(&self) -> PathBuf {
        self.data_dir.join("index.db")
    }
    /// What the last scan remembers of the session folders, see `agents::names`.
    pub fn folders_file(&self) -> PathBuf {
        self.data_dir.join("folders")
    }
    pub fn identity_file(&self) -> PathBuf {
        self.data_dir.join("identity.txt")
    }
    /// This computer's copy of the key wrapped with the backup passphrase.
    pub fn wrapped_key_file(&self) -> PathBuf {
        self.data_dir.join(crate::store::WRAPPED_KEY_FILE)
    }
    pub fn store_dir(&self) -> PathBuf {
        self.data_dir.join("store")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.data_dir.join("hibernut.lock")
    }
    pub fn models_dir(&self) -> PathBuf {
        if let Some(dir) = crate::memory::scoped_model_dir_for(&self.data_dir) {
            return dir;
        }
        if let Some(dir) = std::env::var_os("HIBERNUT_MODEL_DIR") {
            if !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
        self.data_dir.join("models")
    }
}

/// Policy for automatic & 1-click session archiving.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PutAwayMode {
    /// Offload encrypted to backup freeing 100% local space when a backup destination is set; compress locally otherwise.
    #[default]
    Auto,
    /// Always keep an offline compressed copy on this computer, even when synced to backup.
    Local,
}

impl PutAwayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PutAwayMode::Auto => "auto",
            PutAwayMode::Local => "local",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(PutAwayMode::Auto),
            "local" => Some(PutAwayMode::Local),
            _ => None,
        }
    }
}

fn deserialize_auto_archive_days<'de, D>(deserializer: D) -> std::result::Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Option::<u32>::deserialize(deserializer)?;
    Ok(v.filter(|&d| d > 0))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Stable id of this computer, generated on first run.
    pub device_id: String,
    /// Friendly name shown in the UI ("这台 MacBook Pro").
    pub device_name: String,
    /// Back up new sessions automatically (daemon / desktop app).
    pub auto_backup: bool,
    /// Minutes between automatic backups.
    pub backup_interval_min: u64,
    /// Sessions not modified for this many days count as old.
    pub old_after_days: u32,
    /// Automatically put away sessions not modified for this many days (`None` = off).
    /// TOML omits `None` on save, so field-level `#[serde(default)]` preserves `None` on reload.
    #[serde(default, deserialize_with = "deserialize_auto_archive_days")]
    pub auto_archive_days: Option<u32>,
    /// Where archived sessions live: "auto" (default: free local space when backup is set, else compress locally) or "local" (keep local offline copy).
    #[serde(default)]
    pub put_away_mode: PutAwayMode,
    /// Whether the user has chosen how old sessions are archived (first-run question, `hibernut init`,
    /// or setting auto-archive). Until then the default above is only a suggestion.
    #[serde(default)]
    pub onboarding_done: bool,
    /// Sessions modified within this many minutes count as "in use" and are never archived.
    pub in_use_minutes: u64,
    /// zstd level for packs (1-19). 9 = balanced.
    pub compression_level: i32,
    pub retention: Retention,
    pub agents: AgentSettings,
    pub ai: AiSettings,
    pub web: WebSettings,
    /// Extra backup destinations (cloud). The local store is always on.
    pub destinations: Vec<Destination>,
    /// Friendly labels for account ids, e.g. {"claude:3fa1…" = "Claude Max 个人账号"}.
    pub account_labels: BTreeMap<String, String>,
    /// Pause automatic work (set from the tray / settings).
    pub paused: bool,
    /// The user has confirmed that the recovery key is saved. Nothing is
    /// archived before that. For the current key: another one resets it.
    pub recovery_key_saved: bool,
    pub language: String,
    /// Look for a new version once a day (asks GitHub for the latest release).
    pub check_updates: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Retention {
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentSettings {
    pub claude: bool,
    pub codex: bool,
    pub agy: bool,
    /// Override locations (otherwise ~/.claude/projects, ~/.codex, ~/.gemini/antigravity-cli and ~/.gemini/antigravity).
    /// The first two are filled in once they are found, see `agents::remember_folders`.
    pub claude_dir: Option<PathBuf>,
    pub codex_dir: Option<PathBuf>,
    pub agy_cli_dir: Option<PathBuf>,
    pub agy_ide_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    /// Allow AI agents (over MCP) to search and read sessions.
    pub enabled: bool,
    /// Mask API keys, tokens and passwords before handing text to an AI.
    pub mask_secrets: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSettings {
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    /// Short name, e.g. "gdrive", "webdav", "nas".
    pub name: String,
    #[serde(flatten)]
    pub kind: DestinationKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum DestinationKind {
    /// Another folder (external disk, NAS mount, Dropbox/iCloud/Syncthing folder).
    Folder { path: PathBuf },
    /// WebDAV server (any provider; URL of the folder to write into).
    Webdav { endpoint: String, username: String, password: String, root: String },
    /// S3-compatible: AWS, R2, 腾讯云 COS, 阿里云 OSS, MinIO…
    S3 {
        endpoint: String,
        bucket: String,
        region: String,
        access_key_id: String,
        secret_access_key: String,
        root: String,
    },
    /// Google Drive (drive.file scope: only sees files hibernut created).
    Gdrive { refresh_token: String, client_id: String, client_secret: String, root: String },
}

impl DestinationKind {
    /// Reached over the network by hibernut itself.
    pub fn is_cloud(&self) -> bool {
        !matches!(self, DestinationKind::Folder { .. })
    }
}

impl Default for Retention {
    fn default() -> Self {
        Retention { daily: 7, weekly: 4, monthly: 12 }
    }
}

impl Default for AiSettings {
    fn default() -> Self {
        AiSettings { enabled: true, mask_secrets: true }
    }
}

impl Default for WebSettings {
    fn default() -> Self {
        WebSettings { port: 7878 }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            device_id: String::new(),
            device_name: String::new(),
            auto_backup: true,
            backup_interval_min: 10,
            old_after_days: 30,
            auto_archive_days: Some(30),
            put_away_mode: PutAwayMode::Auto,
            onboarding_done: false,
            in_use_minutes: 30,
            compression_level: 9,
            retention: Retention::default(),
            agents: AgentSettings { claude: true, codex: true, agy: true, ..Default::default() },
            ai: AiSettings::default(),
            web: WebSettings::default(),
            destinations: vec![],
            account_labels: BTreeMap::new(),
            paused: false,
            recovery_key_saved: false,
            language: "auto".into(),
            check_updates: true,
        }
    }
}

impl Config {
    /// Load the config, creating it (with a new device id) on first run.
    pub fn load_or_init(paths: &Paths) -> Result<Config> {
        let mut cfg = if paths.config_file.exists() {
            let text = std::fs::read_to_string(&paths.config_file)
                .with_context(|| crate::t!("读取配置失败：{}", "Couldn't read settings: {}", paths.config_file.display()))?;
            toml::from_str::<Config>(&text).with_context(|| crate::t!("配置文件格式有误，请检查后重试：{}", "Settings file is invalid — check its format: {}", paths.config_file.display()))?
        } else {
            Config::default()
        };
        let mut dirty = !paths.config_file.exists();
        if cfg.device_id.is_empty() {
            cfg.device_id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
            dirty = true;
        }
        if cfg.device_name.is_empty() {
            cfg.device_name = default_device_name();
            dirty = true;
        }
        if dirty {
            cfg.save(paths)?;
        }
        Ok(cfg)
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        // Settings may hold cloud credentials: `write_atomic` makes it private.
        crate::util::write_atomic(&paths.config_file, text.as_bytes())?;
        Ok(())
    }

    /// Nobody has said yet what should happen to old sessions, so nothing may
    /// be archived automatically. A backup location is no answer to that:
    /// backing up leaves the originals where they are.
    pub fn onboarding_pending(&self) -> bool {
        !self.onboarding_done
    }

    /// Set a setting from a JSON value (supports bool, number, null, and string).
    pub fn set_value(&mut self, key: &str, value: &serde_json::Value) -> Result<()> {
        match key {
            "auto-archive" | "auto_archive" | "auto_archive_days" => match value {
                serde_json::Value::Null | serde_json::Value::Bool(false) => {
                    self.auto_archive_days = None;
                    self.onboarding_done = true;
                    Ok(())
                }
                serde_json::Value::Bool(true) => {
                    self.auto_archive_days = Some(self.old_after_days.max(1));
                    self.onboarding_done = true;
                    Ok(())
                }
                serde_json::Value::Number(n) => {
                    let d = n
                        .as_i64()
                        .ok_or_else(|| anyhow::anyhow!("{}", crate::t!("用天数，例如 30", "Use a number of days, e.g. 30")))?;
                    if d <= 0 {
                        self.auto_archive_days = None;
                    } else {
                        let d = u32::try_from(d)
                            .map_err(|_| anyhow::anyhow!("{}", crate::t!("天数超出范围", "Number of days out of range")))?;
                        self.auto_archive_days = Some(d);
                        self.old_after_days = d;
                    }
                    self.onboarding_done = true;
                    Ok(())
                }
                serde_json::Value::String(s) => self.set_key(key, s),
                _ => anyhow::bail!("{}", crate::t!("无效的自动归档设置", "Invalid auto-archive value")),
            },
            _ => match value {
                serde_json::Value::String(s) => self.set_key(key, s),
                serde_json::Value::Bool(b) => self.set_key(key, if *b { "true" } else { "false" }),
                serde_json::Value::Number(n) => self.set_key(key, &n.to_string()),
                serde_json::Value::Null => self.set_key(key, "off"),
                _ => anyhow::bail!("{}", crate::t!("无效的设置值", "Invalid setting value")),
            },
        }
    }

    /// Set a setting by dotted key (used by `hibernut settings set` and the web UI).
    pub fn set_key(&mut self, key: &str, value: &str) -> Result<()> {
        let b = || -> Result<bool> {
            match value.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" | "1" => Ok(true),
                "off" | "false" | "no" | "0" => Ok(false),
                _ if value.trim() == "开" => Ok(true),
                _ if value.trim() == "关" => Ok(false),
                _ => anyhow::bail!("{}", crate::t!("请用 on 或 off", "Use on or off")),
            }
        };
        match key {
            "device-name" | "device_name" => self.device_name = value.to_string(),
            "auto-backup" | "auto_backup" => self.auto_backup = b()?,
            "backup-interval" | "backup_interval" | "backup_interval_min" => {
                self.backup_interval_min = value
                    .trim()
                    .parse::<u64>()
                    .map(|m| m.max(1))
                    .or_else(|_| crate::util::parse_duration_ms(value).map(|ms| (ms / 60_000).max(1) as u64))?;
            }
            "old-after" | "old_after" | "old_after_days" => {
                let d = value.trim().trim_end_matches('d').parse::<u32>().map_err(|_| anyhow::anyhow!("{}", crate::t!("用天数，例如 30", "Use a number of days, e.g. 30")))?.max(1);
                self.old_after_days = d;
                if self.auto_archive_days.is_some() {
                    self.auto_archive_days = Some(d);
                }
            }
            "auto-archive" | "auto_archive" | "auto_archive_days" => {
                let trimmed = value.trim();
                self.auto_archive_days = match trimmed.to_ascii_lowercase().as_str() {
                    "" | "0" | "0d" | "null" | "none" | "off" | "manual" | "false" => None,
                    "on" | "true" | "yes" => Some(self.old_after_days.max(1)),
                    _ if trimmed == "关" => None,
                    _ if trimmed == "开" => Some(self.old_after_days.max(1)),
                    _ => {
                        if let Ok(d) = trimmed.parse::<u32>() {
                            if d == 0 {
                                None
                            } else {
                                self.old_after_days = d;
                                Some(d)
                            }
                        } else {
                            let d = (crate::util::parse_duration_ms(trimmed)? / 86_400_000).clamp(1, u32::MAX as i64) as u32;
                            self.old_after_days = d;
                            Some(d)
                        }
                    }
                };
                self.onboarding_done = true;
            }
            "put-away-mode" | "put_away_mode" => {
                self.put_away_mode = PutAwayMode::parse(value)
                    .ok_or_else(|| anyhow::anyhow!("{}", crate::t!("可选 auto 或 local", "Choose auto or local")))?;
            }
            "onboarding-done" | "onboarding_done" => self.onboarding_done = b()?,
            "compression" | "compression_level" => {
                self.compression_level = match value {
                    "fast" => 3,
                    "balanced" => 9,
                    "max" => 19,
                    v => v.parse::<i32>()?.clamp(1, 22),
                }
            }
            "retention" => {
                // e.g. "7,4,12"
                let parts: Vec<u32> = value.split(',').map(|p| p.trim().parse()).collect::<Result<_, _>>()?;
                anyhow::ensure!(parts.len() == 3, "{}", crate::t!("格式：日,周,月，例如 7,4,12", "Format: daily,weekly,monthly, e.g. 7,4,12"));
                self.retention = Retention { daily: parts[0], weekly: parts[1], monthly: parts[2] };
            }
            "ai" | "ai.enabled" => self.ai.enabled = b()?,
            "ai-mask" | "ai.mask_secrets" => self.ai.mask_secrets = b()?,
            "agent.claude" => self.agents.claude = b()?,
            "agent.codex" => self.agents.codex = b()?,
            "agent.agy" => self.agents.agy = b()?,
            "claude-dir" | "codex-dir" => {
                let dir = match value.trim() {
                    "" | "auto" => None,
                    v => {
                        let p = std::path::absolute(v)?;
                        anyhow::ensure!(p.is_dir(), "{}", crate::t!("没有这个文件夹：{}", "No such folder: {}", p.display()));
                        Some(p)
                    }
                };
                *if key == "claude-dir" { &mut self.agents.claude_dir } else { &mut self.agents.codex_dir } = dir;
                // "auto" means as found from here, not from wherever hibernut runs next.
                crate::agents::remember_folders(self);
            }
            "web-port" | "web.port" => self.web.port = value.parse()?,
            "paused" => self.paused = b()?,
            "language" => self.language = value.to_string(),
            "check-updates" | "check_updates" => self.check_updates = b()?,
            _ => anyhow::bail!(
                "{}",
                crate::t!(
                    "未知设置：{key}。可用：device-name auto-backup backup-interval old-after auto-archive put-away-mode onboarding-done compression retention ai ai-mask agent.claude agent.codex agent.agy claude-dir codex-dir web-port paused language check-updates",
                    "Unknown setting: {key}. Available: device-name auto-backup backup-interval old-after auto-archive put-away-mode onboarding-done compression retention ai ai-mask agent.claude agent.codex agent.agy claude-dir codex-dir web-port paused language check-updates"
                )
            ),
        }
        Ok(())
    }
}

fn default_device_name() -> String {
    let host = hostname::get().ok().and_then(|h| h.into_string().ok()).unwrap_or_else(|| crate::t!("这台电脑", "This computer"));
    host.trim_end_matches(".local").replace('-', " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_set_keys() {
        let mut c = Config::default();
        assert_eq!(c.old_after_days, 30);
        assert_eq!(c.auto_archive_days, Some(30));
        assert_eq!(c.put_away_mode, PutAwayMode::Auto);
        assert!(!c.onboarding_done);

        c.set_key("auto-archive", "7d").unwrap();
        assert_eq!(c.auto_archive_days, Some(7));
        assert_eq!(c.old_after_days, 7);
        c.set_key("auto-archive", "off").unwrap();
        assert_eq!(c.auto_archive_days, None);
        c.set_value("auto_archive_days", &json!(true)).unwrap();
        assert_eq!(c.auto_archive_days, Some(7));
        c.set_value("auto_archive_days", &json!(0)).unwrap();
        assert_eq!(c.auto_archive_days, None);
        c.set_value("auto_archive_days", &json!(14)).unwrap();
        assert_eq!(c.auto_archive_days, Some(14));
        assert_eq!(c.old_after_days, 14);
        c.set_value("auto_archive_days", &json!(null)).unwrap();
        assert_eq!(c.auto_archive_days, None);

        c.set_value("put_away_mode", &json!("local")).unwrap();
        assert_eq!(c.put_away_mode, PutAwayMode::Local);
        c.set_key("put-away-mode", "auto").unwrap();
        assert_eq!(c.put_away_mode, PutAwayMode::Auto);
        assert!(c.set_key("put-away-mode", "keep").is_err());
        c.set_value("onboarding_done", &json!(true)).unwrap();
        assert!(c.onboarding_done);

        c.set_key("retention", "3,2,1").unwrap();
        assert_eq!(c.retention.monthly, 1);
        assert!(c.set_key("nope", "1").is_err());
    }

    #[test]
    fn roundtrip_and_auto_archive_off_persistence() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths { config_file: tmp.path().join("config.toml"), data_dir: tmp.path().join("data") };
        let mut c = Config::load_or_init(&paths).unwrap();
        assert_eq!(c.old_after_days, 30);
        assert_eq!(c.auto_archive_days, Some(30));

        // Turning auto_archive_days OFF (None) must persist as None across save & reload.
        c.auto_archive_days = None;
        c.destinations.push(Destination {
            name: "nas".into(),
            kind: DestinationKind::Folder { path: "/mnt/nas".into() },
        });
        c.save(&paths).unwrap();
        let back = Config::load_or_init(&paths).unwrap();
        assert_eq!(back.auto_archive_days, None);
        assert_eq!(back.destinations.len(), 1);

        // Turning auto_archive_days back ON persists the new day count cleanly.
        let mut reenabled = back;
        reenabled.auto_archive_days = Some(14);
        reenabled.save(&paths).unwrap();
        let back2 = Config::load_or_init(&paths).unwrap();
        assert_eq!(back2.auto_archive_days, Some(14));
    }
}
