# Failed pages in a scrape log (scrape.sh's SCRAPE_LOG: the scraper's own output). One line out per
# failure: "named<TAB><bill identifier>" when the line names the bill, "unnamed<TAB><pattern><TAB>
# <line>" when it doesn't. Lines that aren't failures print nothing. Run with LC_ALL=C (BSD awk
# stops on a non-UTF-8 byte otherwise): LC_ALL=C awk -f failed_pages.awk <log>
#
# Why: a bill missing from a complete scrape is removed only after 3 nights in a row on which
# every failed page was named and none was that bill (Ruth, 2027-01-02). A failure that names no
# bill may be any bill, so that night counts toward no one's removal.
#
# Named (the bill is in the line):
#   N1 "ERROR openstates: Bill HB 504 did not scrape due to the page scraping error. Skip" (PA)
#   N2 "WARNING openstates: Skipping SB 836 https://..., No title found" (PA): the id is what
#      comes before the first " http"
#   N3 "SKIPPED BILL: HB 30 -- <message>" (the convention FL's scraper started): the id is what
#      comes before the first " -- "
# Not failures (explicit):
#   X1 "WARNING scrapelib: sleeping for 10 seconds before retry", also with the error first
#      ("WARNING scrapelib: got HTTPSConnectionPool(...): Read timed out. ... sleeping for 10
#      seconds before retry"): a retry; a page that still fails after its last try gets its own
#      line (N1 on PA, or a traceback)
#   X2 "WARNING openstates: There was an error in scraping <url> Retry 2: ..." (PA): the same, a
#      try; on PA every such page then ends in N1 or loads
# Unnamed failures (anything else that looks like one; when unsure, a line counts as one):
#   U1 a logging line at ERROR or CRITICAL ("12:00:00 ERROR <logger>: ...")
#   U2 a logging line at WARNING that says error, fail, skip, unable, could not, couldn't, timed
#      out or timeout (NV: "Encountered error fetching Bill Overview for ..., skipping <url>")
#   U3 "Skipping" or "SKIPPED BILL" that N2 or N3 can't read an id from
#   U4 a Python traceback ("Traceback (most recent call last):")
#   U5 an exception line at the start of a line ("scrapelib.HTTPError: 500 while retrieving ...")
#   U6 scrape.sh's own "scrape attempt N failed"
# (No apostrophes in this file's code: scrape.sh's tests pass it around in quotes.)
function upto(s, t,   j) { j = index(s, t); return j ? substr(s, 1, j - 1) : s }
function trim(s) { sub(/^[ \t]+/, "", s); sub(/[ \t\r]+$/, "", s); return s }
function named(id) { id = trim(id); if (id == "") return 0; print "named\t" id; return 1 }
function unnamed(p) { print "unnamed\t" p "\t" $0 }
{
  line = $0; low = tolower(line)
  # N1
  if ((i = index(line, " did not scrape due to ")) && match(substr(line, 1, i), /[ \t]Bill /)) {
    if (named(substr(line, RSTART + 6, i - RSTART - 6))) next
  }
  # N2
  if ((i = index(line, " Skipping "))) {
    r = substr(line, i + 10)
    if (index(r, " http") > 1 && named(upto(r, " http"))) next
    unnamed("U3 Skipping with no id"); next
  }
  # N3
  if ((i = index(line, "SKIPPED BILL:"))) {
    if (named(upto(substr(line, i + 13), " -- "))) next
    unnamed("U3 SKIPPED BILL with no id"); next
  }
  # X1, X2
  if (line ~ /WARNING scrapelib: .*sleeping for [0-9.]+ seconds before retry/) next
  if (line ~ /There was an error in scraping .* Retry [0-9]+:/) next
  # U1, U2
  if (line ~ /[0-9][0-9]:[0-9][0-9]:[0-9][0-9] (ERROR|CRITICAL) /) { unnamed("U1 ERROR line"); next }
  if (line ~ /[0-9][0-9]:[0-9][0-9]:[0-9][0-9] WARNING / &&
      low ~ /error|fail|skip|unable|could not|couldn.t|timed out|timeout/) { unnamed("U2 WARNING about a failure"); next }
  # U4, U5, U6
  if (line ~ /Traceback \(most recent call last\)/) { unnamed("U4 traceback"); next }
  if (line ~ /^[A-Za-z_][A-Za-z0-9_.]*(Error|Exception)(:|$)/) { unnamed("U5 exception"); next }
  if (line ~ /scrape attempt [0-9]+ failed/) { unnamed("U6 scrape attempt failed"); next }
}
