# Hides the runner's IP address in the scraper's output, before it reaches the step log
# (public) or scrape-output.log (parsed and quoted in summaries).
#
# The openstates/scrapers image starts every run by printing
#   OS-level external IP for this scraper run is: <address>
#   Requests lib external IP for this scraper run is: <address>
# which on a self-hosted runner is that machine's own address, and on a proxy run the
# proxy's. Only lines with "external IP" in them are touched; every other line passes
# through byte for byte. An IPv4-mapped IPv6 address (::ffff:a.b.c.d) goes first, then
# IPv4, so the mapped form is hidden whole. An IPv6 address either has "::" or eight
# groups, so a time like 21:35:56 is never taken for one.
#
# Run with `sed -u -E -f mask_ip.sed` (BSD/macOS and GNU sed both take -u and -E), so each
# line goes on as soon as it arrives. Test: bash test_mask_ip.sh
/external IP/{
s/::[fF]{4}:[0-9]{1,3}(\.[0-9]{1,3}){3}/<hidden>/g
s/[0-9]{1,3}(\.[0-9]{1,3}){3}/<hidden>/g
s/([0-9A-Fa-f]{1,4}:){7}[0-9A-Fa-f]{1,4}/<hidden>/g
s/([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?::([0-9A-Fa-f]{1,4}(:[0-9A-Fa-f]{1,4}){0,6})?/<hidden>/g
}
