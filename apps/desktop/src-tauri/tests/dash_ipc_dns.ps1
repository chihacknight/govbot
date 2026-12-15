# Windows: tests/dash_ipc.rs in a real window, twice: with a listening stand-in proxy (a
# dashboard's preconnects must reach it, as a CONNECT for a real host name), then with the app's
# dead proxy (nothing may arrive anywhere, no fallback to a direct connection). Both runs are inside
# a DNS packet capture (pktmon): it fails if dash_ipc fails, if there is no capture or it saw no
# DNS at all (a lookup made on purpose is the control), or if any of the dashboard's names was
# looked up. The engine must count as cleared (GOVBOT_DASH_IPC_EXPECT_CLEARED), so a WebView2
# that isn't fails here rather than skipping the checks. The Windows twin of dash_ipc_dns.sh;
# windows.yml and desktop-release.yml run it.
#
#   cd apps/desktop/src-tauri; pwsh tests/dash_ipc_dns.ps1      (as an administrator, for pktmon)
$ErrorActionPreference = 'Continue'
$env:GOVBOT_DASH_IPC_TEST = '1'
$env:GOVBOT_DASH_IPC_EXPECT_CLEARED = '1'
function Fail($why) { "FAIL: $why"; exit 1 }
cargo test --test dash_ipc --no-run
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$tmp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$etl = Join-Path $tmp 'dash-dns.etl'
$pcap = Join-Path $tmp 'dash-dns.pcapng'
Remove-Item $etl, $pcap -ErrorAction SilentlyContinue
pktmon filter remove | Out-Null
pktmon filter add dns -p 53 | Out-Null
pktmon start --capture --pkt-size 0 --file-name $etl | Out-Null
if ($LASTEXITCODE -ne 0) { Fail 'pktmon could not start a capture (run as an administrator)' }
$lines = @()
$failed = @()
$control = "gbcontrol$(Get-Random)-dns.example.com"
try {
  Resolve-DnsName $control -DnsOnly -ErrorAction SilentlyContinue | Out-Null
  foreach ($mode in 'stand-in', 'dead') {
    if ($mode -eq 'dead') { $env:GOVBOT_DASH_IPC_PROXY = 'dead' } else { Remove-Item Env:GOVBOT_DASH_IPC_PROXY -ErrorAction SilentlyContinue }
    "== dash_ipc with the $mode proxy"
    $out = @(cargo test --test dash_ipc 2>&1 | ForEach-Object { "$_" })
    if ($LASTEXITCODE) { $failed += $mode }
    $out | Write-Output
    $lines += $out
  }
  Start-Sleep -Seconds 3
} finally {
  Remove-Item Env:GOVBOT_DASH_IPC_PROXY -ErrorAction SilentlyContinue
  pktmon stop | Out-Null
}
pktmon etl2pcap $etl --out $pcap | Out-Null
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $pcap)) { Fail 'no DNS capture was written, so nothing is proved' }
$seen = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($pcap)).ToLowerInvariant()
if (-not $seen) { Fail 'the DNS capture could not be read or is empty, so nothing is proved' }
$names = @($lines | Select-String 'dns-prefetch names: (.+)' | ForEach-Object { $_.Matches[0].Groups[1].Value -split ', ' } | ForEach-Object { $_.Trim().Split('.')[0] })
$label = $control.Split('.')[0]
"DNS capture: control $label seen: $($seen.Contains($label))"
foreach ($n in $names) { "DNS capture: dashboard name $n looked up: $($seen.Contains($n))" }
if ($failed) { Fail "dash_ipc failed with the $($failed -join ' and ') proxy" }
if (-not $seen.Contains($label)) { Fail 'the capture saw no DNS, so it proves nothing' }
if ($names.Count -ne 8) { Fail "expected 4 dashboard names from each of the 2 runs, got $($names.Count)" }
foreach ($n in $names) { if ($seen.Contains($n)) { Fail "a dashboard's name was looked up: $n" } }
'pass: in both runs no dashboard name was looked up'
exit 0
