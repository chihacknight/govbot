# Install the latest nightly govbot on Windows, in PowerShell:
#
#   irm https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.ps1 | iex
#
# Puts govbot.exe, with the Visual C++ runtime DLLs it needs (Microsoft's redistributable
# files, shipped next to it so nothing has to be installed first), in
# %USERPROFILE%\.govbot\bin and adds that folder to your PATH.
# Later, `govbot update` does the same (actions/govbot/src/self_update.rs).
# GOVBOT_NIGHTLY_URL overrides the download (CI points it at a local build).

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$url = $env:GOVBOT_NIGHTLY_URL
if (-not $url) { $url = 'https://github.com/chihacknight/govbot/releases/download/nightly/govbot-windows-x86_64.zip' }
$dir = Join-Path $HOME '.govbot\bin'
$exe = Join-Path $dir 'govbot.exe'
$staged = Join-Path $dir '.govbot-update'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
if (Test-Path $staged) { Remove-Item $staged -Recurse -Force }
New-Item -ItemType Directory -Force -Path $staged | Out-Null

try {
  Write-Host "[govbot install] Downloading $url"
  $zip = "$staged.zip"
  # A server that doesn't answer within 5 minutes fails the install (the limit covers the
  # connection and the response's start, not the whole download).
  Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing -TimeoutSec 300
  try { Expand-Archive -Path $zip -DestinationPath $staged -Force }
  catch { throw "The download from $url is not a govbot zip: $_" }
  finally { Remove-Item $zip -Force -ErrorAction SilentlyContinue }
  if (-not (Test-Path (Join-Path $staged 'govbot.exe'))) { throw "The download from $url has no govbot.exe." }

  # Only a govbot that starts (next to its DLLs, where it is) replaces the current one.
  # Same 30 second limit as `govbot update`.
  $check = Start-Process (Join-Path $staged 'govbot.exe') -ArgumentList '--version' -NoNewWindow -PassThru `
    -RedirectStandardOutput (Join-Path $staged '.version.txt')
  # Windows PowerShell 5.1 (where `irm | iex` usually runs) reports no ExitCode for a process
  # that exits before its handle is opened; opening it now keeps the code.
  $null = $check.Handle
  if (-not $check.WaitForExit(30000)) {
    $check.Kill()
    $null = $check.WaitForExit(5000)
    throw "The downloaded govbot didn't answer within 30 seconds, so nothing was changed."
  }
  if ($check.ExitCode -ne 0) {
    throw "The downloaded govbot didn't start (exit code $($check.ExitCode)), so nothing was changed."
  }
  Remove-Item (Join-Path $staged '.version.txt') -Force

  # A running govbot.exe, or a DLL it has loaded, can't be overwritten or deleted, but it can
  # be renamed. Copies moved aside earlier are removed once nothing uses them. If a move
  # fails, what was already moved goes back.
  $stamp = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
  $done = @()
  try {
    foreach ($file in Get-ChildItem $staged -File) {
      $dest = Join-Path $dir $file.Name
      Get-ChildItem $dir -Filter "$($file.Name).*.old" | Remove-Item -Force -ErrorAction SilentlyContinue
      $aside = $null
      if (Test-Path $dest) { $aside = "$dest.$stamp.old"; Move-Item $dest $aside }
      try { Move-Item $file.FullName $dest }
      catch { if ($aside) { Move-Item $aside $dest -Force }; throw }
      $done += ,@($dest, $aside)
    }
  } catch {
    [array]::Reverse($done)
    foreach ($d in $done) {
      Remove-Item $d[0] -Force -ErrorAction SilentlyContinue
      if ($d[1]) { Move-Item $d[1] $d[0] -Force -ErrorAction SilentlyContinue }
    }
    throw
  }
} finally {
  Remove-Item $staged -Recurse -Force -ErrorAction SilentlyContinue
}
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
