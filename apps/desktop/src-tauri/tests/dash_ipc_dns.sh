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
# tcpdump's own pid goes to a file (exec keeps it), so it is stopped directly. Stopping it through its sudo never
# ends on Ubuntu 22.04 (sudo 1.9.9): sudo drops a signal sent from its own process group, which
# `sudo kill` from this script is, and `wait` then waited for ever (#561, 2026-12-16).
sudo sh -c 'echo $$ >"$1"; shift; exec tcpdump -l -n "$@"' sh "$out/tcpdump.pid" ${iface[@]+"${iface[@]}"} port 53 \
  >"$out/dns.log" 2>"$out/tcpdump.err" &
dump=$!
sleep 3
# A lookup tcpdump must see, or this run can't say anything about DNS.
control="gbcontrol$$.example.com"
if [ "$(uname)" = Linux ]; then getent hosts "$control" >/dev/null; else dscacheutil -q host -a name "$control" >/dev/null; fi
run=()
if [ "$(uname)" = Linux ] && [ -z "${DISPLAY:-}" ]; then run=(xvfb-run -a); fi
# To a file, not through a pipe: a pipe stays open while anything the test started still holds it
# (a WebKit helper, Xvfb), so a reader waiting for its end could outlive the test.
GOVBOT_DASH_IPC_TEST=1 ${run[@]+"${run[@]}"} cargo test --test dash_ipc >"$out/test.log" 2>&1
test_status=$?
cat "$out/test.log"
sleep 3
sudo kill "$(cat "$out/tcpdump.pid")" 2>/dev/null
# Bounded: a tcpdump that won't stop must not hold the run.
for _ in $(seq 20); do kill -0 "$dump" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$dump" 2>/dev/null; then
  echo "dash_ipc_dns: tcpdump did not stop; killing it"
  sudo kill -9 "$(cat "$out/tcpdump.pid")" 2>/dev/null
fi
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
