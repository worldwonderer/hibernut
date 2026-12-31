//! Update check and self-update.
//!
//! The check asks GitHub for the latest release (once a day at most, or when
//! asked). Updating downloads the right file for how hibernut was installed,
//! checks it against the release's SHA256SUMS.txt, and then:
//!
//! - macOS app: swaps the .app bundle in place and starts the new one;
//! - Windows app: runs the installer silently and starts the app again;
//! - command line (tarball / zip): replaces the binary.
//!
//! `HIBERNUT_UPDATE_URL` points the check at another "latest release" JSON
//! (same shape as GitHub's), for testing.

use crate::config::Paths;
use crate::util::{now_ms, private_dir, private_file};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST_URL: &str = "https://api.github.com/repos/worldwonderer/hibernut/releases/latest";
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub html_url: String,
    /// GitHub sends null when a release has no notes.
    #[serde(default, deserialize_with = "null_default")]
    pub body: String,
    #[serde(default, deserialize_with = "null_default")]
    pub assets: Vec<Asset>,
}

fn null_default<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// What the UI and CLI show.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub current: String,
    /// Latest version seen ("" before the first check).
    pub latest: String,
    pub available: bool,
    /// Release page.
    pub url: String,
    pub notes: String,
    /// When GitHub was last asked (ms).
    pub checked: i64,
    /// Last check failed with this.
    pub error: String,
    /// How this copy was installed: "app" (macOS .app), "installer" (Windows), "cli".
    pub kind: String,
    #[serde(skip)]
    pub release: Option<Release>,
}

/// "v1.2.3" / "1.2.3" → (1, 2, 3). Anything after the numbers is ignored.
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().trim_start_matches('v');
    let mut it = v.split(['.', '-', '+']).map(|p| p.parse::<u64>());
    Some((it.next()?.ok()?, it.next()?.ok()?, it.next().and_then(|r| r.ok()).unwrap_or(0)))
}

pub fn newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn cache_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("update-check.json")
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    checked: i64,
    error: String,
    release: Option<Release>,
}

fn read_cache(paths: &Paths) -> Cache {
    std::fs::read(cache_file(paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn status_from(c: Cache) -> Status {
    let mut st = Status { current: CURRENT.into(), checked: c.checked, error: c.error, kind: install_kind().name().into(), ..Default::default() };
    if let Some(r) = c.release {
        st.latest = r.tag_name.trim_start_matches('v').to_string();
        st.available = newer(&r.tag_name, CURRENT);
        st.url = r.html_url.clone();
        st.notes = r.body.clone();
        st.release = Some(r);
    }
    st
}

/// What we know without going online.
pub fn cached(paths: &Paths) -> Status {
    status_from(read_cache(paths))
}

/// A check is due (more than a day since the last one).
pub fn due(paths: &Paths) -> bool {
    now_ms() - read_cache(paths).checked > DAY_MS
}

/// Ask GitHub for the latest release and remember the answer.
pub fn check(paths: &Paths) -> Status {
    let mut c = read_cache(paths);
    c.checked = now_ms();
    match fetch_latest() {
        Ok(r) => {
            c.release = Some(r);
            c.error.clear();
        }
        Err(e) => c.error = format!("{e:#}"),
    }
    if let Ok(b) = serde_json::to_vec(&c) {
        let _ = crate::util::write_atomic(&cache_file(paths), &b);
    }
    status_from(c)
}

fn latest_url() -> String {
    std::env::var("HIBERNUT_UPDATE_URL").unwrap_or_else(|_| LATEST_URL.into())
}

#[cfg(feature = "remote")]
fn client(url: &str) -> Result<reqwest::blocking::Client> {
    Ok(crate::net::blocking(url)?
        .user_agent(concat!("hibernut/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30 * 60))
        .build()?)
}

#[cfg(feature = "remote")]
fn fetch_latest() -> Result<Release> {
    let url = latest_url();
    let resp = client(&url)?
        .get(&url)
        .header("accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .context(crate::t!("连不上 GitHub，请检查网络（{}）", "Couldn't reach GitHub. Check your connection ({}).", crate::net::proxy_hint()))?;
    anyhow::ensure!(resp.status().is_success(), "{}", crate::t!("GitHub 返回 {}", "GitHub answered {}", resp.status()));
    Ok(resp.json()?)
}

#[cfg(not(feature = "remote"))]
fn fetch_latest() -> Result<Release> {
    bail!("this build has no network support")
}

/// Download to `dest`, reporting bytes as they arrive.
#[cfg(feature = "remote")]
fn download(url: &str, dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<()> {
    use std::io::{Read, Write};
    let mut resp = client(url)?.get(url).send().context(crate::t!("下载失败，请检查网络（{}）", "Download failed. Check your connection ({}).", crate::net::proxy_hint()))?;
    anyhow::ensure!(resp.status().is_success(), "{}", crate::t!("下载失败：{}", "Download failed: {}", resp.status()));
    let total = resp.content_length().unwrap_or(0);
    let mut f = private_file().write(true).create(true).truncate(true).open(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = resp.read(&mut buf).context(crate::t!("下载中断，请重试", "The download was interrupted. Try again."))?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
    }
    f.sync_all()?;
    Ok(())
}

#[cfg(not(feature = "remote"))]
fn download(_: &str, _: &Path, _: &dyn Fn(u64, u64)) -> Result<()> {
    bail!("this build has no network support")
}

/// How this copy of hibernut was installed.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// macOS: inside an .app bundle (the path of the bundle).
    App(PathBuf),
    /// Windows: installed by the setup program (the install folder).
    Installer(PathBuf),
    /// A standalone binary from a tarball / zip (its path).
    Cli(PathBuf),
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::App(_) => "app",
            Kind::Installer(_) => "installer",
            Kind::Cli(_) => "cli",
        }
    }
}

pub fn install_kind() -> Kind {
    let exe = std::env::current_exe().ok().and_then(|p| std::fs::canonicalize(&p).ok().or(Some(p))).unwrap_or_default();
    kind_of(&exe)
}

fn kind_of(exe: &Path) -> Kind {
    // …/hibernut.app/Contents/MacOS/hibernut-desktop
    if let Some(app) = exe.parent().and_then(Path::parent).and_then(Path::parent) {
        if app.extension().is_some_and(|e| e == "app") && exe.parent().is_some_and(|d| d.ends_with("Contents/MacOS")) {
            return Kind::App(app.to_path_buf());
        }
    }
    if let Some(dir) = exe.parent() {
        if cfg!(windows) && dir.join("uninstall.exe").exists() && dir.join("hibernut-desktop.exe").exists() {
            return Kind::Installer(dir.to_path_buf());
        }
    }
    Kind::Cli(exe.to_path_buf())
}

fn target_triple() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", _) => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("linux", _) => "x86_64-unknown-linux-gnu",
        _ => "x86_64-pc-windows-msvc",
    }
}

/// The release file this kind of install updates from.
pub fn asset_name(kind: &Kind, tag: &str) -> String {
    match kind {
        Kind::App(_) => "hibernut-macos.dmg".into(),
        Kind::Installer(_) => "hibernut-windows-setup.exe".into(),
        Kind::Cli(_) => format!("hibernut-{tag}-{}.{}", target_triple(), if cfg!(windows) { "zip" } else { "tar.gz" }),
    }
}

/// The checksum listed for `name` in a SHA256SUMS.txt.
pub fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (h, n) = (it.next()?, it.next()?);
        (n.trim_start_matches('*') == name).then(|| h.to_lowercase())
    })
}

fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}

/// What happened, for the UI.
#[derive(Debug, Default, Serialize)]
pub struct Done {
    pub version: String,
    /// The app is about to reopen as the new version.
    pub restarting: bool,
    /// "app", "installer" or "cli".
    pub kind: String,
}

/// Fail early (before downloading) if the files can't be replaced.
fn ensure_writable(dir: &Path) -> Result<()> {
    let probe = dir.join(".hibernut-write-test");
    std::fs::write(&probe, b"").with_context(|| {
        crate::t!("没有权限写入 {}，请到发布页下载新版手动安装", "Can't write to {}. Download the new version from the release page and install it by hand.", dir.display())
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Download, verify and install the latest release. `progress(done, total)`
/// counts downloaded bytes. For the app kinds the new version starts by
/// itself and this process should exit soon after.
pub fn install(paths: &Paths, progress: &dyn Fn(u64, u64)) -> Result<Done> {
    let st = check(paths);
    if !st.error.is_empty() {
        bail!("{}", st.error);
    }
    let rel = st.release.clone().context("no release")?;
    anyhow::ensure!(st.available, "{}", crate::t!("已经是最新版本（{}）", "Already up to date ({})", CURRENT));
    let kind = install_kind();
    match &kind {
        Kind::App(app) => ensure_writable(app.parent().context("app folder")?)?,
        Kind::Cli(exe) => ensure_writable(exe.parent().context("binary folder")?)?,
        Kind::Installer(_) => {}
    }
    let name = asset_name(&kind, &rel.tag_name);
    let find = |n: &str| rel.assets.iter().find(|a| a.name == n).cloned();
    let asset = find(&name).with_context(|| crate::t!("新版本里没有 {name}，请到发布页手动下载", "The new release has no {name}. Download it from the release page."))?;
    let sums = find("SHA256SUMS.txt").context(crate::t!("新版本缺少校验文件，已停止更新", "The new release has no checksums, so the update was stopped."))?;

    let dir = paths.data_dir.join("update");
    let _ = std::fs::remove_dir_all(&dir);
    private_dir(&dir)?;
    let sums_path = dir.join("SHA256SUMS.txt");
    download(&sums.url, &sums_path, &|_, _| {})?;
    let want = sum_for(&std::fs::read_to_string(&sums_path)?, &name).with_context(|| crate::t!("校验文件里没有 {name}", "{name} isn't in the checksums"))?;
    let file = dir.join(&name);
    download(&asset.url, &file, progress)?;
    let got = sha256_file(&file)?;
    anyhow::ensure!(got == want, "{}", crate::t!("下载的文件校验不通过，已停止更新。请重试。", "The download didn't match its checksum, so nothing was changed. Try again."));

    let version = rel.tag_name.trim_start_matches('v').to_string();
    let restarting = match &kind {
        Kind::App(app) => {
            let pids = app_pids(app);
            swap_app(app, &file, &dir)?;
            relaunch_app(app, &pids, &paths.data_dir.join("update-relaunch.log"))?;
            !pids.is_empty()
        }
        Kind::Installer(home) => {
            run_installer(home, &file, &paths.data_dir.join("update-install.log"))?;
            true
        }
        Kind::Cli(exe) => {
            replace_binary(exe, &file, &dir)?;
            false
        }
    };
    if matches!(kind, Kind::Cli(_)) {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(Done { version, restarting, kind: kind.name().into() })
}

fn run(cmd: &mut std::process::Command) -> Result<String> {
    let out = cmd.output().with_context(|| format!("{cmd:?}"))?;
    anyhow::ensure!(out.status.success(), "{:?}: {}", cmd.get_program(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Put the .app from the dmg where the current one is.
fn swap_app(app: &Path, dmg: &Path, work: &Path) -> Result<()> {
    let parent = app.parent().context("app folder")?;
    let mnt = work.join("mnt");
    private_dir(&mnt)?;
    run(std::process::Command::new("hdiutil").arg("attach").arg("-nobrowse").arg("-readonly").arg("-noautoopen").arg("-mountpoint").arg(&mnt).arg(dmg))?;
    let staged = parent.join(".hibernut-update.app");
    let _ = std::fs::remove_dir_all(&staged);
    let copied = run(std::process::Command::new("ditto").arg(mnt.join("hibernut.app")).arg(&staged));
    let _ = run(std::process::Command::new("hdiutil").arg("detach").arg("-force").arg(&mnt));
    copied?;
    // The new bundle must be whole before the old one goes.
    anyhow::ensure!(staged.join("Contents/MacOS/hibernut-desktop").exists(), "the downloaded app is incomplete");
    let old = parent.join(".hibernut-old.app");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(app, &old)?;
    if let Err(e) = std::fs::rename(&staged, app) {
        let _ = std::fs::rename(&old, app);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Copies of the app running from this bundle, found before it is swapped
/// (afterwards their files are gone and pgrep can't match them by path).
/// `-a`: pgrep leaves out its own ancestors otherwise, and the app asking
/// is usually one of them.
fn app_pids(app: &Path) -> Vec<u32> {
    let bin = app.join("Contents/MacOS/hibernut-desktop");
    std::process::Command::new("pgrep")
        .args(["-a", "-f"])
        .arg(&bin)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|p| p.parse().ok()).collect())
        .unwrap_or_default()
}

/// Stop the app copies that were running and start the new version, after
/// this process has had a moment to answer. Nothing starts if the app wasn't
/// running (an update from the command line).
fn relaunch_app(app: &Path, pids: &[u32], log: &Path) -> Result<()> {
    let bin = app.join("Contents/MacOS/hibernut-desktop");
    let script = r#"set -x; sleep 1; for p in $HIBERNUT_PIDS; do kill "$p" 2>/dev/null; done
for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
  alive=0; for p in $HIBERNUT_PIDS; do kill -0 "$p" 2>/dev/null && alive=1; done
  [ $alive = 0 ] && break; sleep 0.5
done
for p in $HIBERNUT_PIDS; do kill -9 "$p" 2>/dev/null; done
[ -n "$HIBERNUT_PIDS" ] && "$HIBERNUT_RELAUNCH" >/dev/null 2>&1 &"#;
    let out = private_file().write(true).create(true).truncate(true).open(log)?;
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", script])
        .env("HIBERNUT_RELAUNCH", &bin)
        .env("HIBERNUT_PIDS", pids.iter().map(u32::to_string).collect::<Vec<_>>().join(" "))
        .stdin(std::process::Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    // Its own process group, so it outlives the app it is replacing.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd.spawn()?;
    Ok(())
}

/// Runs the setup program, then starts the app again if it was running.
/// `is_app`: it's the app that asks.
fn install_script(home: &Path, setup: &Path, log: &Path, is_app: bool) -> String {
    let q = |p: &Path| p.display().to_string().replace('\'', "''");
    format!(
        "$ErrorActionPreference = 'Continue'\r\n\
         Start-Transcript -Path '{log}' -Force | Out-Null\r\n\
         $r = ${is_app} -or @(Get-Process hibernut-desktop -ErrorAction SilentlyContinue).Count -gt 0\r\n\
         Write-Output \"app running: $r\"\r\n\
         Start-Sleep -Seconds 3\r\n\
         $p = Start-Process -FilePath '{setup}' -ArgumentList '/S','/D={home}' -Wait -PassThru\r\n\
         Write-Output \"installer exit code: $($p.ExitCode)\"\r\n\
         if ($p.ExitCode -eq 0 -and $r) {{ Start-Process -FilePath '{app}'; Write-Output 'app started' }}\r\n\
         Stop-Transcript | Out-Null\r\n",
        log = q(log),
        setup = q(setup),
        home = home.display(),
        app = q(&home.join("hibernut-desktop.exe")),
    )
}

/// Run the setup program silently into the same folder, then start the app
/// again if it was running. The installer stops the running app itself; the
/// wait lets this process (maybe `hibernut.exe`, which gets replaced) exit.
fn run_installer(home: &Path, setup: &Path, log: &Path) -> Result<()> {
    // The app itself is gone 1.5 s from now, PowerShell can take longer to start.
    let is_app = std::env::current_exe().is_ok_and(|exe| exe.file_stem().is_some_and(|n| n == "hibernut-desktop"));
    let script = install_script(home, setup, log, is_app);
    let ps1 = setup.with_file_name("install.ps1");
    // A BOM so Windows PowerShell reads non-ASCII paths right.
    std::fs::write(&ps1, [&[0xEF, 0xBB, 0xBF][..], script.as_bytes()].concat())?;
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"]).arg(&ps1);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB: keep running
        // after the app that started it exits.
        let flags = 0x0000_0200 | 0x0800_0000;
        cmd.creation_flags(flags | 0x0100_0000);
        if cmd.spawn().is_ok() {
            return Ok(());
        }
        // Not allowed to leave the job: start it inside.
        cmd.creation_flags(flags);
    }
    cmd.spawn().context("powershell")?;
    Ok(())
}

/// Swap the running binary for the one in the archive.
fn replace_binary(exe: &Path, archive: &Path, work: &Path) -> Result<()> {
    let out = work.join("x");
    private_dir(&out)?;
    // tar reads .tar.gz everywhere and .zip on Windows 10+.
    run(std::process::Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(&out))?;
    let bin_name = if cfg!(windows) { "hibernut.exe" } else { "hibernut" };
    let new = walkdir::WalkDir::new(&out)
        .into_iter()
        .flatten()
        .find(|e| e.file_type().is_file() && e.file_name() == bin_name)
        .map(|e| e.into_path())
        .context("the archive has no hibernut binary")?;
    let dir = exe.parent().context("binary folder")?;
    let staged = dir.join(format!(".{bin_name}.new"));
    std::fs::copy(&new, &staged).with_context(|| crate::t!("没有权限写入 {}", "Can't write to {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    {
        // A running .exe can be renamed but not overwritten.
        let old = exe.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old)?;
    }
    std::fs::rename(&staged, exe)?;
    Ok(())
}

/// Leftovers from an earlier update.
pub fn clean_leftovers(paths: &Paths) {
    let _ = std::fs::remove_dir_all(paths.data_dir.join("update"));
    clean_old_exe();
}

/// Windows keeps the replaced .exe next to the new one until the next start.
pub fn clean_old_exe() {
    if cfg!(windows) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::fs::remove_file(exe.with_extension("exe.old"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_release_with_null_fields() {
        // Shaped like api.github.com's answer for a release without notes.
        let json = r#"{"url":"x","html_url":"https://github.com/o/r/releases/tag/v0.1.3","tag_name":"v0.1.3",
            "name":"v0.1.3","body":null,"draft":false,"author":{"login":"a"},
            "assets":[{"name":"SHA256SUMS.txt","label":null,"size":735,"content_type":"text/plain",
            "browser_download_url":"https://github.com/o/r/releases/download/v0.1.3/SHA256SUMS.txt"}]}"#;
        let r: Release = serde_json::from_str(json).unwrap();
        assert_eq!(r.tag_name, "v0.1.3");
        assert_eq!(r.body, "");
        assert_eq!(r.assets.len(), 1);
        assert_eq!(r.assets[0].size, 735);
    }

    /// The app may be gone before the script looks for it.
    #[test]
    fn the_app_that_asks_is_opened_again() {
        let p = Path::new("x");
        assert!(install_script(p, p, p, true).contains("$r = $true -or @("));
        assert!(install_script(p, p, p, false).contains("$r = $false -or @("));
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_version("1.10.0-beta.1"), Some((1, 10, 0)));
        assert!(newer("v0.1.10", "0.1.9"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(!newer("v0.1.2", "0.1.2"));
        assert!(!newer("v0.1.1", "0.1.2"));
        assert!(!newer("nightly", "0.1.2"));
    }

    #[test]
    fn sums() {
        let s = "ab12  hibernut-macos.dmg\nCD34 *hibernut-windows-setup.exe\n";
        assert_eq!(sum_for(s, "hibernut-macos.dmg").as_deref(), Some("ab12"));
        assert_eq!(sum_for(s, "hibernut-windows-setup.exe").as_deref(), Some("cd34"));
        assert_eq!(sum_for(s, "hibernut.dmg"), None);
    }

    #[test]
    fn kinds() {
        let app = Path::new("/Applications/hibernut.app/Contents/MacOS/hibernut-desktop");
        assert_eq!(kind_of(app), Kind::App(PathBuf::from("/Applications/hibernut.app")));
        let cli = Path::new("/home/me/.local/bin/hibernut");
        assert_eq!(kind_of(cli), Kind::Cli(cli.to_path_buf()));
        assert_eq!(asset_name(&Kind::App(PathBuf::new()), "v0.2.0"), "hibernut-macos.dmg");
        assert!(asset_name(&Kind::Cli(PathBuf::new()), "v0.2.0").starts_with("hibernut-v0.2.0-"));
    }
}
