#!/usr/bin/env bash
# Runs the dashboard frame check (tests/dash_ipc.rs) while tcpdump watches DNS, then fails if any
# name the probe dashboard asked to dns-prefetch was looked up. Linux and macOS; needs sudo for
# tcpdump. Usage, from apps/desktop/src-tauri: bash tests/dash_ipc_dns.sh
# Passes on to dash_ipc: GOVBOT_DASH_IPC_HOST (listeners on this address), GOVBOT_DASH_IPC_PROXY=dead
# (the app's dead proxy instead of a listening stand-in), GOVBOT_DASH_IPC_EXPECT_CLEARED=1 (judge
# the engine as if cleared).
# Exit 0: pass. 1: the frame check failed, or a probe name was looked up. 2: no answer (tcpdump
# saw not even this script's own test lookup).
set -uo pipefail
cd "$(dirname "$0")/.."
out=$(mktemp -d)
echo "logs in $out"
if [ "$(uname)" = Linux ]; then iface=(-i any); else iface=(); fi
sudo tcpdump -l -n ${iface[@]+"${iface[@]}"} port 53 >"$out/dns.log" 2>"$out/tcpdump.err" &
dump=$!
sleep 3
# A lookup tcpdump must see, or this run can't say anything about DNS.
control="gbcontrol$$.example.com"
if [ "$(uname)" = Linux ]; then getent hosts "$control" >/dev/null; else dscacheutil -q host -a name "$control" >/dev/null; fi
run=()
if [ "$(uname)" = Linux ] && [ -z "${DISPLAY:-}" ]; then run=(xvfb-run -a); fi
GOVBOT_DASH_IPC_TEST=1 ${run[@]+"${run[@]}"} cargo test --test dash_ipc 2>&1 | tee "$out/test.log"
test_status=${PIPESTATUS[0]}
sleep 3
sudo kill "$dump" 2>/dev/null
wait "$dump" 2>/dev/null
prefix=$(sed -n 's/^dns-prefetch names: \(gb[0-9a-f]*\)-.*/\1/p' "$out/test.log" | head -1)
if ! grep -q "$control" "$out/dns.log"; then
  echo "dash_ipc_dns: no answer: tcpdump saw no DNS at all (see $out/tcpdump.err)"
  exit 2
fi
if [ -z "$prefix" ]; then
  # The check never got as far as naming its probes: it can't say anything about DNS.
  echo "dash_ipc_dns: no answer: dash_ipc printed no dns-prefetch names (exit $test_status)"
  [ "$test_status" -ne 0 ] && exit "$test_status"
  exit 2
fi
if grep -q "$prefix" "$out/dns.log"; then
  echo "dash_ipc_dns: FAIL: a dashboard's dns-prefetch name was looked up:"
  grep "$prefix" "$out/dns.log" | head -5
  exit 1
fi
echo "dash_ipc_dns: DNS: none of the probe's names ($prefix-*) was looked up"
exit "$test_status"
