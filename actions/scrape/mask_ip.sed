# Hides the runner's IP address in the scraper's output, before it reaches the step log
# (public) or scrape-output.log (parsed and quoted in summaries).
#
# Through its usual entrypoint (docker_entrypoint.sh) the openstates/scrapers image starts
# every run by printing
#   OS-level external IP for this scraper run is: <curl's answer>
#   Requests lib external IP for this scraper run is: <address>
#   Keep in mind IP may not be stable from request to request if using a proxy
# which on a self-hosted runner is that machine's own address, and on a proxy run the
# proxy's. curl runs without -f, so its answer can be a multi-line error page.
# Addresses are hidden on:
#   - every line from "external IP for this scraper run is:" to "Keep in mind IP may not
#     be stable" (with no closing line, to the end of the output: the safe side);
#   - any line with "external IP" in it (the requests line, or its error line);
#   - any line with "Unverified HTTPS request" in it (urllib3's InsecureRequestWarning,
#     which names the proxy's address on every request of a proxy run);
#   - any line with urllib3's connection errors in it ("HTTPConnectionPool(host='...'",
#     "HTTPSConnection(host='...'", "Connection to ... timed out"), which name the proxy
#     when a request through it fails.
# Every other line passes through byte for byte.
#
# An IPv4-mapped IPv6 address (::ffff:a.b.c.d) goes first, then IPv4, so the mapped form is
# hidden whole. An IPv6 address either has "::" next to at least one group, or eight
# groups, so a time like 21:35:56 is never taken for one.
#
# Run with `LC_ALL=C sed -u -E -f mask_ip.sed`: -u passes each line on as soon as it
# arrives (BSD/macOS and GNU sed both take -u and -E); LC_ALL=C because under a UTF-8
# locale BSD sed stops with "illegal byte sequence" on the first byte that isn't UTF-8.
# Test: bash test_mask_ip.sh
/external IP for this scraper run is:/,/Keep in mind IP may not be stable/b mask
/external IP/b mask
/Unverified HTTPS request/b mask
/Connection(Pool)?\(host='|Connection to .* timed out/b mask
b
:mask
s/::[fF]{4}:[0-9]{1,3}(\.[0-9]{1,3}){3}/<hidden>/g
s/[0-9]{1,3}(\.[0-9]{1,3}){3}/<hidden>/g
s/([0-9A-Fa-f]{1,4}:){7}[0-9A-Fa-f]{1,4}/<hidden>/g
s/[0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6}::([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?|::[0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6}/<hidden>/g
