"""What a failed run died of, read from its job log (build plan, progress line 2026-12-10 02:15 UTC).

Pure: text in, text out, so it can be tested on saved logs.

- `last_exception(log)`: the last Python exception line in a job log ("scrapelib.HTTPError: 429 while
  retrieving https://..."), timestamps stripped, cut to 2000 characters (`short()` cuts it to 200 for the
  daily log); None when there is none.
- `cause_key(failure)`: the part of a failure that two runs must share to have the same cause. Failures
  are grouped by it before anything is called a fleet problem: on 2026-12-08 AK 34 and WI 2025 both got a
  429, but from two different sites, and NY 2025-2026 failed on New York's API change. Three causes, not one.
"""
import re

MAX_LINE = 200    # shown in the daily log (short())
MAX_KEEP = 2000   # kept for the cause key: a proxy's "Tunnel connection failed: 407" comes after 200 characters
# GitHub's job logs start every line with an ISO timestamp: "2026-12-08T20:49:53.1134676Z ".
STAMP = re.compile(r"^\ufeff?(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.\d+)?Z ?")
# A Python exception line by its name, for a log with no traceback: "pkg.mod.SomeError: message".
EXCEPTION = re.compile(r"^((?:[A-Za-z_]\w*\.)*[A-Za-z]\w*(?:Error|Exception|Exit|Interrupt|Timeout|timeout|Scrape"
                       r"|Redirects))(?::\s*(.*))?$")
# Any exception line: a dotted name, then optionally ": message" (the line that ends a traceback).
ANY_EXCEPTION = re.compile(r"^((?:[A-Za-z_]\w*\.)*[A-Za-z_]\w*)(?::\s*(.*))?$")
TRACEBACK = "Traceback (most recent call last):"
LOG_LEVELS = {"DEBUG", "INFO", "WARNING", "WARN", "ERROR", "CRITICAL", "FATAL", "NOTICE"}
# Log output interleaved with a traceback: "04:59:26 INFO openstates: …", "WARNING:scrapelib:…".
LOG_LINE = re.compile(r"^(?:\d\d:\d\d:\d\d[ ,.]|(?:DEBUG|INFO|WARNING|WARN|ERROR|CRITICAL|FATAL|NOTICE)[: ])")
# A class name as Python prints one defined in __main__ ("ScrapeAbort"), ending a traceback.
CLASS_NAME = re.compile(r"^[A-Z]\w*[a-z]\w*$")
# An undotted exception (a builtin, or one defined in __main__) by its name's ending.
BUILTIN_END = re.compile(r"(?:Error|Exception|Warning|Exit|Interrupt|Iteration|Timeout)$")


def exception_shaped(name):
    """Whether a name looks like an exception class, so a log line inside a traceback isn't taken for one
    ("WARNING:scrapelib:sleeping 10 s", review #464, second 6): a dotted name ending in a class name
    (scrapelib.HTTPError, openstates.exceptions.EmptyScrape) or in error/timeout (socket.timeout,
    socket.gaierror); an undotted one ending like a builtin (KeyError, SystemExit, StopIteration)."""
    parts = name.split(".")
    if parts[0] in LOG_LEVELS:
        return False
    last = parts[-1]
    if len(parts) > 1:
        return (last[:1].isupper() and any(c.islower() for c in last)) or bool(re.search(r"(?:error|timeout)$", last))
    return bool(BUILTIN_END.search(last))
URL_HOST = re.compile(r"https?://([^/\s'\"?#]+)")
URL = re.compile(r"https?://\S+")
STATUS = re.compile(r"\b([1-5]\d\d)\b")
# Run-specific parts of a message: memory addresses ("object at 0x7f8b2c1d9e50") and temporary paths
# ("/tmp/tmpk3j_x9ab/bills.json"), which differ every run.
HEX = re.compile(r"\b0x[0-9a-fA-F]+\b")
TMP_PATH = re.compile(r"(?:/private)?(?:/tmp|/var/folders|/home/runner/work/_temp)/[^\s'\":,)]+")
# A scraper class before a method call: "NewYork.get_session_list(", "Ohio.get_session_list(".
NAME_BEFORE_DOT = re.compile(r"\b[A-Z]\w*(?=\.\w+\()")


UNREAD = "log not read"  # the cause of a failure whose log wasn't read: never a confirmed shared cause

# Keys that say how runs failed, not what they died of: runs sharing one aren't shown to share a cause.
NO_FAILED_JOB = "no failed job"  # the run failed, but none of its jobs did (one cancelled, e.g. by timeout-minutes)
NO_FAILED_STEP = "no failed step"  # the job failed, but none of its steps did (e.g. the runner lost contact)
GENERIC = ("stuck", "cancelled", "timed out", NO_FAILED_JOB, NO_FAILED_STEP)
GENERIC_PREFIXES = ("no exception; failed in step ", "failure type ")


def specific(key):
    """Whether a cause key names what happened (an exception), so that runs sharing it share a cause. "log
    not read", "no exception; failed in step X", stuck, cancelled, timed out and "failure type X" don't."""
    return bool(key) and key != UNREAD and key not in GENERIC and not key.startswith(GENERIC_PREFIXES)


# Through a CONNECT proxy, requests says "ProxyError: HTTPSConnectionPool(host='x', …) … (Caused by
# ProxyError('Unable to connect to proxy', OSError('Tunnel connection failed: 407 Proxy Authentication
# Required')))": no https://, so it's found by its words, and keyed without the site (it's our proxy).
PROXY_STATUS = re.compile(r"Tunnel connection failed: ([1-5]\d\d)|\b(407) Proxy Authentication Required")

# HTTP statuses that come from our side (the proxy), not from the state's site.
OURS = {"407"}
# Statuses that could be ours or the site's: the same one from several sites on one day is reported as
# possibly shared (judge.py), never as a confirmed fleet problem.
MAYBE_SHARED = re.compile(r"^(\S+) (403|5\d\d) (\S+)$")


def code(text):
    """Text from a log as a markdown code span, so the daily log and issue show it as written: `__VIEWSTATE`
    isn't bold, `#123` doesn't link an issue, `@name` doesn't notify anyone. A backtick in the text gets a
    longer fence."""
    text = " ".join(str(text).split())
    longest = max((len(m) for m in re.findall(r"`+", text)), default=0)
    fence = "`" * (longest + 1)
    pad = " " if text.startswith("`") or text.endswith("`") else ""
    return f"{fence}{pad}{text}{pad}{fence}"


def last_exception(log, window=None):
    """The last Python exception line in a job log, or None.

    `window`: the failed step's (start, end[, start_exclusive]), "YYYY-MM-DDTHH:MM:SS" UTC, from the jobs
    API; start_exclusive when the step before ended in the start second. Only the lines stamped within it
    are read (the log names steps by their commands, not their names), so an exception
    another step caught and logged is never this failure's cause (review #464, second 2). None: the whole log.

    First choice: the line that ends the last traceback (the first unindented line after "Traceback (most
    recent call last):"), whatever the exception is called: EmptyScrape, ReadTimeout, socket.timeout.
    Only with no traceback in the log: the last line that looks like an exception by its name."""
    from_traceback, by_name, in_tb, t = None, None, False, None
    for raw in (log or "").splitlines():
        stamp = STAMP.match(raw)
        if stamp:
            t = stamp.group(1)
        if window and not (t and (t > window[0] if len(window) > 2 and window[2] else t >= window[0])
                           and t <= window[1]):
            in_tb = False
            continue
        line = STAMP.sub("", raw).rstrip()
        text = line.strip()
        if text == TRACEBACK:
            in_tb = True
            continue
        if in_tb:
            if not text or line[:1] in (" ", "\t"):
                continue  # the frames ("  File ...", "    raise ...")
            if LOG_LINE.match(text):
                continue  # log output interleaved with the traceback
            # The first other unindented line ends the traceback: Python prints the exception there. GitHub's
            # "Error: Process completed with exit code 1." is never it (review #464, third 4); a line that
            # isn't an exception leaves this traceback without one, and an earlier one isn't named instead.
            in_tb = False
            m = ANY_EXCEPTION.match(text)
            name = m and m.group(1)
            ok = name and name != "Error" and (exception_shaped(name) or CLASS_NAME.match(name))
            from_traceback = text if ok else None
            continue
        m = EXCEPTION.match(text)
        if m and m.group(1) != "Error":  # "Error: Process completed with exit code 1" is GitHub's, not Python's
            by_name = text
    found = from_traceback or by_name
    if found and len(found) > MAX_KEEP:
        found = found[:MAX_KEEP - 1] + "…"
    return found


def short(line):
    """An exception line cut for the daily log."""
    return line if len(line) <= MAX_LINE else line[:MAX_LINE - 1] + "…"


def cause_key(failure):
    """The shared part of a failure, from fetch.py's run["failure"]: {"line", "step", "log_error"}.

    HTTP errors: the exception class, the status and the site ("scrapelib.HTTPError 429 www.akleg.gov").
    Other exceptions: the class and the message with URLs, numbers and scraper class names taken out.
    No exception in the log: the step that failed. Log not read (or never fetched): "log not read".
    """
    failure = failure or {}
    line = failure.get("line")
    if line:
        m = ANY_EXCEPTION.match(line.rstrip("…")) or re.match(r"^([^:]+)(?::\s*(.*))?$", line.rstrip("…"))
        cls, msg = m.group(1).strip(), m.group(2) or ""
        proxy = PROXY_STATUS.search(msg)
        if proxy or cls.rsplit(".", 1)[-1] == "ProxyError":  # our proxy, whichever site was asked
            return f"{cls} {proxy.group(1) or proxy.group(2)}" if proxy else f"{cls} (proxy)"
        host = URL_HOST.search(msg)
        if host:
            status = STATUS.search(URL.sub("", msg))
            if status and status.group(1) in OURS:  # our proxy's answer, whichever site was asked
                return f"{cls} {status.group(1)}"
            return " ".join(x for x in (cls, status and status.group(1), host.group(1).lower()) if x)
        msg = URL.sub("<url>", msg)
        msg = HEX.sub("<addr>", msg)  # before the digits: "0x7f8b2c" would keep its letters (review #464, third 3)
        msg = TMP_PATH.sub("<tmp>", msg)
        msg = NAME_BEFORE_DOT.sub("<scraper>", msg)
        msg = re.sub(r"\d+", "#", msg)
        return f"{cls}: {' '.join(msg.split())}".rstrip(": ")
    if failure.get("no_failed_job"):
        return NO_FAILED_JOB
    if failure.get("no_failed_step"):
        return NO_FAILED_STEP
    if failure.get("log_error"):
        return UNREAD  # the step is known, but not what happened in it: never a confirmed cause
    if failure.get("step"):
        return f"no exception; failed in step {failure['step']}"
    return UNREAD
