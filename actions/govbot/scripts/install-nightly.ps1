# Install the latest nightly govbot on Windows, in PowerShell:
#
#   irm https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.ps1 | iex
#
# Puts govbot.exe in %USERPROFILE%\.govbot\bin and adds that folder to your PATH.
# Later, `govbot update` does the same download (actions/govbot/src/self_update.rs).
# GOVBOT_NIGHTLY_URL overrides the download (CI points it at a local build).

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$url = $env:GOVBOT_NIGHTLY_URL
if (-not $url) { $url = 'https://github.com/chihacknight/govbot/releases/download/nightly/govbot-windows-x86_64.exe' }
$dir = Join-Path $HOME '.govbot\bin'
$exe = Join-Path $dir 'govbot.exe'
New-Item -ItemType Directory -Force -Path $dir | Out-Null

Write-Host "[govbot install] Downloading $url"
# Staged next to it, ending in .exe so it can be run before it replaces anything.
$staged = Join-Path $dir 'govbot.new.exe'
Invoke-WebRequest -Uri $url -OutFile $staged -UseBasicParsing
$head = [System.IO.File]::ReadAllBytes($staged)[0..1]
if ($head.Count -lt 2 -or $head[0] -ne 0x4D -or $head[1] -ne 0x5A) {
  Remove-Item $staged -Force
  throw "The download from $url is not a Windows program."
}

# govbot.exe uses the Visual C++ runtime. Without it Windows can't start the program, and
# may only show a dialog, so look for it first.
$vcredist = 'https://aka.ms/vs/17/release/vc_redist.x64.exe'
$missing = 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll' |
  Where-Object { -not (Test-Path (Join-Path $env:SystemRoot "System32\$_")) }
if ($missing) {
  Remove-Item $staged -Force
  throw "govbot needs the Microsoft Visual C++ Redistributable (x64), which this computer doesn't have ($($missing -join ', ') missing). Install it from $vcredist, then run this again."
}
# Only a program that starts replaces the current one.
& $staged --version | Out-Null
if ($LASTEXITCODE -ne 0) {
  $code = $LASTEXITCODE
  Remove-Item $staged -Force
  throw "The downloaded govbot didn't start (exit code $code), so nothing was changed. If the Microsoft Visual C++ Redistributable (x64) isn't installed, install it from $vcredist and try again."
}

# A running govbot.exe can't be overwritten or deleted, but it can be renamed. Copies moved
# aside earlier are removed once nothing runs them.
Get-ChildItem $dir -Filter 'govbot.exe.*.old' | Remove-Item -Force -ErrorAction SilentlyContinue
if (Test-Path $exe) {
  Move-Item $exe "$exe.$([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()).old"
}
Move-Item $staged $exe
Write-Host "[govbot install] Installed $exe"

# Add the folder to the user PATH, keeping the value's type (often REG_EXPAND_SZ, with
# %VARIABLES% that [Environment]::SetEnvironmentVariable would flatten).
$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
$path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
if (-not (($path -split ';') -contains $dir)) {
  $kind = if ($path) { $key.GetValueKind('Path') } else { 'ExpandString' }
  $key.SetValue('Path', ((@($path, $dir) | Where-Object { $_ }) -join ';'), $kind)
  # Tell open windows (Explorer, so new terminals) that the environment changed.
  [Environment]::SetEnvironmentVariable('GOVBOT_INSTALL', '1', 'User')
  [Environment]::SetEnvironmentVariable('GOVBOT_INSTALL', $null, 'User')
  Write-Host "[govbot install] Added $dir to your PATH. Open a new terminal to use govbot."
}
$key.Close()
$env:Path = "$dir;$env:Path"

& $exe --version
