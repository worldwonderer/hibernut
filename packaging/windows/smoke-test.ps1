# Install the built setup.exe on a CI Windows machine, launch the app, check it works, uninstall.
param([string]$Setup, [string]$Shots = "shots")
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force $Shots | Out-Null
$dir = "$env:LOCALAPPDATA\Programs\hibernut"
function Fail($m) { Write-Host "::error::$m"; exit 1 }
function Shot($name) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save((Join-Path $Shots "$name.png")); $g.Dispose(); $bmp.Dispose()
}

Write-Host "== install"
Start-Process $Setup -ArgumentList "/S" -Wait
foreach ($f in "hibernut-desktop.exe", "hibernut.exe", "uninstall.exe") { if (-not (Test-Path "$dir\$f")) { Fail "missing $f after install" } }
if (-not (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\hibernut.lnk")) { Fail "no Start menu shortcut" }
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not (($userPath -split ';') -contains $dir)) { Fail "install dir not on user PATH" }
& "$dir\hibernut.exe" --version

Write-Host "== launch"
$env:HIBERNUT_HOME = Join-Path $env:RUNNER_TEMP "hh"
# A fake "latest release" (this same installer as 99.0.0) for the update test below.
$rel = Join-Path $env:RUNNER_TEMP "fake-release"
New-Item -ItemType Directory -Force $rel | Out-Null
Copy-Item $Setup "$rel\hibernut-windows-setup.exe"
$sum = (Get-FileHash "$rel\hibernut-windows-setup.exe" -Algorithm SHA256).Hash.ToLower()
Set-Content -Path "$rel\SHA256SUMS.txt" -Value "$sum  hibernut-windows-setup.exe" -Encoding ascii
$assets = @("hibernut-windows-setup.exe", "SHA256SUMS.txt") | ForEach-Object { @{ name = $_; browser_download_url = "http://127.0.0.1:8765/$_"; size = (Get-Item "$rel\$_").Length } }
@{ tag_name = "v99.0.0"; html_url = "https://example.invalid"; body = ""; assets = $assets } | ConvertTo-Json -Depth 4 | Set-Content -Path "$rel\latest.json" -Encoding utf8
$http = Start-Process python -ArgumentList "-m", "http.server", "8765", "--bind", "127.0.0.1" -WorkingDirectory $rel -PassThru -WindowStyle Hidden
$env:HIBERNUT_UPDATE_URL = "http://127.0.0.1:8765/latest.json"
foreach ($v in "CLAUDE", "CODEX", "AGY_CLI", "AGY_IDE") { Set-Item "env:HIBERNUT_${v}_DIR" (Join-Path $env:RUNNER_TEMP "agents\$v") }
$p = Start-Process "$dir\hibernut-desktop.exe" -PassThru
$ok = $false
for ($i = 0; $i -lt 60; $i++) {
  Start-Sleep 1
  try {
    $tok = (Get-Content "$env:HIBERNUT_HOME\data\web-token" -Raw).Trim()
    $r = Invoke-WebRequest "http://127.0.0.1:7878/api/overview" -Headers @{ "x-hibernut-token" = $tok } -UseBasicParsing -TimeoutSec 3
    if ($r.StatusCode -eq 200 -and $r.Content -match '"sessions"') { $ok = $true; break }
  } catch {}
}
if (-not $ok) { Shot "no-service"; Fail "built-in service never answered on 127.0.0.1:7878" }
# WebView2's first start took over 30 seconds on a slow runner.
$t = Get-Date
for ($i = 0; $i -lt 90; $i++) {
  Start-Sleep 1
  $proc = Get-Process hibernut-desktop -ErrorAction SilentlyContinue
  if (-not $proc -or $proc.MainWindowTitle -eq "hibernut") { break }
}
Write-Host "waited $([int]((Get-Date) - $t).TotalSeconds) s for the window"
Start-Sleep 5  # let it draw
Shot "window"
$proc = Get-Process hibernut-desktop -ErrorAction SilentlyContinue
if (-not $proc) { Fail "app exited" }
Write-Host "window title: '$($proc.MainWindowTitle)'"
if ($proc.MainWindowTitle -ne "hibernut") { Fail "main window not shown" }
& "$dir\hibernut.exe" status

Write-Host "== second launch only focuses the first"
Start-Process "$dir\hibernut-desktop.exe"
Start-Sleep 4
$n = @(Get-Process hibernut-desktop -ErrorAction SilentlyContinue).Count
if ($n -ne 1) { Fail "expected 1 running app, found $n" }

Write-Host "== update check"
$env:HIBERNUT_LANG = "en"
$check = & "$dir\hibernut.exe" update --check 2>&1 | Out-String
Write-Host $check
if ($check -notmatch "99\.0\.0") { Fail "update --check didn't see the new version" }

Write-Host "== update from the app (runs the installer silently, reopens the app)"
$old = (Get-Process hibernut-desktop).Id
Remove-Item "$dir\LICENSE"  # the installer puts it back: proof it ran
$tok = (Get-Content "$env:HIBERNUT_HOME\data\web-token" -Raw).Trim()
Invoke-WebRequest "http://127.0.0.1:7878/api/update/install" -Method Post -Body "{}" -ContentType "application/json" -Headers @{ "x-hibernut-token" = $tok } -UseBasicParsing | Out-Null
$ok = $false
for ($i = 0; $i -lt 120; $i++) {
  Start-Sleep 1
  $now = @(Get-Process hibernut-desktop -ErrorAction SilentlyContinue)
  if ((Test-Path "$dir\LICENSE") -and $now.Count -eq 1 -and $now[0].Id -ne $old) {
    try {
      $r = Invoke-WebRequest "http://127.0.0.1:7878/api/ping" -Headers @{ "x-hibernut-token" = $tok } -UseBasicParsing -TimeoutSec 3
      if ($r.StatusCode -eq 200) { $ok = $true; break }
    } catch {}
  }
}
if (-not $ok) {
  Shot "update"
  Write-Host "--- update-install.log"; Get-Content "$env:HIBERNUT_HOME\data\update-install.log" -ErrorAction SilentlyContinue
  Write-Host "--- data\update"; Get-ChildItem "$env:HIBERNUT_HOME\data\update" -ErrorAction SilentlyContinue | Format-Table Name, Length
  Write-Host "--- job"; try { (Invoke-WebRequest "http://127.0.0.1:7878/api/job" -Headers @{ "x-hibernut-token" = $tok } -UseBasicParsing -TimeoutSec 3).Content } catch { "no answer" }
  Fail "app didn't come back after updating (LICENSE: $(Test-Path "$dir\LICENSE"), processes: $(@(Get-Process hibernut-desktop -ErrorAction SilentlyContinue).Id -join ','), was $old)" }
Write-Host "updated and reopened: $old -> $((Get-Process hibernut-desktop).Id)"
Stop-Process -Id $http.Id -ErrorAction SilentlyContinue

Write-Host "== uninstall"
Start-Process "$dir\uninstall.exe" -ArgumentList "/S" -Wait
Start-Sleep 3
if (Get-Process hibernut-desktop -ErrorAction SilentlyContinue) { Fail "app still running after uninstall" }
if (Test-Path "$dir\hibernut-desktop.exe") { Fail "files left after uninstall" }
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -contains $dir) { Fail "PATH entry left after uninstall" }
Write-Host "Windows smoke test passed"
