# govbot

`govbot` enables distributed data analysis of government updates via a friendly terminal interface. Git repos function as datasets, including the legislation of all 47 states/jurisdictions.

## Quick Start

### 1. Install

```bash
sh -c "$(curl -fsSL https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.sh)"
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.ps1 | iex
```

It installs `govbot.exe` with four DLLs next to it (`vcruntime140.dll`, `vcruntime140_1.dll`, `msvcp140.dll`, `msvcp140_1.dll`). They are Microsoft's Visual C++ redistributable files, shipped with govbot so nothing has to be installed first. govbot needs Windows 10 (1903 or later) or Windows 11. It also uses `DirectML.dll`, which every Windows 10/11 desktop has, so Windows Server Core isn't supported.

### 2. Run govbot

```bash
govbot
```

That's it. If no `govbot.yml` exists, an interactive wizard walks you through setup:

1. **Sources** - Choose all 47 states or pick specific ones
2. **Tags** - Start with an example tag, or get an AI prompt to create your own
3. **Publishing** - RSS feeds configured automatically

The wizard creates `govbot.yml`, `.gitignore`, and a GitHub Actions workflow.

### 3. Run the pipeline

```bash
govbot
```

With `govbot.yml` present, running `govbot` executes the full pipeline:

1. Clones/updates legislation repositories (smart: only clones on first run, pulls after)
2. Tags bills based on your tag definitions
3. Generates RSS feeds in the `docs/` directory

### Other Commands

```bash
govbot clone all           # download all state legislation datasets
govbot clone il ca ny      # download specific states
govbot logs                # stream legislative activity as JSON Lines
govbot logs | govbot tag   # process and tag data
govbot build               # generate RSS feeds
govbot load                # load bill metadata into DuckDB
govbot index bills         # build the search index of downloaded bill text: keywords, then vectors for meaning (slow, resumable)
govbot index bills --stage bm25   # keywords only (seconds to minutes; vectors can be added later)
govbot index bills --dry-run   # only show which bills changed since the index was built
govbot index bills --jobs 2    # build two repos at once, model on two threads (default: by cores and free memory; or GOVBOT_JOBS)
govbot index status            # each repo's index, and whether the last build finished or was stopped
govbot query catalog --jurisdiction il   # every bill as one compact JSON row (cached; for the Desktop Explorer)
govbot query bill --jurisdiction il --identifier "HB 304"   # one bill in full, with its roll calls
govbot query passages --jurisdiction il --text "landlord raise rent mid-lease"   # passages of bill text, by words and meaning, one per bill (after `govbot index bills`)
govbot roster --state wy   # download who holds each seat (wy + federal) into govbot_data/roster/
govbot sign verify --keyring keyring.json msg.json   # check a P2P signed message
govbot locate              # address (on stdin) to your district numbers
govbot delete all          # remove all downloaded data
govbot update              # update govbot to latest version
govbot --help              # see all commands and options
```

### AI summaries: `govbot summarize`

`govbot summarize --jurisdiction il --bill "HB 1" --backend fake` writes a short summary of a
bill to `summaries.json` in your workspace (`<workspace>/country:us/state:il/sessions/<session>/summaries/`).
It reads the extracted bill text (`bill_content_*_extracted.txt`), or the official abstract when
there is no text, never the title alone, and says nothing for a bill with neither. Pick bills
with `--bill` (repeatable), `--tag NAME` (the bills a tag matched), `--limit N` or `--all`; a
whole state is never the default. A bill is run again only when its text, the prompt or the
model changed (`--force` overrides, `--dry-run` shows what would run). Progress is one JSON
line per bill on stderr, totals on stdout. `govbot query bill` and `query bills` return the
summary labelled "AI summary", and Desktop shows it the same way. **Only `--backend fake` exists
so far**: it repeats the bill's first sentence, to exercise everything else without a model.

### Signed messages: `govbot sign`

The first piece of P2P scraping and distribution: an ed25519 signed envelope (DSSE) that the
job list, a volunteer's result and a dataset's signed head all use. `src/signing.rs`.

```bash
govbot sign keygen --dir keys --name publisher          # keys/publisher.key (secret) + .pub
govbot sign trust --keyring keyring.json --public keys/publisher.pub --role work --note "govbot publisher"
govbot sign sign --key keys/publisher.key --type work work.json > work.signed.json
govbot sign verify --keyring keyring.json work.signed.json   # prints the payload; exit 1 if not trusted
```

A key only verifies for the roles the keyring gives it (`work`, `result`, `head`), so a volunteer's
`result` key can never sign a job list. A work list or head also carries a signed `subject` (a
dataset id, or `work`), `sequence`, `issued_at` and `expires_at`: `verify` refuses one that has
expired, and with `--state seen.json --subject us-wy-legislation` it also refuses a rollback (an older
sequence) or equivocation (the same sequence, different content). The state file fails closed: if it
is damaged, verify stops instead of starting over. On Windows a secret key must be written under your
user folder.

### Contribute a computer: `govbot contribute` (proof of concept)

Volunteers run OpenStates scrapes on their own machine instead of GitHub Actions. `src/contribute.rs`.

```bash
govbot contribute init                     # makes the worker key; send us the public key it prints
govbot contribute run --once --keyring keyring.json --work https://intake.example --intake https://intake.example
govbot contribute submit <run dir> --intake <dir or url>   # resend a run that failed to send
govbot contribute run --daemon --keyring keyring.json --work <url> --intake <url>  # keep going: each job once a day
govbot contribute status                   # running or not, last runs, bytes used, results waiting to send
govbot contribute service install --keyring keyring.json --work <url> --intake <url>  # systemd (Linux), launchd (macOS), a scheduled task (Windows)
govbot contribute service uninstall
govbot contribute land <result.json> --intake <dir> --work work.signed.json --keyring keyring.json \
  --existing <scraper repo>/_data/ar --out land        # publisher side; or --first-scrape
```

`run` takes a job from the publisher's signed job list that names this machine's key, scrapes it in
Docker (digest-pinned image, your own user, all caps dropped, read-only root, CPU, memory, disk and
time limits, a polite request rate), signs the result and sends it. The container can still reach
your local network until there is an egress policy. `land` checks the signature,
the tarball, the file shapes, the change against our data and a spot check of bill pages on the
state's own hosts. Exit 0 land, 2 hold, 1 reject, 3 could not check. Docker is required.

The daemon checks the work list every `--poll-minutes` (15), runs each job delegated to it at most
once every `--every-hours` (24), waits an hour after a failed run, resends finished results that
did not reach the intake (up to 72 hours old), keeps the last 5 run folders per job (never one still
waiting to be sent) and writes every step to `<home>/events.jsonl`. One daemon or `run --once` at a
time per `--home`. `service install` runs this govbot binary (or `--exe`), and refuses one in a temp
folder, a Homebrew Cellar path or a folder other users can write. A service on Linux stops at logout unless
lingering is on (`sudo loginctl enable-linger $USER`, for servers). On Windows it is a Task
Scheduler task for you alone (no admin): it starts at logon, runs while you are logged on (as Docker
Desktop does), with no window and at below-normal priority, and starts again within 5 minutes if it
stops. There the govbot it runs must be under your user folder or Program Files.

### The legislator roster

`govbot roster --state mn` saves the current legislators of Minnesota, plus Congress (`us`), to
`govbot_data/roster/<state>.json`. Each person has an Open States id, name, party, chamber and the
seat they hold (`district` exactly as Open States writes it; Congress members also carry `state`
and a `bioguide` id). The files are built from the public-domain Open States people data and published at
`https://getgovbot.org/roster/<state>.json`; govbot sends the saved ETag, so re-running
costs one small request when nothing changed. Change the source with `--url-base`.

Offline: build the files with `python3 scripts/build_people_roster.py --people-dir <openstates/people checkout>
--output /tmp/people.json --by-district /tmp/roster`, then `govbot roster --from-file /tmp/roster/wy.json`
for each file you want. Rust code reads a roster with `govbot::roster::load_roster(govbot_data, "wy")`.

The same command also saves who holds the elected executive offices, `govbot_data/roster/executive/<code>.json`
(published at `https://getgovbot.org/roster/executive/<code>.json`): the President and Vice President in `us`
(from unitedstates/congress-legislators `executive.json`), and a state's statewide officials plus its cities'
(Chicago's Mayor, City Clerk and City Treasurer) in the state's file, from Open States and, for offices no open
roster has, `scripts/executive_extra.yml`, where each entry links the office's own page and the day it was
checked. Every official carries `source_url`. Build them offline with `python3 scripts/build_executive_roster.py
--people-dir <openstates/people checkout> --congress-executive executive.json --outdir /tmp/executive`, then
`govbot roster --from-file /tmp/executive/il.json`. A jurisdiction with none published yet prints "none published yet".

`govbot roster --check-city` compares Chicago's alderperson roster (`roster/chi.json`, from DataMade, in the
Chicago council download) with the City of Chicago's own list (Data Portal, Ward Offices), which can be ahead of
it after an appointment or a new council. It reads the city's whole list (never one ward), saves the result
with when and where it came from in `roster/chi-city-check.json`, and never edits the roster; `govbot reps`
and `govbot audit` then give an alderperson whose ward the city lists for someone else a `city_list` with the
city's name. If the city's site can't be read, it fails and the last check stays.

### Audit your politicians: `govbot reps` and `govbot audit`

```bash
govbot reps  --state il --lower 12 --upper 6 --cd 7          # who represents that place (JSON)
echo "<street address>" | govbot reps --address-stdin --yes-send-to-census   # one request to the U.S. Census geocoder
govbot audit --state il --lower 12 --upper 6 --cd 7 --tags housing,schools [--since 90d]
govbot audit --state il --chamber lower --tags housing     # every seated member of one chamber (lower, upper, us_house, us_senate: the U.S. ones are national), to rank peers
govbot audit --state il --ward 42 --tags housing           # a Chicago alderperson, from the council's own data (repos/chi-legislation, roster/chi.json)
echo "41.88,-87.63" | govbot reps --state il --lower 12 --point-stdin   # the Chicago ward of a point, from <data>/wards/chicago.geojson
```

`reps` needs the rosters (`govbot roster --state il`). `audit` reads only the bills named in the
`govbot tag` files for the issues you ask for, then lists, for each politician, what they sponsored
and co-sponsored, their roll-call votes (yes, no, didn't vote) with the roll call's result, the share of
roll calls missed, and a newest-first feed. Every item carries its citation and the name-match
confidence; names that cannot be matched safely are listed under `unmatched`, never guessed. An issue
with no definition in `govbot.yml` is skipped and noted. Each entry also has `attendance`: every roll call
of the current session (not only the issues'), with each missed one listed and cited. Chicago aldermen are
read by the council's own voter ids, and items the council flags `routine` count for attendance only. `executives` lists the elected executives of the place (President and Vice President, the state's officials,
and the city's for a `--ward`) with only what the records show for each office, cited: signatures and vetoes
(the bill's `executive-*` actions) for a President or Governor, tied Senate votes that passed for the Vice
President, and council matters a Mayor or City Clerk introduced. Other offices are `covered: false`. Output shapes: `schemas/govbot.reps.schema.json`,
`schemas/govbot.audit.schema.json`.

### Built-in issue topics: `govbot issues`

```bash
govbot issues --list                        # the fifteen topics as JSON
govbot issues --add housing,schools         # write them into ./govbot.yml (existing topics are kept)
govbot issues --define renter-protections --description "Eviction limits, rent caps" [--keywords a,b]   # a topic of your own, same threshold; keywords default to the description's words
govbot issues --remove housing,renter-protections   # take topics out of govbot.yml (comments kept); prints {removed, missing}; tag files already made stay
```

Tuning one topic (what Desktop's "Improve tagging quality" and the MCP's `sample_topic_bills`,
`measure_topic_definition` and `save_topic_definition` run):

```bash
govbot issues --show housing                  # its definition, whether it's a built-in changed here ("tuned"), and its history
govbot query catalog --jurisdiction il | jq -c '.bills[]' \
  | govbot issues --score housing --with prop.yml   # one JSON line per bill: score and match now and with prop.yml, split train/heldout; writes nothing
govbot issues --replace housing --with prop.yml [--evidence ev.json]   # write it; the old one goes in govbot_data/issues/changelog.jsonl
govbot issues --replace housing --with builtin  # back to the built-in definition
govbot issues --undo housing                  # put back the definition from before the latest change
```

`--score` also reads `govbot logs --join bill` lines. Each bill's split is fixed by its id, so a
proposal can be measured on held-out bills nobody looked at while writing it. A built-in topic
changed this way stays as it is (`--add` leaves it alone) until it is replaced with `builtin`.
`--undo` refuses when the topic was edited by hand after its last recorded change.

The fifteen (housing, schools, policing, climate, taxes, health, transit, guns, abortion, immigration, labor, voting, lgbtq, government, technology)
carry `include_keywords` and a 0.72 threshold; without keywords a topic matches almost nothing. Desktop's issue
chips and the MCP's `save_my_values` (`presets`) both use this one list (`src/issues.rs`).

### Find your districts: `govbot locate`

```bash
echo "345 Kellogg Blvd W, Saint Paul, MN 55102" | govbot locate
govbot locate --manual mn sldu:65 sldl:65b cd:4    # no lookup at all
```

Your address goes to the U.S. Census Bureau's free geocoder from your computer; govbot keeps only your district numbers.

The address is read from stdin (never an argument, so it stays out of your shell history and process list), sent once over HTTPS, and never written, logged or printed. Of the Census's answer govbot keeps only a `home:` block in `govbot.yml` (comments and other keys are left alone) and prints the same JSON:

```yaml
home:
  state: mn
  divisions:
  - {ocd: ocd-division/country:us/state:mn/sldl:65b, kind: sldl, vintage: ACS2025_Current, layer: 2024 State Legislative Districts - Lower}
  resolved_at: 2026-11-29T12:00:00Z
```

- `--vintage auto` (default) uses the Census's `ACS2025_Current` vintage (119th Congress) until 2027-01-03, then `Current_Current`. Pass a vintage name to override.
- `--dry-run` prints without writing `govbot.yml`.
- Exit code 3 means the Census found no match (check the street and ZIP, or use `--manual`); 4 means the Census service could not be reached.
- Nebraska has only an upper chamber and DC only wards (recorded as `sldu`); at-large seats are `cd:at-large`; named districts (Massachusetts, New Hampshire, Vermont) are kept as lowercase slugs such as `14th_suffolk`.

## Contribute

This is Rust land, & it uses `just`. `just setup` to start, and then `just govbot ...` to develop the cli.

### Prerequisites

1. **Rust & Cargo**: Install the [Rust Toolchain](https://rustup.rs/)
2. **Just**: Install the task runner: `cargo install just`

### Development Workflow

Use `just govbot ...` as your cli "dev" environment.

### Other Useful Commands

- `just` - See all available tasks
- `just test` - Run all tests
- `just review` - Review snapshot test changes
- `just mocks [LOCALES...]` - Update mock data for testing

We build snapshots off `examples`. Add examples to make a test.

## Advanced

```bash
GOVBOT_REPO_URL_TEMPLATE="https://gitsite.com/org/{locale}.git" govbot ...
```

## Working with Logs

The `govbot logs` command outputs JSON Lines (JSONL) format, making it easy to pipe to tools like `jq`, `yq`, and `jl` for filtering, transformation, and pretty-printing, and even sending to AI CLI tools like `claude`.

### Basic Usage

```bash
# Easiest way with smart defaults
govbot logs

# Get more args and their help
govbot logs --help
```

### modular CLI Examples

#### Output as YAML with `yq`

Convert JSON Lines to prettified YAML:

```bash
# Output prettified yaml
just govbot logs | yq -p=json -o=yaml '.'

# Multiple documents (separated by ---)
govbot logs --repos="il" --limit=10 --filter=default | yq -p json -P
```

#### Filtering with `jq`

Filter and transform JSON Lines:

```bash
# Filter by specific fields
govbot logs| jq 'select(.log.action.classification[] == "passage")'

# Extract specific fields
govbot logs | jq '{bill_id: .log.bill_id, date: .log.action.date, description: .log.action.description}'

# Count by bill
govbot logs | jq -s 'group_by(.log.bill_id) | map({bill_id: .[0].log.bill_id, count: length})'

# Filter by date range
govbot logs | jq 'select(.timestamp >= "20250301" and .timestamp <= "20250331")'
```

#### Using `jl` (JSON Lines processor)

`jl` is specifically designed for JSON Lines:

```bash
# Pretty print JSON Lines
govbot logs | jl

# Filter with jl
govbot logs | jl 'select(.log.action.classification[] == "passage")'
```

### Combining Tools

Chain multiple tools for powerful data processing:

```bash
# Filter with jq, then convert to YAML
govbot logs --repos="il" --limit=100 | \
  jq 'select(.log.action.classification[] == "passage")' | \
  yq -p json -P

# Extract and format specific fields, then output as YAML
govbot logs --repos="il" --limit=10 | \
  jq '{bill: .log.bill_id, action: .log.action.description, date: .log.action.date}' | \
  yq -p json -P

# Aggregate data with jq, then format as YAML array
govbot logs --repos="il" --limit=100 | \
  jq -s 'group_by(.log.bill_id) | map({bill_id: .[0].log.bill_id, actions: length})' | \
  yq -P
```

### Advanced Examples

```bash
# Find all bills with multiple actions in a single day
govbot logs --repos="il" --limit=1000 | \
  jq -s 'group_by(.log.bill_id + .timestamp) | map(select(length > 1)) | flatten'

# Extract action classifications and count them
govbot logs --repos="il" --limit=1000 | \
  jq -r '.log.action.classification[]?' | \
  sort | uniq -c | sort -rn

# Join with bill metadata and filter by title
govbot logs --repos="il" --limit=10 --join=bill | \
  jq 'select(.bill.title | contains("Education"))' | \
  yq -p json -P
```

## Generating RSS Feeds

Generate RSS feeds using the `govbot publish` command, which reads from `govbot.yml` configuration.

**Note:** The Python scripts have been replaced by a Rust implementation. Use `govbot publish` instead.

## Publishing RSS Feeds

Generate RSS feeds for each tag defined in `govbot.yml` using the declarative publishing system.

### Quick Start

1. **Configure `govbot.yml`** with your tags and publish settings:

   ```yaml
   repos:
     - all
   tags:
     lgbtq:
       description: "Legislation related to LGBTQ+ issues..."
   publish:
     base_url: "https://yourusername.github.io/repo-name"
     output_dir: "feeds"
   ```

2. **Generate RSS feed:**

   ```bash
   govbot publish
   ```

3. **Generate feed for specific tags:**

   ```bash
   govbot publish --tags lgbtq education
   ```

4. **Customize output:**
   ```bash
   govbot publish --output-dir ./feeds --limit 100
   ```

### Configuration

The `publish:` section in `govbot.yml` supports:

- `base_url`: Base URL for RSS feed links (required for GitHub Pages)
- `output_dir`: Directory where RSS feeds are generated (default: `feeds`)
- `limit`: Maximum entries per feed (optional)

### Per-Tag Customization

Tags can override default RSS feed settings:

```yaml
tags:
  lgbtq:
    description: "..."
    rss_title: "LGBTQ+ Legislation Updates" # Optional
    rss_description: "Custom description" # Optional
```

## Using DuckDB

Query the cloned repos with DuckDB! See [DUCKDB.md](./DUCKDB.md) for detailed examples.

### Quick Start (Command Line)

```sql
-- Load JSON extension
INSTALL json;
LOAD json;

-- Query all bill metadata
SELECT *
FROM read_json_auto('~/govbot_data/repos/**/bills/*/metadata.json')
LIMIT 10;
```

### Using DuckDB UI

Load data into a database file and open in the web UI:

```bash
# Load all data into a database (default: govbot.duckdb)
govbot load

# Or specify a custom database file
govbot load --database my-bills.duckdb

# With memory limit and thread settings
govbot load --memory-limit 32GB --threads 8

# Open in DuckDB UI (opens in your browser)
duckdb --ui govbot.duckdb
```

### Learn More

See [DUCKDB.md](./DUCKDB.md) for comprehensive examples including:
- Working with JSON arrays and nested data
- Cross-state analysis queries
- Sponsor analysis
- Exporting to CSV/Parquet
- Performance optimization tips
