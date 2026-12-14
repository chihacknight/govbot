# The installed Govbot Desktop, driven the way a person would, through Windows UI Automation (the
# names a screen reader reads): open the + tab, Add the example dashboard, see its tab and folder,
# Remove it. Windows CI runs it against the NSIS install.
#
#   pwsh scripts/windows-smoke.ps1 <govbot-desktop.exe> <workspace folder> <screenshot folder>
#
# Exit code 0 is a pass. Each step prints "ok: ..." or the reason it failed.
param([string]$Exe, [string]$Workspace, [string]$Shots)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
$A = [System.Windows.Automation.AutomationElement]
$Name = "My legislators' votes"
$Id = 'my-legislators-votes'
$folder = Join-Path $Workspace "dashboards\$Id"
New-Item -ItemType Directory $Shots -Force | Out-Null

function Shot($what) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $Shots "$what.png"))
}
function Window {
  $app.Refresh()
  if ($app.MainWindowHandle -eq 0) { return $null }
  $A::FromHandle($app.MainWindowHandle)
}
# The first element named $label (and of $type, if given), waiting up to $seconds.
function Find($label, $seconds, $type = $null) {
  $end = (Get-Date).AddSeconds($seconds)
  $cond = New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $label)
  if ($type) {
    $cond = New-Object System.Windows.Automation.AndCondition($cond, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $type)))
  }
  while ((Get-Date) -lt $end) {
    $w = Window
    if ($w) {
      $el = $w.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
      if ($el) { return $el }
    }
    Start-Sleep -Milliseconds 500
  }
  $null
}
# A button presses; one that opens a menu (aria-haspopup) expands instead.
function Press($el) {
  $p = $null
  if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke(); return }
  if ($el.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$p)) { $p.Expand(); return }
  throw "`"$($el.Current.Name)`" can't be pressed"
}
function Step($what, $label, $seconds, $type = $null) {
  $el = Find $label $seconds $type
  if (-not $el) {
    Shot ("failed-" + ($what -replace '\W+', '-'))
    throw "${what}: no `"$label`" within $seconds s"
  }
  Write-Host "ok: $what"
  $el
}

$app = Start-Process $Exe -PassThru
try {
  $t = [Diagnostics.Stopwatch]::StartNew()
  while (-not (Window) -and $t.Elapsed.TotalSeconds -lt 60) { Start-Sleep 1 }
  if (-not (Window)) { throw 'no window in 60 s' }

  Press (Step 'the window shows its + tab' 'Add a dashboard' 60)
  Press (Step 'Browse lists the example dashboard' "Add $Name" 90)
  # Add downloads the files from this build's commit, then the Illinois catalog it needs.
  $options = Step 'Add made its tab' "$Name options" 900
  if (-not (Test-Path (Join-Path $folder 'dashboard.json'))) { throw "$folder\dashboard.json is not there" }
  "ok: $folder holds the dashboard"
  Start-Sleep 8
  Shot 'added'

  Press $options
  Press (Step 'its menu offers Remove' 'Remove' 10 ([System.Windows.Automation.ControlType]::MenuItem))
  Press (Step 'Remove asks first' 'Remove' 10 ([System.Windows.Automation.ControlType]::Button))
  $end = (Get-Date).AddSeconds(30)
  while ((Find "$Name options" 1) -and (Get-Date) -lt $end) { }
  if (Find "$Name options" 1) { throw 'the tab is still there after Remove' }
  'ok: the tab is gone'
  for ($i = 0; $i -lt 20 -and (Test-Path $folder); $i++) { Start-Sleep -Milliseconds 500 }
  if (Test-Path $folder) { throw "$folder is still there after Remove" }
  'ok: its folder is deleted'
  Shot 'removed'
  'windows-smoke: pass'
  $code = 0
} catch {
  "windows-smoke: FAIL: $($_.Exception.Message)"
  $code = 1
} finally {
  Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
}
exit $code
