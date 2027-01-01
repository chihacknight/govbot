#!/usr/bin/env bash
# Offline test for mask_ip.sed: the scraper image prints the runner's IP address on two
# "external IP" lines, and neither the step log nor scrape-output.log may keep it. Checks the
# filter on its own, then scrape.sh and scrape-ca.sh with a fake `docker` on PATH, including
# that a failing docker still fails the pipe. Addresses are documentation ones (RFC 5737,
# RFC 3849). Needs bash, jq, sed, awk, tar. Run: bash actions/scrape/test_mask_ip.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MASK="$HERE/mask_ip.sed"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT; echo "tmp: $TMP"
fails=0

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}
mask() { sed -u -E -f "$MASK"; }
# Any of the test addresses left in a file: prints the lines, empty when there are none.
leaks() { grep -nE '203\.0\.113\.|198\.51\.100\.|2001:db8|2001:DB8' "$@"; }

echo "the filter on its own"
expect "OS-level line, IPv4" \
  "$(echo 'OS-level external IP for this scraper run is: 203.0.113.7' | mask)" \
  'OS-level external IP for this scraper run is: <hidden>'
expect "requests line, IPv6 compressed" \
  "$(echo 'Requests lib external IP for this scraper run is: 2001:db8::1' | mask)" \
  'Requests lib external IP for this scraper run is: <hidden>'
expect "IPv6, all eight groups" \
  "$(echo 'Requests lib external IP for this scraper run is: 2001:db8:0:0:0:0:0:1' | mask)" \
  'Requests lib external IP for this scraper run is: <hidden>'
expect "IPv6, upper case, :: at the end" \
  "$(echo 'OS-level external IP for this scraper run is: 2001:DB8:AB::' | mask)" \
  'OS-level external IP for this scraper run is: <hidden>'
expect "IPv4-mapped IPv6, hidden whole" \
  "$(echo 'Requests lib external IP for this scraper run is: ::ffff:198.51.100.2' | mask)" \
  'Requests lib external IP for this scraper run is: <hidden>'
expect "an error on the requests line loses the address, keeps the rest" \
  "$(echo 'Failed to obtain external IP used by requests library with error: ProxyError(203.0.113.9:8080 refused)' | mask)" \
  'Failed to obtain external IP used by requests library with error: ProxyError(<hidden>:8080 refused)'
expect "a time on an external IP line is not an address" \
  "$(echo '21:35:56 INFO external IP is: 203.0.113.7' | mask)" \
  '21:35:56 INFO external IP is: <hidden>'
OTHER='21:35:56 INFO openstates: 2025-2026 session: 312 bills, v1.2.3, 10:20:30:40 HB 5'
expect "a line without \"external IP\" is untouched (digits, dots, colons)" "$(echo "$OTHER" | mask)" "$OTHER"
expect "an address on another line is not this filter's business" \
  "$(echo 'fetched https://203.0.113.50/bills' | mask)" 'fetched https://203.0.113.50/bills'
expect "the reminder line is untouched" \
  "$(echo 'Keep in mind IP may not be stable from request to request if using a proxy' | mask)" \
  'Keep in mind IP may not be stable from request to request if using a proxy'
printf 'a\r\n\tb  \n\n' > "$TMP/raw"; mask < "$TMP/raw" > "$TMP/masked"
expect "other bytes kept exactly (CR, tab, spaces, blank line)" "$(cmp -s "$TMP/raw" "$TMP/masked" && echo same)" same
printf 'no newline at the end' | mask > "$TMP/masked"
expect "a last line with no newline stays without one" "$(tail -c 1 "$TMP/masked")" d

echo "line by line, not held back until the scrape ends"
first="$({ echo 'OS-level external IP for this scraper run is: 203.0.113.7'; /bin/sleep 3; echo later; } |
  mask | { IFS= read -r -t 2 line && echo "$line"; cat > /dev/null; })"
expect "first line arrives within 2 s while the input is still open" "$first" \
  'OS-level external IP for this scraper run is: <hidden>'

echo "the pipe's exit status is docker's"
rc="$(bash -c 'set -o pipefail; { echo "OS-level external IP for this scraper run is: 203.0.113.7"; exit 7; } 2>&1 |
  sed -u -E -f "$1" | tee -a "$2" | awk 1 > /dev/null; echo $?' _ "$MASK" "$TMP/pipe.log")"
expect "exit 7 comes through sed, tee and awk" "$rc" 7
expect "and the log has no address" "$(leaks "$TMP/pipe.log")" ""

mkdir -p "$TMP/bin"
cat > "$TMP/bin/docker" <<'FAKE'
#!/usr/bin/env bash
# fake docker: pull, image inspect, stop and rm succeed. `run` prints the image's two
# external IP lines (to stdout and stderr, as the image may), a few ordinary lines, and for
# scrape.sh writes FAKE_BILLS bill files; exits FAKE_RUN_EXIT.
case "$1" in pull|image|stop|rm) exit 0 ;; esac
shift
host_data=""; detached=no
while [ $# -gt 0 ]; do
  case "$1" in
    -d) detached=yes; shift ;;
    -v) [ -z "$host_data" ] && host_data="${2%%:*}"; shift 2 ;;
    *) shift ;;
  esac
done
[ "$detached" = yes ] && { echo "fake-mysql-id"; exit 0; }
echo "OS-level external IP for this scraper run is: 203.0.113.7"
echo "Requests lib external IP for this scraper run is: 2001:db8::1" >&2
echo "Keep in mind IP may not be stable from request to request if using a proxy"
echo "21:35:56 INFO openstates: 2025-2026 session, fetched https://www.example.gov/hb1"
if [ -n "$host_data" ] && [ "${FAKE_BILLS:-0}" -gt 0 ]; then
  mkdir -p "$host_data/${FAKE_STATE:-wy}"
  for ((i = 1; i <= FAKE_BILLS; i++)); do echo "{\"identifier\": \"HB $i\"}" > "$host_data/${FAKE_STATE:-wy}/bill_$i.json"; done
  printf '%s (scrape)\nbills scrape:\n  duration:  0:00:01\n  objects:\n    bill: %s\n' "${FAKE_STATE:-wy}" "$FAKE_BILLS"
fi
exit "${FAKE_RUN_EXIT:-0}"
FAKE
# Waits are not waited; the auto-save's own sleeps stay real.
cat > "$TMP/bin/sleep" <<'FAKE'
#!/usr/bin/env bash
case "$1" in 15|20|60|180) exit 0 ;; *) exec /bin/sleep "$@" ;; esac
FAKE
chmod +x "$TMP/bin/docker" "$TMP/bin/sleep"
# macOS's bsdtar has no --mode (GNU tar on the runners does): drop it so the test runs locally too.
if ! tar --mode=755 -cf /dev/null -C "$TMP" bin >/dev/null 2>&1; then
  REAL_TAR="$(command -v tar)"
  printf '#!/usr/bin/env bash\na=()\nfor x in "$@"; do [[ "$x" == --mode=* ]] || a+=("$x"); done\nexec %q "${a[@]}"\n' \
    "$REAL_TAR" > "$TMP/bin/tar"
  chmod +x "$TMP/bin/tar"
fi

run_scrape() {  # <name> -> RC, D (stdout.log, out/scrape-output.log, github_env)
  D="$TMP/$1"; mkdir -p "$D/work" "$D/out"; : > "$D/github_env"
  PATH="$TMP/bin:$PATH" SCRAPE_AUTOSAVE_INTERVAL=100000 GITHUB_ENV="$D/github_env" \
    bash "$HERE/scrape.sh" wy openstates/scrapers:latest "$D/work" "$D/out" '{}' main "" "" \
    > "$D/stdout.log" 2>&1
  RC=$?
}
run_ca() {  # <name> -> RC, D
  D="$TMP/$1"; mkdir -p "$D/work" "$D/out"; : > "$D/github_env"
  PATH="$TMP/bin:$PATH" GITHUB_ENV="$D/github_env" \
    bash "$HERE/scrape-ca.sh" "$D/work" "$D/out" latest 20272028 > "$D/stdout.log" 2>&1
  RC=$?
}
count() { grep -cF -- "$1" "$2"; }

echo "scrape.sh, a good scrape"
FAKE_BILLS=3 run_scrape ok
expect "exit 0" "$RC" 0
expect "no address in the step log" "$(leaks "$D/stdout.log")" ""
expect "no address in scrape-output.log" "$(leaks "$D/out/scrape-output.log")" ""
expect "both lines still there, masked (step log)" \
  "$(count 'external IP for this scraper run is: <hidden>' "$D/stdout.log")" 2
expect "both lines still there, masked (scrape-output.log)" \
  "$(count 'external IP for this scraper run is: <hidden>' "$D/out/scrape-output.log")" 2
expect "other lines unchanged" "$(count '21:35:56 INFO openstates: 2025-2026 session, fetched https://www.example.gov/hb1' "$D/out/scrape-output.log")" 1
expect "bill count still read from the log" "$(jq .objects.bill "$D/out/scrape-summary.json")" 3

echo "scrape.sh, docker fails every time"
FAKE_RUN_EXIT=7 run_scrape failed
expect "exit 1" "$RC" 1
expect "each of the 3 attempts seen as failed" "$(count 'scrape attempt' "$D/out/scrape-output.log")" 3
expect "SCRAPE_EXIT_CODE" "$(sed -n 's/^SCRAPE_EXIT_CODE=//p' "$D/github_env")" 1
expect "no address in the step log" "$(leaks "$D/stdout.log")" ""
expect "no address in scrape-output.log" "$(leaks "$D/out/scrape-output.log")" ""

echo "scrape-ca.sh, the scraper fails with exit 3"
FAKE_RUN_EXIT=3 run_ca ca-failed
expect "exit code 3 reported" "$(count 'California scrape failed with exit code 3' "$D/out/scrape-output.log")" 1
expect "SCRAPE_EXIT_CODE" "$(sed -n 's/^SCRAPE_EXIT_CODE=//p' "$D/github_env")" 3
expect "no address in the step log" "$(leaks "$D/stdout.log")" ""
expect "no address in scrape-output.log" "$(leaks "$D/out/scrape-output.log")" ""
expect "masked lines, download and scrape runs (4)" \
  "$(count 'external IP for this scraper run is: <hidden>' "$D/out/scrape-output.log")" 4

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
