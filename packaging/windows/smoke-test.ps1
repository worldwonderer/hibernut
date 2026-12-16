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
Start-Sleep 6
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

Write-Host "== uninstall"
Start-Process "$dir\uninstall.exe" -ArgumentList "/S" -Wait
Start-Sleep 3
if (Get-Process hibernut-desktop -ErrorAction SilentlyContinue) { Fail "app still running after uninstall" }
if (Test-Path "$dir\hibernut-desktop.exe") { Fail "files left after uninstall" }
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -contains $dir) { Fail "PATH entry left after uninstall" }
Write-Host "Windows smoke test passed"
