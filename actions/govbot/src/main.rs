use clap::{Parser, Subcommand};
use govbot::{git, layout};
use govbot::{TagMatcher, hash_text, TagFile, TagFileMetadata, BillTagResult};
use govbot::selectors::ocd_files_select_default;
use govbot::publish::{load_config, get_repos_from_config, filter_by_tags, deduplicate_entries, sort_by_timestamp};
use govbot::rss;
use futures::StreamExt;
use futures::stream;
use std::io::{self, Write, BufRead, BufReader};
use std::path::PathBuf;
use serde_json;
use jwalk::WalkDir;
use std::fs;
use std::process::Command as ProcessCommand;
use std::collections::HashMap;

/// Write a line to stdout, gracefully handling broken pipe errors
/// This is essential for piping to tools like yq, jq, etc.
fn write_json_line(line: &str) -> io::Result<()> {
    let mut stdout = io::stdout();
    match writeln!(stdout, "{}", line) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
            // Broken pipe is expected when downstream tool closes early (e.g., yq, head, etc.)
            return Ok(());
        }
        Err(e) => return Err(e),
    }
    match stdout.flush() {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
            // Broken pipe is expected when downstream tool closes early
            return Ok(());
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct CloneResult {
    locale: String,
    result: String, // "cloned", "pulled", "no_updates", "failed"
    position: String, // "1/37"
    size: Option<String>,
    local_size: Option<String>,
    final_size: Option<String>,
    error: Option<String>,
}

/// Type-safe, functional reactive processor for pipeline log files
#[derive(Parser, Debug)]
#[command(name = "govbot", bin_name = "govbot")]
#[command(about = "Process pipeline log files with type-safe reactive streams")]
#[command(version = env!("GOVBOT_VERSION_LONG"))]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Clone or pull data pipeline repositories (default: updates existing repos)
    /// Clones if repository doesn't exist, pulls if it does
    /// Use "govbot clone all" to clone all repos, or "govbot clone <repo>" for specific repos
    Clone {
        /// Repository names to clone/pull (e.g., usa, il, ca, or "all" for all repos). If not specified, updates existing repos.
        /// Add `:current` for only the current session (il:current) or `:archive` for only earlier sessions (il:archive).
        #[arg(num_args = 0..)]
        repos: Vec<String>,

        /// Directory containing repositories (default: $CWD/govbot_data/repos, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// GitHub token for authentication (can also use TOKEN env var)
        #[arg(long)]
        token: Option<String>,

        /// Number of parallel operations (default: 4, or GOVBOT_JOBS env var)
        #[arg(long)]
        parallel: Option<usize>,

        /// Show verbose git output
        #[arg(long)]
        verbose: bool,

        /// List available repos instead of cloning/pulling
        #[arg(long)]
        list: bool,

        /// With --list: print JSON describing each locale's repos (current/archive part,
        /// cloned, size) in the repos directory, so other programs (Govbot Desktop) can read it
        #[arg(long)]
        json: bool,

        /// With --list --json: skip measuring folder sizes (`size_bytes` is null). Measuring walks
        /// every file of every cloned repo, which takes tens of seconds for big ones on a slow disk
        #[arg(long = "no-sizes", requires = "json")]
        no_sizes: bool,
    },

    /// Compute which bills changed since each index was last built (index builders come later).
    /// Prints `{repos:[{repo, kind, added, changed, removed}]}` for every cloned repo.
    Index {
        /// Which index: bills | people | all
        #[arg(value_parser = ["bills", "people", "all"], default_value = "all")]
        kind: String,

        /// Directory containing repos/ (default: $CWD/govbot_data, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// Record the current state as built, so the next run reports no changes
        #[arg(long)]
        commit_manifest: bool,

        /// List bill ids instead of counts
        #[arg(long)]
        ids: bool,
    },

    /// Query cloned legislation and get back a bounded, cited JSON answer.
    ///
    /// Unlike `logs`, which streams every matching record, `query` caps its output
    /// and reports what it left out. Every row carries the repository, commit, and
    /// path it came from. Every response reports what the data does and does not
    /// cover, so an empty result is never mistaken for an absence of action.
    ///
    /// Jurisdictions may be given as Open Civic Data identifiers or as locale
    /// codes: `ocd-jurisdiction/country:us/state:il/government`,
    /// `ocd-division/country:us/state:il/sldl:4`, or simply `il`.
    Query {
        /// What to ask for: bills | votes | people | coverage | catalog | bill
        /// (catalog: every bill as a compact row, uncapped and cached; takes only
        /// --jurisdiction, --session, --govbot-dir and --tags-dir.
        /// bill: one bill in full with its roll calls; needs one --jurisdiction and
        /// --identifier, takes --session)
        #[arg(value_parser = ["bills", "votes", "people", "coverage", "catalog", "bill"])]
        kind: String,

        /// Jurisdictions, as OCD ids or locale codes (default: everything cloned)
        #[arg(long = "jurisdiction", num_args = 0.., value_delimiter = ',')]
        jurisdictions: Vec<String>,

        /// Restrict to one legislative session
        #[arg(long)]
        session: Option<String>,

        /// Restrict to one bill, by identifier
        #[arg(long)]
        identifier: Option<String>,

        /// A legislator name to match against sponsors and voters
        #[arg(long)]
        person: Option<String>,

        /// A tag from govbot.yml, used to rank and filter by relevance (bills and votes only)
        #[arg(long)]
        tag: Option<String>,

        /// Minimum tag score (default: the tag's own threshold; bills and votes only)
        #[arg(long = "min-score")]
        min_score: Option<f64>,

        /// How sure a name match must be before anything is attributed
        #[arg(long = "min-confidence", default_value = "medium",
              value_parser = ["any", "medium", "high", "exact"])]
        min_confidence: String,

        /// Free-text match against identifier, title, abstract, and subjects
        #[arg(long)]
        text: Option<String>,

        /// Restrict to bills carrying this subject
        #[arg(long)]
        subject: Option<String>,

        /// Votes only: motion text contains this, case-insensitive (e.g. "third reading")
        #[arg(long)]
        motion: Option<String>,

        /// Votes only: the chamber that voted: upper | lower (senate | house accepted)
        #[arg(long)]
        chamber: Option<String>,

        /// Maximum rows to return (default: 20; not for catalog, which returns every bill)
        #[arg(long)]
        limit: Option<usize>,

        /// Directory containing repositories (default: $CWD/govbot_data/repos)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// Directory `govbot tag` wrote to (default: current directory)
        #[arg(long = "tags-dir")]
        tags_dir: Option<String>,
    },

    /// Write short AI summaries of bills (shown labelled as AI by Desktop and `govbot query`)
    ///
    /// Summaries are saved to `summaries.json` in the workspace. It works on the bills you
    /// choose, because a model takes seconds to minutes per bill. A bill is re-run only when
    /// its text, the prompt or the model changed.
    Summarize {
        /// Jurisdictions, as OCD ids or locale codes (default: everything cloned)
        #[arg(long = "jurisdiction", num_args = 0.., value_delimiter = ',')]
        jurisdictions: Vec<String>,

        /// Restrict to one legislative session
        #[arg(long)]
        session: Option<String>,

        /// A bill to summarize, by identifier (`HB 1`) or folder name (`HB0001`); repeatable
        #[arg(long = "bill")]
        bills: Vec<String>,

        /// Only the bills this tag matched (see `govbot tag`)
        #[arg(long)]
        tag: Option<String>,

        /// At most this many bills
        #[arg(long)]
        limit: Option<usize>,

        /// Every bill in scope (a whole state is a long run on a real model)
        #[arg(long)]
        all: bool,

        /// Write summaries again even if the bill, prompt and model are unchanged
        #[arg(long)]
        force: bool,

        /// Say what would be summarized and write nothing
        #[arg(long = "dry-run")]
        dry_run: bool,

        /// Which model runs: `fake` (no model; repeats the bill's first sentence, for trying
        /// the plumbing). Real models are not built yet.
        #[arg(long, default_value = "auto")]
        backend: String,

        /// The whole prompt, in characters (gemma3:4b answers nothing past ~21,000)
        #[arg(long = "max-chars", default_value_t = govbot::summarize::MAX_PROMPT_CHARS)]
        max_chars: usize,

        /// Directory containing repositories (default: $CWD/govbot_data/repos)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// The workspace folder summaries are kept in (default: current directory)
        #[arg(long = "tags-dir")]
        tags_dir: Option<String>,
    },

    /// Process and display pipeline log files
    Logs {
        /// Repos to output (default: `all`) `--repos="il,ca"`
        #[arg(long, num_args = 0..)]
        repos: Vec<String>,
    
        /// Per repo limit (default: 100) options: `none` | number
        #[arg(long, default_value = "100")]
        limit: String,

        /// Join additional datasets (default: `bill,tags`) options: `bill`, `tags`, `bill,tags`, etc.
        #[arg(long, default_value = "bill,tags")]
        join: String,

        /// Select/transform fields (default: `default`) - applies extract_text_from_json transformation
        #[arg(long, default_value = "default", value_parser = ["default"])]
        select: String,

        /// Filter log entries based on per-repo AI generated filters (default: `default`) options: `default` | `none`
        #[arg(long, default_value = "default", value_parser = ["default", "none"])]
        filter: String,

        /// Sort order (default: DESC) options: `ASC` | `DESC`. Sets the order sessions and bills are read in (numbers in names compare as
        /// numbers), so `--limit` keeps the first N records in that order: newest sessions first by default
        #[arg(long, default_value = "DESC", value_parser = ["ASC", "DESC"])]
        sort: String,

        /// Govbot directory (default: $CWD/govbot_data/repos, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,        
    },

    /// Delete data pipeline repositories
    /// Deletes local repository directories for specified locales
    Delete {
        /// Locale names to delete (e.g., usa, il, ca, or "all" for all locales). Use "all" to delete all repositories.
        /// Add `:current` or `:archive` to delete only that part (il:archive).
        #[arg(num_args = 0..)]
        locales: Vec<String>,

        /// Directory containing repositories (default: $CWD/govbot_data/repos, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// Number of parallel operations (default: 4, or GOVBOT_JOBS env var)
        #[arg(long)]
        parallel: Option<usize>,

        /// Show verbose output
        #[arg(long)]
        verbose: bool,
    },

    /// Load bill metadata into a DuckDB database file
    /// Loads all metadata.json files from cloned repos into a DuckDB database for analysis.
    /// The database file is saved in the base govbot directory (e.g., ./govbot_data/govbot.duckdb)
    Load {
        /// Output database filename (default: govbot.duckdb). Saved in the base govbot directory.
        #[arg(long, default_value = "govbot.duckdb")]
        database: String,

        /// Directory containing repositories (default: $CWD/govbot_data/repos, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// Memory limit for DuckDB (e.g., "8GB", "16GB")
        #[arg(long)]
        memory_limit: Option<String>,

        /// Number of threads for DuckDB (default: 4)
        #[arg(long)]
        threads: Option<usize>,
    },

    /// Update govbot to the latest release (or the latest nightly)
    /// Says what it found first ("Already on 0.2.19" or "Updating 0.2.17 to 0.2.19") and never
    /// installs an older version over a newer one.
    Update {
        /// Use the rolling nightly build instead of the latest release
        #[arg(long)]
        nightly: bool,
        /// Only say what an update would do; install nothing
        #[arg(long)]
        check: bool,
    },

    /// Build RSS feed and HTML index from govbot.yml configuration
    /// Generates a combined RSS feed and HTML index from logs filtered by tags in govbot.yml
    Build {
        /// Specific tags to include in feed (default: all tags from govbot.yml)
        #[arg(long, num_args = 0..)]
        tags: Vec<String>,
        
        /// Limit number of entries per feed (default: 100, use "none" for all entries)
        #[arg(long)]
        limit: Option<String>,
        
        /// Output directory for RSS feed and HTML (default: from govbot.yml build.output_dir, or "docs")
        #[arg(long)]
        output_dir: Option<String>,
        
        /// Output filename for RSS feed (default: from govbot.yml build.output_file, or "feed.xml")
        #[arg(long)]
        output_file: Option<String>,
        
        /// Govbot directory (default: $CWD/govbot_data/repos, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,
    },

    /// Tag bills using semantic or built-in similarity based on govbot.yml in the current directory.
    /// Reads JSON lines from stdin (from `govbot logs`), processes entries with bill identifiers,
    /// and writes per-tag files under the directory containing govbot.yml.
    /// By default, acts as a filter: only outputs lines that match tags.
    /// If a tag name is provided, only processes and outputs lines matching that specific tag.
    Tag {
        /// Optional tag name to filter to a specific tag (e.g., "lgbtq", "budget")
        tag_name: Option<String>,

        /// Output directory (defaults to the directory containing govbot.yml)
        #[arg(long = "output-dir")]
        output_dir: Option<String>,

        /// Govbot directory (default: $CWD/govbot_data/repos, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// Force re-tagging even if bill already exists in tag files
        #[arg(long)]
        overwrite: bool,
    },

    /// Turn a street address into legislative district ids, keeping only the ids.
    ///
    /// The address is read from stdin (never an argument), sent once over HTTPS to the
    /// U.S. Census Bureau's free geocoder, and never saved: only district numbers go
    /// into the `home:` block of govbot.yml. Exit 3 = no match, exit 4 = geocoder
    /// unreachable; `--manual` skips the lookup.
    ///
    /// Example: echo "345 Kellogg Blvd W, Saint Paul, MN 55102" | govbot locate
    Locate {
        /// Census vintage: auto (119th Congress until 2027-01-03, then current) or a name such as ACS2025_Current
        #[arg(long, default_value = "auto")]
        vintage: String,

        /// Skip the lookup: STATE then districts, e.g. --manual mn sldu:65 sldl:65b cd:4
        #[arg(long, num_args = 1.., value_name = "STATE [sldu:N] [sldl:N] [cd:N]")]
        manual: Vec<String>,

        /// Read a saved geocoder response instead of calling the network (for tests)
        #[arg(long, value_name = "FILE")]
        fixture: Option<String>,

        /// Print the result without writing govbot.yml
        #[arg(long)]
        dry_run: bool,

        /// Test hook: a localhost URL to use instead of the Census geocoder
        #[arg(long, hide = true)]
        base_url: Option<String>,
    },
    /// Scrape on this machine for govbot (P2P): init a worker key, run a job, or (publisher) land a result
    Contribute {
        #[command(subcommand)]
        cmd: govbot::contribute::ContributeCommand,
    },
    /// Signed messages for P2P: make keys, sign, verify, trust a key (see signing.rs)
    Sign {
        #[command(subcommand)]
        cmd: govbot::signing::SignCommand,
    },
    /// Who represents one place: state house, state senate, U.S. House and both U.S. senators, as JSON
    ///
    /// Give district numbers (nothing leaves the computer), or a point or address once those
    /// lookups are available. Needs the rosters (`govbot roster --state il`).
    Reps {
        /// Two-letter state code (not needed with --address-stdin: the answer names the state)
        #[arg(long)]
        state: Option<String>,
        /// State house district
        #[arg(long)]
        lower: Option<String>,
        /// State senate district
        #[arg(long)]
        upper: Option<String>,
        /// U.S. House district ("at-large" for a single-district state)
        #[arg(long = "cd")]
        cd: Option<String>,
        /// Read a street address from stdin and look the districts up at the U.S. Census
        /// geocoder (one request over HTTPS; the address is never saved or printed). Needs --yes-send-to-census.
        #[arg(long = "address-stdin")]
        address_stdin: bool,
        /// Agree that the address is sent to the U.S. Census Bureau
        #[arg(long = "yes-send-to-census")]
        yes_send_to_census: bool,
        /// A point ("lat,lon", from `govbot locate --dry-run`) to find the Chicago ward of, on
        /// this computer. Needs --state and the district numbers; nothing is sent anywhere.
        #[arg(long)]
        point: Option<String>,
        /// Read the point ("lat,lon") from stdin instead, so it is not on the command line
        #[arg(long = "point-stdin")]
        point_stdin: bool,
        /// Ward boundaries (GeoJSON) for --point or --address-stdin (default: <data>/wards/chicago.geojson)
        #[arg(long)]
        wards: Option<String>,
        /// Govbot directory (default: $CWD/govbot_data, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,
        /// Test hook: a localhost URL to use instead of the Census geocoder
        #[arg(long, hide = true)]
        base_url: Option<String>,
    },
    /// What a place's politicians did on your issues: sponsorships, roll-call votes, missed votes and a feed, as JSON
    ///
    /// Every item carries its citation. Names are matched with the same never-guess rules as
    /// `govbot query`. Needs the rosters, the state's (and Congress's) bills, and `govbot tag`
    /// output for each issue. An issue with no definition in govbot.yml is skipped and noted.
    Audit {
        /// Two-letter state code
        #[arg(long)]
        state: String,
        #[arg(long)]
        lower: Option<String>,
        #[arg(long)]
        upper: Option<String>,
        /// U.S. House district
        #[arg(long = "cd")]
        cd: Option<String>,
        /// Chicago ward number (from `govbot reps --point-stdin`): adds that ward's alderperson
        #[arg(long)]
        ward: Option<String>,
        /// Audit every seated member of one chamber instead: lower, upper, us_house or us_senate
        /// (the U.S. ones are the whole national chamber). --state names the state roster.
        #[arg(long)]
        chamber: Option<String>,
        /// Issues (govbot tags), comma separated
        #[arg(long, num_args = 1.., value_delimiter = ',', required = true)]
        tags: Vec<String>,
        /// Only items newer than this: 90d or 2026-01-01
        #[arg(long)]
        since: Option<String>,
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,
        /// Directory `govbot tag` wrote to (default: current directory)
        #[arg(long = "tags-dir")]
        tags_dir: Option<String>,
    },
    /// The twelve built-in issue topics (housing, schools, ...): list them or add them to govbot.yml
    ///
    /// Each comes with the keywords and 0.72 threshold that make `govbot tag` find bills; a topic
    /// of your own with neither matches almost nothing. Topics already in govbot.yml are kept.
    Issues {
        /// Print the built-in topics as JSON
        #[arg(long)]
        list: bool,
        /// Add these to ./govbot.yml (e.g. housing,schools) and print what was added as JSON
        #[arg(long, num_args = 1.., value_delimiter = ',')]
        add: Vec<String>,
        /// Add a topic of your own with this name (like renter-protections); needs --description
        #[arg(long)]
        define: Option<String>,
        /// Take these topics out of ./govbot.yml (built-in or your own) and print what was removed as JSON
        #[arg(long, num_args = 1.., value_delimiter = ',')]
        remove: Vec<String>,
        /// What the topic covers, for --define
        #[arg(long)]
        description: Option<String>,
        /// Distinctive words for --define, comma separated (default: taken from the description)
        #[arg(long, num_args = 1.., value_delimiter = ',')]
        keywords: Vec<String>,
        /// The govbot.yml to change (default: ./govbot.yml)
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Download the per-district legislator roster (who holds which seat) into <govbot-dir>/roster/
    Roster {
        /// Jurisdiction codes to fetch (e.g. mn wy). The federal roster (us) is always fetched too.
        #[arg(long = "state", num_args = 1..)]
        states: Vec<String>,

        /// Govbot directory (default: $CWD/govbot_data, or GOVBOT_DIR env var)
        #[arg(long = "govbot-dir")]
        govbot_dir: Option<String>,

        /// Install a roster file built offline (scripts/build_people_roster.py --by-district) instead of downloading
        #[arg(long = "from-file")]
        from_file: Option<PathBuf>,

        /// Where the rosters are published
        #[arg(long = "url-base", default_value = govbot::roster::DEFAULT_URL_BASE)]
        url_base: String,
    },
}

/// `govbot roster`: fetch (with ETag caching) or install a roster, print one line each.
fn run_roster_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Roster { states, govbot_dir, from_file, url_base } = cmd else {
        unreachable!()
    };
    use govbot::roster;
    let data_dir = get_govbot_dir(govbot_dir)?
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("govbot_data"));

    if let Some(file) = from_file {
        let r = roster::install_from_file(&data_dir, &file)?;
        println!("installed {}", roster::summary(&r));
        return Ok(());
    }
    if states.is_empty() {
        anyhow::bail!("give at least one jurisdiction, e.g. `govbot roster --state mn`, or --from-file <roster.json>");
    }
    let mut codes: Vec<String> = states.iter().map(|s| s.to_lowercase()).collect();
    if !codes.iter().any(|c| c == "us") {
        codes.push("us".to_string());
    }
    codes.dedup();
    for code in &codes {
        roster::check_code(code)?;
    }
    // reqwest::blocking must not run on the async runtime's thread (see download_file).
    let dir = data_dir.clone();
    let results = std::thread::spawn(move || {
        codes
            .into_iter()
            .map(|c| {
                let r = roster::fetch_roster(&dir, &c, &url_base);
                (c, r)
            })
            .collect::<Vec<_>>()
    })
    .join()
    .map_err(|_| anyhow::anyhow!("roster download thread panicked"))?;
    let mut failed = false;
    for (code, result) in results {
        match result {
            Ok(status) => {
                let r = roster::load_roster(&data_dir, &code)?;
                let word = if status == roster::Fetched::Updated { "updated" } else { "up to date" };
                println!("{} ({})", roster::summary(&r), word);
            }
            Err(e) => {
                failed = true;
                eprintln!("{}: {:#}", code, e);
            }
        }
    }
    if failed {
        anyhow::bail!("some rosters could not be fetched");
    }
    Ok(())
}


fn get_govbot_dir(govbot_dir: Option<String>) -> anyhow::Result<PathBuf> {
    // Check flag first, then environment variable, then default
    if let Some(govbot_dir) = govbot_dir {
        // Append /repos to custom govbot-dir (default already includes /repos)
        Ok(PathBuf::from(govbot_dir).join("repos"))
    } else if let Ok(govbot_dir) = std::env::var("GOVBOT_DIR") {
        // Append /repos to custom govbot-dir from env var
        Ok(PathBuf::from(govbot_dir).join("repos"))
    } else {
        // Fall back to default: $CWD/govbot_data/repos
        git::default_repos_dir().map_err(|e| anyhow::anyhow!("{}", e))
    }
}

/// Process a single locale clone/pull operation
fn process_single_locale(
    locale: &str,
    repos_dir: &PathBuf,
    token_str: Option<&str>,
    verbose: bool,
) -> CloneResult {
    // A locale may have several repos (old repo + session pairs): sum their folders
    let size_on_disk = || -> u64 {
        git::repo_folders(locale)
            .iter()
            .map(|folder| repos_dir.join(folder))
            .filter(|dir| dir.exists())
            .map(|dir| git::get_directory_size(&dir).unwrap_or(0))
            .sum()
    };
    let local_size = size_on_disk();
    
    match git::clone_or_pull_repo_quiet(locale, repos_dir, token_str, !verbose) {
        Ok(action) => {
            let final_size = size_on_disk();
            
            let result = match action {
                "clone" => "🆕",
                "pulled" => "⬇️",
                "no_updates" => "✅",
                "recloned" => "🔄",
                _ => "processed",
            };
            
            let mut clone_result = CloneResult {
                locale: locale.to_string(),
                result: result.to_string(),
                position: String::new(), // Will be set by caller
                size: None,
                local_size: None,
                final_size: None,
                error: None,
            };
            
            if action == "clone" || action == "recloned" || action == "no_updates" {
                clone_result.size = Some(git::format_size(final_size));
            } else {
                clone_result.local_size = Some(git::format_size(local_size));
                clone_result.final_size = Some(git::format_size(final_size));
            }
            
            clone_result
        }
        Err(e) => CloneResult {
            locale: locale.to_string(),
            result: "failed".to_string(),
            position: String::new(), // Will be set by caller
            size: None,
            local_size: None,
            final_size: None,
            error: Some(e.to_string()),
        },
    }
}

/// Print a single clone result
fn print_result(result: &CloneResult) {
    use std::io::Write;
    if result.result == "failed" {
        if let Some(ref error) = result.error {
            eprintln!("❌  {:<6}  {}", result.locale, error);
        } else {
            eprintln!("❌  {:<6}", result.locale);
        }
    } else {
        let size_str = if let Some(ref size) = result.size {
            size.clone()
        } else if let (Some(ref local), Some(ref final_size)) = (&result.local_size, &result.final_size) {
            format!("{} -> {}", local, final_size)
        } else {
            String::new()
        };
        
        // result.result now contains the emoji directly (🆕, ⬇️, ✅, 🔄)
        let action_emoji = &result.result;
        
        if !size_str.is_empty() {
            eprintln!("{}  {:<6}  [{}]", action_emoji, result.locale, size_str);
        } else {
            eprintln!("{}  {:<6}", action_emoji, result.locale);
        }
    }
    // Force flush stderr to ensure immediate output
    let _ = std::io::stderr().flush();
}

/// Perform clone/pull operations and print results as they complete
async fn perform_clone_operations(
    repos_to_clone: Vec<String>,
    repos_dir: PathBuf,
    token_str: Option<&str>,
    num_jobs: usize,
    verbose: bool,
) -> anyhow::Result<Vec<CloneResult>> {
    let total = repos_to_clone.len();
    let mut all_results = Vec::new();
    
    if total == 1 || num_jobs == 1 {
        // Sequential clone/pull - print as we go
        for (idx, locale) in repos_to_clone.iter().enumerate() {
            let mut result = process_single_locale(locale, &repos_dir, token_str, verbose);
            result.position = format!("{}/{}", idx + 1, total);
            print_result(&result);
            all_results.push(result);
        }
    } else {
        // Parallel clone/pull - print as results come in
        use std::sync::{Arc, Mutex};
        let completed = Arc::new(Mutex::new(0usize));
        
        let clone_futures = stream::iter(repos_to_clone.iter())
            .map(|locale| {
                let locale = locale.clone();
                let repos_dir = repos_dir.clone();
                let token = token_str.map(|s| s.to_string());
                let completed = completed.clone();
                let total = total;
                let verbose_flag = verbose;
                
                tokio::task::spawn_blocking(move || {
                    let mut result = process_single_locale(&locale, &repos_dir, token.as_deref(), verbose_flag);
                    let mut count = completed.lock().unwrap();
                    *count += 1;
                    result.position = format!("{}/{}", *count, total);
                    result
                })
            })
            .buffer_unordered(num_jobs);

        let mut stream = clone_futures;
        
        while let Some(result) = stream.next().await {
            match result {
                Ok(data) => {
                    print_result(&data);
                    all_results.push(data);
                }
                Err(e) => {
                    let error_result = CloneResult {
                        locale: "unknown".to_string(),
                        result: "failed".to_string(),
                        position: "?".to_string(),
                        size: None,
                        local_size: None,
                        final_size: None,
                        error: Some(format!("Task error: {}", e)),
                    };
                    print_result(&error_result);
                    all_results.push(error_result);
                }
            }
            // Force flush after each result to ensure immediate output
            use std::io::Write;
            let _ = std::io::stderr().flush();
        }
    }
    
    Ok(all_results)
}


async fn run_clone_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Clone {
        repos,
        govbot_dir,
        token,
        parallel,
        verbose,
        list,
        json,
        no_sizes,
    } = cmd else {
        unreachable!()
    };

    if list && json {
        let repos_dir = get_govbot_dir(govbot_dir)?;
        let locales: Vec<serde_json::Value> = govbot::locale::WorkingLocale::all()
            .into_iter()
            .map(|locale| {
                let code = locale.as_lowercase();
                let repos: Vec<serde_json::Value> = git::repo_targets(code)
                    .into_iter()
                    .map(|t| {
                        let dir = repos_dir.join(&t.folder);
                        let cloned = dir.join(".git").exists();
                        serde_json::json!({
                            "repo": t.path,
                            "folder": t.folder,
                            "part": git::part_of(&t.path),
                            "cloned": cloned,
                            "size_bytes": if no_sizes { serde_json::Value::Null } else if cloned { git::get_directory_size(&dir).unwrap_or(0).into() } else { 0.into() },
                        })
                    })
                    .collect();
                serde_json::json!({
                    "code": code,
                    "cloned": repos.iter().any(|r| r["cloned"] == true),
                    "size_bytes": if no_sizes { serde_json::Value::Null } else { repos.iter().filter_map(|r| r["size_bytes"].as_u64()).sum::<u64>().into() },
                    "repos": repos,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({ "repos_dir": repos_dir, "locales": locales })
        );
        return Ok(());
    }

    // If --list flag is set, show the list
    if list {
        println!("Available repos:");
        let all_locales = govbot::locale::WorkingLocale::all();
        for locale in all_locales {
            println!("  {}", locale.as_lowercase());
        }
        println!("  all (clone all repos)");
        return Ok(());
    }

    let repos_dir = get_govbot_dir(govbot_dir)?;
    
    // Get token from argument or environment variable
    let env_token = std::env::var("TOKEN").ok();
    let token_str = token.as_deref().or(env_token.as_deref());
    
    // Get parallelization setting
    let num_jobs = parallel
        .or_else(|| std::env::var("GOVBOT_JOBS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(4);

    // Parse repos and handle "all"
    let mut repos_to_clone = Vec::new();
    
    if repos.is_empty() {
        // No repos specified: find existing repos to update
        // Check all known locales to see which repos exist
        let all_locales = govbot::locale::WorkingLocale::all();
        for locale in all_locales {
            let locale_str = locale.as_lowercase();
            // Any of the locale's repo folders cloned counts
            let cloned = git::repo_folders(locale_str)
                .iter()
                .any(|folder| repos_dir.join(folder).join(".git").exists());
            if cloned {
                repos_to_clone.push(locale_str.to_string());
            }
        }
        
        if repos_to_clone.is_empty() {
            eprintln!("No repos downloaded yet in this directory");
            eprintln!("to download all gov data, do `govbot clone all`. future syncs are just `govbot clone`");
            return Ok(());
        }
        
        // Create directory if it doesn't exist (needed for the clone operations)
        std::fs::create_dir_all(&repos_dir)?;
    } else {
        // Create directory if it doesn't exist (needed for the clone operations)
        std::fs::create_dir_all(&repos_dir)?;
        
        // Parse specified repos
        for repo in repos {
            let repo = repo.trim().to_lowercase();
            if repo.is_empty() {
                continue;
            }
            
            let (name, part) = git::split_part(&repo);
            if name == "all" {
                // Add all working locales, keeping a part suffix (`all:current`)
                let all_locales = govbot::locale::WorkingLocale::all();
                for loc in all_locales {
                    let code = loc.as_lowercase().to_string();
                    repos_to_clone.push(match part {
                        Some(p) => format!("{code}:{p}"),
                        None => code,
                    });
                }
            } else {
                // Validate locale (a part suffix like `il:current` is allowed)
                let _ = govbot::locale::WorkingLocale::from(git::split_part(&repo).0);
                repos_to_clone.push(repo);
            }
        }
    }

    if repos_to_clone.is_empty() {
        return Ok(());
}

    // Print initial message with count
    eprintln!("🔁 Syncing {} repos\n", repos_to_clone.len());

    // Perform clone operations and print results as they complete
    let results = perform_clone_operations(
        repos_to_clone,
        repos_dir,
        token_str,
        num_jobs,
        verbose,
    ).await?;
    
    // Show summary
    let errors: Vec<_> = results.iter()
        .filter(|r| r.result == "failed")
        .collect();
    
    if !errors.is_empty() {
        eprintln!("\n❌ Errors occurred: {}/{}", errors.len(), results.len());
    } else if !results.is_empty() {
        eprintln!("\n✅ Successfully processed all {} repos!", results.len());
    }
    
    Ok(())
}


async fn run_delete_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Delete {
        locales,
        govbot_dir,
        parallel,
        verbose,
    } = cmd else {
        unreachable!()
    };

    // If no locales specified, show help message
    if locales.is_empty() {
        eprintln!("Error: No locales specified.");
        eprintln!();
        eprintln!("To delete all repositories, use: govbot delete all");
        eprintln!("To delete specific locales, use: govbot delete <locale1> <locale2> ...");
        eprintln!();
        eprintln!("Available options:");
        eprintln!("  --govbot-dir <dir>    Directory containing repositories");
        eprintln!("  --parallel <num>      Number of parallel operations (default: 4)");
        eprintln!("  --verbose             Show verbose output");
        return Ok(());
    }

    let repos_dir = get_govbot_dir(govbot_dir)?;
    
    // Get parallelization setting
    let num_jobs = parallel
        .or_else(|| std::env::var("GOVBOT_JOBS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(4);

    // Parse locales and handle "all"
    let mut locales_to_delete = Vec::new();
    for locale in locales {
        let locale = locale.trim().to_lowercase();
        if locale.is_empty() {
            continue;
        }
        
        if locale == "all" {
            // Add all working locales
            let all_locales = govbot::locale::WorkingLocale::all();
            for loc in all_locales {
                locales_to_delete.push(loc.as_lowercase().to_string());
            }
        } else {
            // Validate locale (a part suffix like `il:archive` is allowed)
            let _ = govbot::locale::WorkingLocale::from(git::split_part(&locale).0);
            locales_to_delete.push(locale);
        }
    }

    if locales_to_delete.is_empty() {
        return Ok(());
    }

    // Print initial message with count
    eprintln!("🗑️  Deleting {} repos\n", locales_to_delete.len());

    // Perform delete operations
    let total = locales_to_delete.len();
    let mut deleted_count = 0;
    let mut failed_count = 0;
    
    if total == 1 || num_jobs == 1 {
        // Sequential delete
        for (idx, locale) in locales_to_delete.iter().enumerate() {
            // Any of the locale's local clone folders (old repo + session pairs)
            let existed = git::repo_folders(locale).iter().any(|f| repos_dir.join(f).exists());
            
            if verbose {
                eprintln!("[{}/{}] Deleting {}...", idx + 1, total, locale);
            }
            
            match git::delete_repo(locale, &repos_dir) {
                Ok(_) => {
                    if existed {
                        eprintln!("{:<4}  deleted", locale);
                        deleted_count += 1;
                    } else {
                        eprintln!("{:<4}  not_found", locale);
                    }
                }
                Err(e) => {
                    eprintln!("{:<4}  failed     {}", locale, e);
                    failed_count += 1;
                }
            }
        }
    } else {
        // Parallel delete
        use std::sync::{Arc, Mutex};
        let deleted = Arc::new(Mutex::new(0usize));
        let failed = Arc::new(Mutex::new(0usize));
        
        let delete_futures = stream::iter(locales_to_delete.iter())
            .map(|locale| {
                let locale = locale.clone();
                let repos_dir = repos_dir.clone();
                let deleted = deleted.clone();
                let failed = failed.clone();
                let total = total;
                let verbose_flag = verbose;
                
                tokio::task::spawn_blocking(move || {

                    if verbose_flag {
                        let d = deleted.lock().unwrap();
                        let f = failed.lock().unwrap();
                        let current = *d + *f + 1;
                        eprintln!("[{}/{}] Deleting {}...", current, total, locale);
                    }
                    
                    let existed = git::repo_folders(&locale).iter().any(|f| repos_dir.join(f).exists());
                    match git::delete_repo(&locale, &repos_dir) {
                        Ok(_) => {
                            if existed {
                                let mut d = deleted.lock().unwrap();
                                *d += 1;
                                (locale, Ok("deleted".to_string()))
                            } else {
                                (locale, Ok("not_found".to_string()))
                            }
                        }
                        Err(e) => {
                            let mut f = failed.lock().unwrap();
                            *f += 1;
                            (locale, Err(e.to_string()))
                        }
                    }
                })
            })
            .buffer_unordered(num_jobs);

        let mut stream = delete_futures;
        
        while let Some(result) = stream.next().await {
            match result {
                Ok((locale, Ok(status))) => {
                    eprintln!("{:<4}  {}", locale, status);
                }
                Ok((locale, Err(error))) => {
                    eprintln!("{:<4}  failed     {}", locale, error);
                }
                Err(e) => {
                    eprintln!("unknown  failed     Task error: {}", e);
                    let mut f = failed.lock().unwrap();
                    *f += 1;
                }
            }
        }
        
        deleted_count = *deleted.lock().unwrap();
        failed_count = *failed.lock().unwrap();
    }
    
    // Show summary
    if failed_count > 0 {
        eprintln!("\n❌ Errors occurred: {}/{}", failed_count, total);
    } else if deleted_count > 0 {
        eprintln!("\n✅ Successfully deleted {} repositories!", deleted_count);
    } else {
        eprintln!("\n✅ No repositories found to delete.");
    }
    
    Ok(())
}

/// Name order where runs of digits compare as numbers, so `99th` < `100th` and `HB2` < `HB10`.
/// Plain bytes otherwise, so the result is the same on every OS and filesystem. Total order:
/// names equal by this rule (`HB01` / `HB1`) fall back to a byte compare.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < x.len() && x[i].is_ascii_digit() { i += 1; }
            while j < y.len() && y[j].is_ascii_digit() { j += 1; }
            let (nx, ny) = (&a[si..i], &b[sj..j]);
            let (nx, ny) = (nx.trim_start_matches('0'), ny.trim_start_matches('0'));
            let order = nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny));
            if order != Ordering::Equal { return order; }
        } else {
            if x[i] != y[j] { return x[i].cmp(&y[j]); }
            i += 1;
            j += 1;
        }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

async fn run_logs_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Logs {
        govbot_dir,
        repos,
        sort,
        limit,
        join,
        select,
        filter,
    } = cmd else {
        unreachable!()
    };
    
    // Parse join options - now supports field paths like "bill.title" and special "tags"
    let mut join_specs: Vec<(String, Vec<String>)> = Vec::new();
    let mut join_tags = false;
    if !join.is_empty() {
        for part in join.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if part == "tags" {
                join_tags = true;
            } else if let Some(spec) = parse_join_string(part) {
                join_specs.push(spec);
            }
        }
    }

    let git_dir = get_govbot_dir(govbot_dir)?;

    // `--sort DESC` (the default) walks newest names first; only `ASC` walks oldest first.
    let newest_first = !sort.eq_ignore_ascii_case("ASC");
    // Parse limit: "none" means no limit, otherwise parse as usize
    let limit_parsed: Option<usize> = if limit.to_lowercase() == "none" {
        None
    } else {
        Some(limit.parse().map_err(|e| anyhow::anyhow!("Invalid limit value '{}': {}", limit, e))?)
    };

    // Parse comma-separated repos if provided as single string
    let mut repo_list: Vec<String> = if repos.len() == 1 && repos[0].contains(',') {
        repos[0]
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        repos
    };

    // Default to "all" if no repos specified
    if repo_list.is_empty() {
        repo_list.push("all".to_string());
    }

    // Expand "all" to existing repos in the directory, or convert locale names to repo names
    let mut repos_to_process = Vec::new();
    for locale in repo_list {
        let locale = locale.trim().to_lowercase();
        if locale.is_empty() {
            continue;
        }
        
        if locale == "all" {
            // Find all existing repos in the directory
            if git_dir.exists() {
                let all_locales = govbot::locale::WorkingLocale::all();
                for loc in all_locales {
                    // Every repo folder of the locale that exists (old repo + session pairs;
                    // for logs, we don't need .git, just the directory)
                    for folder in git::repo_folders(loc.as_lowercase()) {
                        if git_dir.join(&folder).is_dir() {
                            repos_to_process.push(folder);
                        }
                    }
                }
            }
        } else if govbot::locale::locale_for_folder(&locale).is_some() && git_dir.join(&locale).is_dir() {
            // A repo folder name (e.g. "tx-90r" or "tx-legislation") means just that folder
            repos_to_process.push(locale.clone());
        } else {
            // A locale stands for all its repo folders; the old one is kept even when it
            // isn't cloned, so a missing repo is still reported as before
            let folders = git::repo_folders(&locale);
            for (i, folder) in folders.iter().enumerate() {
                if i == 0 || git_dir.join(folder).is_dir() {
                    repos_to_process.push(folder.clone());
                }
            }
        }
    }

    for folder in &repos_to_process {
        govbot::checkout::note_skipped(&git_dir.join(folder));
    }

    // Per-repo limit
    let per_repo_limit = limit_parsed;

    // Initialize filter (now has default value "default")
    let filter_manager = govbot::FilterManager::new(govbot::FilterAlias::from(filter.as_str()));

    // Sessions a session pair also holds are read from the pair only (git::shadowed_session_dirs)
    let shadowed = git::shadowed_session_dirs(&git_dir);

    // Process each repo (with optional filtering)
    for repo_name in repos_to_process {
        let repo_path = git_dir.join(&repo_name);
        
        if !repo_path.exists() {
            eprintln!("Warning: Repository not found: {}", repo_path.display());
            continue;
        }

        // Every bill's log entries, in either layout (govbot::logs_jsonl): the
        // per-bill action_logs.jsonl / vote_event_logs.jsonl, or the old
        // bills/{bill_id}/logs/*.json files.
        let run = LogsRun {
            join_specs: &join_specs,
            join_tags,
            git_dir: &git_dir,
            select: select.as_str(),
            filter_manager: &filter_manager,
        };
        let mut file_count = 0;

        // Walk each directory in name order (natural: `99th` before `100th`, `HB2` before
        // `HB10`), newest first when `--sort DESC` (the default). Without a fixed order jwalk
        // yields filesystem order, which differs between macOS and Linux, so a `--limit N`
        // run scored different bills per machine. `--limit` is the first N records in this order.
        for entry_result in WalkDir::new(&repo_path)
            .process_read_dir(move |_depth, _path, _read_dir_state, children| {
                children.sort_by(|a, b| match (a, b) {
                    (Ok(a), Ok(b)) => {
                        let order = natural_cmp(&a.file_name().to_string_lossy(), &b.file_name().to_string_lossy());
                        if newest_first { order.reverse() } else { order }
                    }
                    // Unreadable entries go last, as before they were skipped.
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Err(_)) => std::cmp::Ordering::Equal,
                });
            })
            .into_iter()
        {
            let entry = match entry_result {
                Ok(e) => e,
                Err(_) => continue,
            };

            if per_repo_limit.is_some_and(|limit| file_count >= limit) {
                break;
            }

            // Real files only. jwalk doesn't follow symlinks, so this skips the old
            // sessions/{s}/logs/ folder, which held a symlink to every bill-level log
            // file and made every entry print twice.
            if !entry.file_type().is_file() {
                continue;
            }

            let path = entry.path();
            if git::is_shadowed(&path, &shadowed) {
                continue;
            }
            let Some(records) = govbot::logs_jsonl::read_log_records(&path) else {
                continue;
            };
            let file_source = compute_relative_source_path(&path, &git_dir);

            for record in records {
                if per_repo_limit.is_some_and(|limit| file_count >= limit) {
                    break;
                }
                // A .jsonl line is named by the file plus its id: stable across
                // nights (lines are only ever appended), so it works as an RSS guid.
                let source_path_str = match &record.anchor {
                    Some(id) => format!("{}#{}", file_source, id),
                    None => file_source.clone(),
                };
                if emit_log_entry(
                    &run,
                    record.value,
                    &source_path_str,
                    &record.bill_dir,
                    record.timestamp.as_deref(),
                    &repo_name,
                ) {
                    file_count += 1;
                }
            }
        }
    }

    Ok(())
}


/// Shared state for one `govbot logs` run.
struct LogsRun<'a> {
    join_specs: &'a [(String, Vec<String>)],
    join_tags: bool,
    git_dir: &'a PathBuf,
    select: &'a str,
    filter_manager: &'a govbot::FilterManager,
}

/// Build, filter and print one `govbot logs` line for a log entry. Returns whether
/// it was printed.
///
/// `json_value` is the entry in the shape the old per-entry files held (see
/// `govbot::logs_jsonl`); `source_path_str` is what goes in `sources.log`; `bill_dir`
/// is the bill folder holding metadata.json.
fn emit_log_entry(
    run: &LogsRun,
    json_value: serde_json::Value,
    source_path_str: &str,
    bill_dir: &std::path::Path,
    timestamp: Option<&str>,
    repo_name: &str,
) -> bool {
    let LogsRun { join_specs, join_tags, git_dir, select, filter_manager } = run;
    let (join_tags, select) = (*join_tags, *select);
    let git_dir: &PathBuf = git_dir;
    // Extract bill_id early (before moving json_value)
    // The json_value IS the log data, so bill_id is at the top level
    let bill_id_opt = json_value
        .get("bill_id")
        .or_else(|| json_value.get("bill_identifier"))
        .and_then(|id| id.as_str())
        .map(|s| s.to_string());

    // Build output with extensible structure:
    // - Data keys (log, bill, etc.) are singular entity names matching source keys
    // - sources object automatically tracks all data sources
    let mut output = serde_json::Map::new();

    // Add the log data with key "log" (matching sources.log)
    output.insert("log".to_string(), json_value);

    // Add sources with the log path
    let mut sources = serde_json::Map::new();
    sources.insert("log".to_string(), serde_json::Value::String(source_path_str.to_string()));

    // Join additional datasets if requested
    for (dataset_name, field_path) in join_specs.iter() {
        match dataset_name.as_str() {
            "bill" => {
                // metadata.json sits in the bill folder, beside the .jsonl logs
                // (or one level above an old-layout logs/ folder).
                let metadata_path = Some(bill_dir.join("metadata.json"));

                if let Some(ref metadata_path) = metadata_path {
                    if metadata_path.exists() {
                        match fs::read_to_string(metadata_path) {
                            Ok(metadata_contents) => {
                                match serde_json::from_str::<serde_json::Value>(&metadata_contents) {
                                    Ok(metadata_value) => {
                                        // If field_path is specified, extract just that field
                                        // Otherwise, include the full bill data
                                        if field_path.is_empty() {
                                            // No field path specified, include full bill data
                                            output.insert("bill".to_string(), metadata_value);
                                        } else {
                                            // Extract specific field(s) from bill data
                                            if let Some(field_value) = extract_json_field(&metadata_value, field_path) {
                                                // Use the full join path as the key (e.g., "bill.title")
                                                let output_key = format!("{}.{}", dataset_name, field_path.join("."));
                                                output.insert(output_key, field_value);
                                            } else {
                                                eprintln!("Warning: Field path {:?} not found in metadata from {}", field_path, metadata_path.display());
                                            }
                                        }

                                        // Add bill source path
                                        let bill_source_path = compute_relative_source_path(metadata_path, &git_dir);
                                        sources.insert("bill".to_string(), serde_json::Value::String(bill_source_path));
                                    }
                                    Err(e) => {
                                        eprintln!("Error parsing metadata JSON from {}: {}", metadata_path.display(), e);
                                    }
                                }
                            }
                            Err(e) => {
                                eprintln!("Error reading metadata from {}: {}", metadata_path.display(), e);
                            }
                        }
                    } else {
                        eprintln!("Warning: Metadata file does not exist: {}", metadata_path.display());
                    }
                } else {
                    eprintln!("Warning: Could not determine metadata path for log entry: {}", source_path_str);
                }
            }
            _ => {
                eprintln!("Warning: Unknown join dataset: {}", dataset_name);
            }
        }
    }

    // Join tags if requested
    if join_tags {
        // Extract country, state, session_id from the path
        if let Some((country, state, session_id)) = layout::path_info(source_path_str) {
            // Use bill_id extracted earlier
            if let Some(ref bill_id) = bill_id_opt {
                // Look for tags in cwd/country:us/state:{state}/sessions/{session_id}/tags/
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                let tags_dir = cwd
                    .join(layout::folder("country", &country))
                    .join(layout::state_folders(&state))
                    .join("sessions")
                    .join(&session_id)
                    .join("tags");

                if tags_dir.exists() && tags_dir.is_dir() {
                    let mut matched_tags = serde_json::Map::new();
                    if let Ok(entries) = fs::read_dir(&tags_dir) {
                        for entry in entries.flatten() {
                            let path = entry.path();
                            // Check for both .tag.json and .json files
                            if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
                                if ext == "json" {
                                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                                        // Remove .tag suffix if present (e.g., "budget.tag" -> "budget")
                                        let tag_name = stem.strip_suffix(".tag").unwrap_or(stem);
                                        match fs::read_to_string(&path) {
                                            Ok(contents) => {
                                                if let Ok(tag_file) = serde_json::from_str::<govbot::TagFile>(&contents) {
                                                    // Check if bill_id exists in bills map
                                                    if let Some(bill_result) = tag_file.bills.get(bill_id) {
                                                        // Return the score breakdown
                                                        matched_tags.insert(tag_name.to_string(), serde_json::to_value(&bill_result.score).unwrap_or(serde_json::Value::Null));
                                                    }
                                                }
                                            }
                                            Err(_) => {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !matched_tags.is_empty() {
                        output.insert("tags".to_string(), serde_json::Value::Object(matched_tags));
                    }
                }
            }
        }
    }

    output.insert("sources".to_string(), serde_json::Value::Object(sources));

    // The entry's own date (YYYYMMDDTHHMMSSZ). It used to be read from the old
    // filenames, and only from the underscore form, so introductions, passages and
    // other dotted-name entries had none.
    if let Some(ts) = timestamp {
        output.insert("timestamp".to_string(), serde_json::Value::String(ts.to_string()));
    }

    let mut output_value = serde_json::Value::Object(output);

    // Apply select transformation if requested
    if select == "default" {
        // Select specific keys from nested objects, preserving structure
        let mut selected_output = serde_json::Map::new();

        // Top: id (from log.bill_id), then log object with selected fields
        if let Some(id) = output_value.get("log").and_then(|l| l.get("bill_id").or_else(|| l.get("bill_identifier"))).and_then(|v| v.as_str()) {
            selected_output.insert("id".to_string(), serde_json::Value::String(id.to_string()));
        }

        // Create log object with only action and bill_id
        if let Some(log) = output_value.get("log") {
            let mut log_obj = serde_json::Map::new();
            if let Some(action) = log.get("action") {
                log_obj.insert("action".to_string(), action.clone());
            }
            if let Some(bill_id) = log.get("bill_id").or_else(|| log.get("bill_identifier")) {
                log_obj.insert("bill_id".to_string(), bill_id.clone());
            }
            if !log_obj.is_empty() {
                selected_output.insert("log".to_string(), serde_json::Value::Object(log_obj));
            }
        }

        // Create bill object with only selected fields
        if let Some(bill) = output_value.get("bill") {
            let mut bill_obj = serde_json::Map::new();
            if let Some(title) = bill.get("title") {
                bill_obj.insert("title".to_string(), title.clone());
            }
            if let Some(abstracts) = bill.get("abstracts") {
                bill_obj.insert("abstracts".to_string(), abstracts.clone());
            }
            if let Some(subject) = bill.get("subject") {
                bill_obj.insert("subject".to_string(), subject.clone());
            }
            if let Some(identifier) = bill.get("identifier") {
                bill_obj.insert("identifier".to_string(), identifier.clone());
            }
            if let Some(session) = bill.get("legislative_session") {
                bill_obj.insert("legislative_session".to_string(), session.clone());
            }
            if let Some(org) = bill.get("from_organization") {
                bill_obj.insert("from_organization".to_string(), org.clone());
            }
            if !bill_obj.is_empty() {
                selected_output.insert("bill".to_string(), serde_json::Value::Object(bill_obj));
            }
        }

        // Always include tags (even if empty/null) since it's part of the default selector
        if let Some(tags) = output_value.get("tags") {
            selected_output.insert("tags".to_string(), tags.clone());
        } else {
            // Include empty tags object if not present
            selected_output.insert("tags".to_string(), serde_json::Value::Null);
        }

        // Bottom: sources, timestamp
        if let Some(sources) = output_value.get("sources") {
            selected_output.insert("sources".to_string(), sources.clone());
        }
        if let Some(timestamp) = output_value.get("timestamp") {
            selected_output.insert("timestamp".to_string(), timestamp.clone());
        }

        output_value = serde_json::Value::Object(selected_output);
    }

    // Apply filter
    let should_output = match filter_manager.should_keep(&output_value, repo_name) {
        govbot::FilterResult::Keep => true,
        govbot::FilterResult::FilterOut => false,
    };

    if should_output {
        // Deep prune empty/null values before serialization
        let pruned_value = deep_prune_json(output_value);

        // Serialize as compact JSON (single line)
        match serde_json::to_string(&pruned_value) {
            Ok(json_line) => {
                // Ignore broken pipe errors (e.g., when piped to yq/jq that closes early)
                return write_json_line(&json_line).is_ok();
            }
            Err(e) => {
                eprintln!("Error serializing JSON from {}: {}", source_path_str, e);
            }
        }
    }
    false
}

/// Parse a join string like "bill.title" into (dataset_name, field_path)
fn parse_join_string(join_str: &str) -> Option<(String, Vec<String>)> {
    let parts: Vec<&str> = join_str.split('.').collect();
    if parts.is_empty() {
        return None;
    }
    
    let dataset_name = parts[0].to_string();
    let field_path = if parts.len() > 1 {
        parts[1..].iter().map(|s| s.to_string()).collect()
    } else {
        Vec::new()
    };
    
    Some((dataset_name, field_path))
}

/// Extract a value from JSON using a field path (e.g., ["title"] or ["bill", "title"])
fn extract_json_field(value: &serde_json::Value, field_path: &[String]) -> Option<serde_json::Value> {
    let mut current = value;
    
    for field in field_path {
        match current {
            serde_json::Value::Object(map) => {
                current = map.get(field)?;
            }
            serde_json::Value::Array(arr) => {
                if let Ok(idx) = field.parse::<usize>() {
                    current = arr.get(idx)?;
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
    
    Some(current.clone())
}

/// Deep prune JSON value by removing null, empty strings, empty arrays, and empty objects
/// This recursively processes the entire JSON structure
fn deep_prune_json(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Null => serde_json::Value::Null, // Will be filtered out by parent
        serde_json::Value::String(s) => {
            if s.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(s)
            }
        }
        serde_json::Value::Array(arr) => {
            let pruned: Vec<serde_json::Value> = arr
                .into_iter()
                .map(deep_prune_json)
                .filter(|v| !v.is_null())
                .collect();
            if pruned.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::Array(pruned)
            }
        }
        serde_json::Value::Object(map) => {
            let mut pruned = serde_json::Map::new();
            for (k, v) in map {
                let pruned_value = deep_prune_json(v);
                // Only include non-null values
                if !pruned_value.is_null() {
                    pruned.insert(k, pruned_value);
                }
            }
            if pruned.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::Object(pruned)
            }
        }
        // For numbers, booleans, keep as-is
        other => other,
    }
}

/// Compute relative path from git_dir to a file, following symlinks
fn compute_relative_source_path(file_path: &PathBuf, git_dir: &PathBuf) -> String {
    // Canonicalize the file path to follow symlinks
    let canonical_file = match file_path.canonicalize() {
        Ok(p) => p,
        Err(_) => file_path.clone(),
    };
    
    // Canonicalize git_dir for proper relative path calculation
    let canonical_git_dir = match git_dir.canonicalize() {
        Ok(p) => p,
        Err(_) => git_dir.clone(),
    };
    
    // Get relative path from git_dir to the file
    // In the repo's own names (`country:us`, `/`), whatever the disk uses (see layout).
    let rel = match pathdiff::diff_paths(&canonical_file, &canonical_git_dir) {
        Some(rel_path) => rel_path.to_string_lossy().replace('\\', "/"),
        None => {
            // Fallback: use path relative to git_dir directly
            pathdiff::diff_paths(file_path, git_dir)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| file_path.to_string_lossy().replace('\\', "/"))
        }
    };
    layout::repo_path(&rel)
}

async fn run_load_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Load {
        database,
        govbot_dir,
        memory_limit,
        threads,
    } = cmd else {
        unreachable!()
    };

    let repos_dir = get_govbot_dir(govbot_dir)?;

    // Check if directory exists
    if !repos_dir.exists() {
        eprintln!("Error: Govbot repos directory not found: {}", repos_dir.display());
        eprintln!("Run 'govbot clone all' first to clone repositories.");
        return Ok(());
    }

    // Get base govbot directory (parent of repos)
    // e.g., if repos_dir is ./govbot_data/repos, base_dir is ./govbot_data
    let base_govbot_dir = repos_dir.parent()
        .ok_or_else(|| anyhow::anyhow!("Could not determine base govbot directory"))?;
    
    // Ensure base directory exists
    std::fs::create_dir_all(base_govbot_dir)?;

    // Check if duckdb is available
    let duckdb_check = ProcessCommand::new("duckdb")
        .arg("--version")
        .output();

    if duckdb_check.is_err() {
        eprintln!("Error: 'duckdb' command not found.");
        eprintln!("Please install DuckDB: https://duckdb.org/docs/installation/");
        return Ok(());
    }

    // Database file goes in the base govbot directory
    // Resolve to absolute path to ensure it's created in the right location
    let db_path = base_govbot_dir.canonicalize()
        .unwrap_or_else(|_| base_govbot_dir.to_path_buf())
        .join(&database);
    let db_path_str = db_path.to_string_lossy().to_string();

    // Remove existing database if it exists
    if db_path.exists() {
        eprintln!("Removing existing database: {}", db_path.display());
        std::fs::remove_file(&db_path)?;
    }

    eprintln!("Loading data into {}...", db_path.display());
    eprintln!("This may take a few minutes depending on the number of files...");

    // Create SQL script
    let mut sql_script = String::new();
    sql_script.push_str("-- Load JSON extension\n");
    sql_script.push_str("INSTALL json;\n");
    sql_script.push_str("LOAD json;\n");
    sql_script.push_str("\n");

    // Set memory limit if provided
    if let Some(ref mem_limit) = memory_limit {
        sql_script.push_str(&format!("SET memory_limit='{}';\n", mem_limit));
    } else {
        // Default to 16GB if not specified
        sql_script.push_str("SET memory_limit='16GB';\n");
    }

    // Set thread count
    let num_threads = threads.unwrap_or(4);
    sql_script.push_str(&format!("SET threads={};\n", num_threads));
    sql_script.push_str("SET preserve_insertion_order=false;\n");
    sql_script.push_str("\n");

    // Create table from metadata.json files
    let repos_dir_str = repos_dir.to_string_lossy();
    sql_script.push_str("-- Create table from metadata.json files only\n");
    sql_script.push_str("-- Using union_by_name to handle schema variations across files\n");
    sql_script.push_str("CREATE TABLE bills AS\n");
    sql_script.push_str("SELECT \n");
    sql_script.push_str("    *,\n");
    sql_script.push_str("    filename as source_file\n");
    sql_script.push_str(&format!("FROM read_json_auto('{}/**/bills/*/metadata.json', \n", repos_dir_str));
    sql_script.push_str("    filename=true, \n");
    sql_script.push_str("    union_by_name=true);\n");
    sql_script.push_str("\n");

    // Create summary view
    sql_script.push_str("-- Create some useful views\n");
    sql_script.push_str("CREATE VIEW bills_summary AS\n");
    sql_script.push_str("SELECT \n");
    sql_script.push_str("    identifier,\n");
    sql_script.push_str("    title,\n");
    sql_script.push_str("    legislative_session,\n");
    sql_script.push_str("    jurisdiction->>'id' as jurisdiction_id,\n");
    sql_script.push_str("    jurisdiction->>'name' as jurisdiction_name,\n");
    sql_script.push_str("    json_array_length(actions) as action_count,\n");
    sql_script.push_str("    json_array_length(sponsorships) as sponsor_count,\n");
    sql_script.push_str("    source_file\n");
    sql_script.push_str("FROM bills;\n");
    sql_script.push_str("\n");

    // Show summary
    sql_script.push_str("-- Show summary\n");
    sql_script.push_str("SELECT 'Bills loaded:' as info, COUNT(*) as count FROM bills;\n");

    // Run duckdb as subprocess
    let mut duckdb_cmd = ProcessCommand::new("duckdb");
    duckdb_cmd.arg(&db_path_str);
    duckdb_cmd.stdin(std::process::Stdio::piped());
    duckdb_cmd.stdout(std::process::Stdio::piped());
    duckdb_cmd.stderr(std::process::Stdio::piped());

    let mut child = duckdb_cmd.spawn()?;
    
    // Write SQL to stdin
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(sql_script.as_bytes())?;
        stdin.flush()?;
    }

    // Wait for completion and capture output
    let output = child.wait_with_output()?;

    if !output.status.success() {
        eprintln!("Error loading data into DuckDB:");
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        return Err(anyhow::anyhow!("DuckDB command failed"));
    }

    // Print stdout (summary)
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.trim().is_empty() {
        print!("{}", stdout);
    }

    eprintln!("\n✅ Database created: {}", db_path.display());
    eprintln!("\nTo open in DuckDB UI, run:");
    eprintln!("  duckdb --ui {}", db_path.display());
    eprintln!("\nOr query from command line:");
    eprintln!("  duckdb {}", db_path.display());
    eprintln!("\nAvailable tables:");
    eprintln!("  - bills (bill metadata from metadata.json files)");
    eprintln!("  - bills_summary (summary view)");

    Ok(())
}

/// The jurisdictions a command was asked about (locale codes or OCD ids), or everything
/// already on disk when none were named. That keeps the common case short, and it never
/// implies we hold data we do not.
fn resolve_jurisdictions(
    repos_dir: &PathBuf,
    jurisdictions: &[String],
) -> anyhow::Result<Vec<govbot::query::Jurisdiction>> {
    let resolved: Vec<govbot::query::Jurisdiction> = if jurisdictions.is_empty() {
        govbot::git::get_available_locales(repos_dir)
            .map_err(|e| anyhow::anyhow!("{}", e))?
            .iter()
            .map(govbot::query::Jurisdiction::new)
            .collect()
    } else {
        let mut resolved = Vec::new();
        for raw in jurisdictions {
            let jurisdiction = govbot::query::ocd::parse_jurisdiction(raw).ok_or_else(|| {
                anyhow::anyhow!(
                    "Could not read {:?} as a jurisdiction. Use a locale code such as `il`, \
                     or an Open Civic Data id such as \
                     `ocd-jurisdiction/country:us/state:il/government`.",
                    raw
                )
            })?;
            resolved.push(jurisdiction);
        }
        resolved
    };
    if resolved.is_empty() {
        anyhow::bail!(
            "Nothing cloned at {} yet. Run `govbot clone <jurisdiction>` first.",
            repos_dir.display()
        );
    }
    Ok(resolved)
}

/// `govbot summarize`: see `govbot::summarize`.
fn run_summarize_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Summarize {
        jurisdictions,
        session,
        bills,
        tag,
        limit,
        all,
        force,
        dry_run,
        backend,
        max_chars,
        govbot_dir,
        tags_dir,
    } = cmd
    else {
        unreachable!()
    };
    let repos_dir = get_govbot_dir(govbot_dir)?;
    if !repos_dir.exists() {
        anyhow::bail!("No cloned data at {}. Run `govbot clone <jurisdiction>` first.", repos_dir.display());
    }
    let backend = govbot::summarize::backend_named(&backend)?;
    let options = govbot::summarize::Options {
        jurisdictions: resolve_jurisdictions(&repos_dir, &jurisdictions)?,
        repos_dir,
        tags_dir: match tags_dir {
            Some(dir) => PathBuf::from(dir),
            None => std::env::current_dir()?,
        },
        session,
        bills,
        tag,
        limit,
        all,
        force,
        dry_run,
        max_prompt_chars: max_chars,
    };
    // One JSON line per bill on stderr, so a window or script can show progress; the totals
    // are the one JSON object on stdout.
    let report = govbot::summarize::run(&options, backend.as_ref(), &mut |event| {
        eprintln!(
            "{}",
            serde_json::json!({
                "type": "summarize", "state": event.state, "session": event.session, "bill": event.bill,
                "status": event.status, "detail": event.detail, "ms": event.millis,
            })
        );
    })?;
    println!(
        "{}",
        serde_json::json!({
            "written": report.written, "fresh": report.fresh, "no_text": report.no_text,
            "rejected": report.rejected, "failed": report.failed, "would_run": report.would_run,
            "model": backend.model(),
        })
    );
    Ok(())
}

/// Run `govbot query`.
///
/// Resolves jurisdictions, hands off to `govbot::query`, and prints one JSON object.
/// Stdout carries JSON and nothing else, so this can be piped straight into `jq` or
/// read by a program; progress and warnings go to stderr.
async fn run_query_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Query {
        kind,
        jurisdictions,
        session,
        identifier,
        person,
        tag,
        min_score,
        min_confidence,
        text,
        subject,
        motion,
        chamber,
        limit,
        govbot_dir,
        tags_dir,
    } = cmd else {
        unreachable!()
    };

    let repos_dir = get_govbot_dir(govbot_dir)?;
    if !repos_dir.exists() {
        anyhow::bail!(
            "No cloned data at {}. Run `govbot clone <jurisdiction>` first.",
            repos_dir.display()
        );
    }

    let kind = govbot::query::QueryKind::parse(&kind)
        .ok_or_else(|| anyhow::anyhow!("Unknown query type: {}", kind))?;

    let min_confidence = govbot::query::Confidence::parse(&min_confidence)
        .ok_or_else(|| anyhow::anyhow!("Unknown confidence level: {}", min_confidence))?;

    let resolved = resolve_jurisdictions(&repos_dir, &jurisdictions)?;

    let tags_dir = match tags_dir {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir()?,
    };

    if kind == govbot::query::QueryKind::Catalog {
        for (flag, given) in [
            ("identifier", identifier.is_some()),
            ("person", person.is_some()),
            ("tag", tag.is_some()),
            ("min-score", min_score.is_some()),
            ("text", text.is_some()),
            ("subject", subject.is_some()),
            ("motion", motion.is_some()),
            ("chamber", chamber.is_some()),
            ("limit", limit.is_some()),
        ] {
            if given {
                anyhow::bail!(
                    "`--{flag}` does not apply to `query catalog`, which lists every bill. \
                     Filter the rows yourself, or use `query bills`."
                );
            }
        }
        let response =
            govbot::index::catalog::run(&repos_dir, &tags_dir, &resolved, session.as_deref())?;
        // Compact: a large state's catalog is megabytes, and its reader is a program.
        println!("{}", serde_json::to_string(&response)?);
        return Ok(());
    }

    if kind == govbot::query::QueryKind::Bill {
        for (flag, given) in [
            ("person", person.is_some()),
            ("tag", tag.is_some()),
            ("min-score", min_score.is_some()),
            ("text", text.is_some()),
            ("subject", subject.is_some()),
            ("motion", motion.is_some()),
            ("chamber", chamber.is_some()),
            ("limit", limit.is_some()),
        ] {
            if given {
                anyhow::bail!("`--{flag}` does not apply to `query bill`, which returns one bill.");
            }
        }
        let (Some(identifier), [jurisdiction]) = (identifier.as_deref(), resolved.as_slice()) else {
            anyhow::bail!(
                "`query bill` needs one --jurisdiction and an --identifier, e.g. \
                 `govbot query bill --jurisdiction il --identifier \"HB 1376\"`."
            );
        };
        let response =
            govbot::query::bill::run(&repos_dir, &tags_dir, jurisdiction, session.as_deref(), identifier)?;
        println!("{}", serde_json::to_string_pretty(&response)?);
        return Ok(());
    }

    let request = govbot::query::QueryRequest {
        kind,
        repos_dir,
        tags_dir,
        jurisdictions: resolved,
        session,
        identifier,
        person,
        tag,
        min_score,
        min_confidence,
        text,
        subject,
        limit: limit.unwrap_or(20),
        motion,
        chamber,
    };

    let response = govbot::query::run(&request)?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

/// Download a file from a URL to a local path
fn download_file(url: &str, path: &std::path::Path) -> anyhow::Result<()> {
    eprintln!("Downloading {}...", url);

    // `reqwest::blocking` builds its own tokio runtime and panics when that runtime
    // is dropped inside an async context — which is where every caller here sits,
    // since the commands are `async fn`s run with `block_on` on the big-stack thread in `main`. Doing the download
    // on a plain thread keeps the blocking runtime out of the async one.
    //
    // Without this, `govbot tag` panics the first time it runs on any machine that
    // does not already have the embedding model cached:
    //
    //     Cannot drop a runtime in a context where blocking is not allowed.
    let url = url.to_string();
    let path = path.to_path_buf();
    std::thread::spawn(move || -> anyhow::Result<()> {
        let response = reqwest::blocking::get(&url)?;
        if !response.status().is_success() {
            return Err(anyhow::anyhow!(
                "Failed to download {}: HTTP {}",
                url,
                response.status()
            ));
        }
        let mut file = std::fs::File::create(&path)?;
        std::io::copy(&mut response.bytes()?.as_ref(), &mut file)?;
        Ok(())
    })
    .join()
    .map_err(|_| anyhow::anyhow!("Download thread panicked"))?
}

/// Ensure embedding model and tokenizer exist; if missing, download them from Hugging Face.
/// Returns true if files are present/ready, false otherwise.
fn ensure_embedding_files(model_dir: &std::path::Path) -> bool {
    let model_path = model_dir.join("model.onnx");
    let tokenizer_path = model_dir.join("tokenizer.json");
    let _vocab_path = model_dir.join("vocab.txt");

    if model_path.exists() && tokenizer_path.exists() {
        return true;
    }

    eprintln!("Embedding files not found. Downloading all-MiniLM-L6-v2 (ONNX) to {}...", model_dir.display());

    // Use Xenova ONNX exports
    let onnx_url = "https://huggingface.co/Xenova/all-MiniLM-L6-v2/resolve/main/onnx/model.onnx";
    let tokenizer_url = "https://huggingface.co/Xenova/all-MiniLM-L6-v2/resolve/main/tokenizer.json";

    // Download tokenizer.json
    if !tokenizer_path.exists() {
        if let Err(e) = download_file(tokenizer_url, &tokenizer_path) {
            eprintln!("Failed to download tokenizer.json: {}", e);
            return false;
        }
    }

    // Download ONNX model
    if !model_path.exists() {
        if let Err(e) = download_file(onnx_url, &model_path) {
            eprintln!("Failed to download ONNX model: {}", e);
            return false;
        }
    }

    if !model_path.exists() || !tokenizer_path.exists() {
        eprintln!(
            "Download completed but model.onnx or tokenizer.json not found in {}",
            model_dir.display()
        );
        return false;
    }

    eprintln!("✅ Successfully downloaded embedding files!");
    true
}

/// Tag result structure: (tag_key, score_breakdown)
type TagResult = (String, govbot::ScoreBreakdown);

/// Check if a bill is already tagged in tag file(s) for the given session
/// If tag_name is Some, only checks that specific tag file
/// Returns a list of tag names that contain this bill
/// Write a tag file so a reader (`govbot audit`, running while tagging goes on) sees either the old
/// file or the new one, never half of one: write beside it, then rename over it.
fn write_tag_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

fn check_existing_tags(
    tags_dir: &PathBuf,
    bill_id: &str,
    tag_name: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut matched_tags = Vec::new();
    
    if !tags_dir.exists() {
        return Ok(matched_tags);
    }
    
    // If a specific tag is requested, only check that tag file
    if let Some(requested_tag) = tag_name {
        let tag_path = tags_dir.join(format!("{}.tag.json", requested_tag));
        if tag_path.exists() {
            match fs::read_to_string(&tag_path) {
                Ok(contents) => {
                    if let Ok(tag_file) = serde_json::from_str::<TagFile>(&contents) {
                        if tag_file.bills.contains_key(bill_id) {
                            matched_tags.push(requested_tag.to_string());
                        }
                    }
                }
                Err(_) => {
                    // Tag file exists but can't be read - return empty
                }
            }
        }
        return Ok(matched_tags);
    }
    
    // Otherwise, scan all .tag.json files in the tags directory
    for entry in fs::read_dir(tags_dir)? {
        let entry = entry?;
        let path = entry.path();
        
        if let Some(ext) = path.extension() {
            if ext == "json" {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    // Remove .tag suffix if present (e.g., "budget.tag" -> "budget")
                    let tag_name = stem.strip_suffix(".tag").unwrap_or(stem);
                    
                    match fs::read_to_string(&path) {
                        Ok(contents) => {
                            if let Ok(tag_file) = serde_json::from_str::<TagFile>(&contents) {
                                // Check if bill_id exists in bills map
                                if tag_file.bills.contains_key(bill_id) {
                                    matched_tags.push(tag_name.to_string());
                                }
                            }
                        }
                        Err(_) => {
                            // Skip files that can't be read
                            continue;
                        }
                    }
                }
            }
        }
    }
    
    Ok(matched_tags)
}

async fn run_tag_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Tag {
        tag_name,
        output_dir,
        govbot_dir,
        overwrite,
    } = cmd else {
        unreachable!()
    };

    // Check if govbot.yml exists in current directory
    let current_dir = std::env::current_dir()?;
    let default_tags_cfg = current_dir.join("govbot.yml");

    // Model/tokenizer directory: prefer user-specified govbot-dir or env GOVBOT_DIR, else default govbot_data
    let model_dir: PathBuf = if let Some(ref dir) = govbot_dir {
        PathBuf::from(dir)
    } else if let Ok(dir) = std::env::var("GOVBOT_DIR") {
        PathBuf::from(dir)
    } else {
        current_dir.join("govbot_data")
    };
    fs::create_dir_all(&model_dir)?;
    let model_path = model_dir.join("model.onnx");
    let tokenizer_path = model_dir.join("tokenizer.json");
    
    // Require govbot.yml
    if !default_tags_cfg.exists() {
        return Err(anyhow::anyhow!(
            "govbot.yml not found in current directory"
        ));
    }

    // Load tag definitions (needed for both embedding and keyword fallback)
    let tag_defs = govbot::embeddings::load_tags_config(&default_tags_cfg)
        .map_err(|e| anyhow::anyhow!("Failed to parse govbot.yml: {}", e))?;

    // Try embedding mode first
    let embedding_matcher = if ensure_embedding_files(&model_dir) {
        let tags_path = default_tags_cfg.clone();

        eprintln!("Using embedding mode:");
        eprintln!("  Model: {}", model_path.display());
        eprintln!("  Tokenizer: {}", tokenizer_path.display());
        eprintln!("  Tags config: {}", tags_path.display());

        match TagMatcher::from_files(&model_path, &tokenizer_path, &tags_path) {
            Ok(matcher) => Some(matcher),
            Err(e) => {
                eprintln!("Warning: Failed to initialize embedding matcher: {}", e);
                eprintln!("Falling back to keyword-based matching.");
                None
            }
        }
    } else {
        eprintln!("Embedding files not available; using keyword-based matching.");
        eprintln!("  Tags config: {}", default_tags_cfg.display());
        None
    };
    
    // Determine output directory
    // If govbot.yml exists, use its directory as the base output directory
    let base_output_dir = if default_tags_cfg.exists() {
        // Use the directory containing govbot.yml
        default_tags_cfg.parent()
            .unwrap_or(&current_dir)
            .to_path_buf()
    } else if let Some(ref dir) = output_dir {
        PathBuf::from(dir)
    } else if let Some(ref dir) = govbot_dir {
        PathBuf::from(dir)
    } else if let Ok(dir) = std::env::var("GOVBOT_DIR") {
        PathBuf::from(dir)
    } else {
        // Default to current directory
        current_dir
    };
    
    // Read JSON lines from stdin
    let stdin = io::stdin();
    let reader = BufReader::new(stdin.lock());
    
    let mut processed_count = 0;
    let mut skipped_count = 0;
    let mut read_count: usize = 0;

    // Bill ids scored in this run, per session tags directory. Written into every
    // evaluated topic's tag file once stdin ends (see `record_scored_bills`), so a
    // session that was scored but matched nothing still gets a tag file, and
    // `query bills --tag` can tell how much of a session has been scored.
    let mut scored_this_run: std::collections::BTreeMap<PathBuf, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    // Bills already scored in this run, with the topics they matched.
    let mut seen_bills: std::collections::HashMap<(PathBuf, String), Vec<String>> = std::collections::HashMap::new();
    
    eprintln!("Reading JSON lines from stdin...");
    
    for line_result in reader.lines() {
        let line = line_result?;
        let line = line.trim();
        if line.is_empty() {
            read_count += 1;
            if read_count % 100 == 0 {
                eprintln!("Read {} lines (processed {}, skipped {})...", read_count, processed_count, skipped_count);
            }
            continue;
        }
        
        read_count += 1;
        // Parse JSON line (assumes default selector format)
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(json_value) => {
                // Extract bill_id from top-level "id" field (default selector format)
                let bill_id_opt = json_value
                    .get("id")
                    .and_then(|id| id.as_str());

                // Extract text from JSON for embedding comparison
                let bill_text = ocd_files_select_default(&json_value);
                
                // Extract path info from sources.log (default selector format)
                let path_info = json_value
                    .get("sources")
                    .and_then(|sources| sources.get("log"))
                    .and_then(|path| path.as_str())
                    .and_then(|log_path| layout::path_info(log_path))
                    .or_else(|| {
                        // Fallback: use default values if we can't determine
                        Some(("us".to_string(), "unknown".to_string(), "unknown".to_string()))
                    });

                // Process if we have path info (from sources.log in default selector format)
                if let Some((country, state, session_id)) = path_info {
                    // Get bill_id - use "id" from default selector, or generate from text hash if missing
                    let bill_id = bill_id_opt.map(|s| s.to_string()).unwrap_or_else(|| {
                        let text_hash = hash_text(&bill_text);
                        format!("entry_{}", &text_hash[..8])
                    });
                    
                    // Determine tags directory
                    let tags_dir = base_output_dir
                        .join(layout::folder("country", &country))
                        .join(layout::state_folders(&state))
                        .join("sessions")
                        .join(&session_id)
                        .join("tags");
                    
                    // Validate tag_name if provided
                    if let Some(ref requested_tag) = tag_name {
                        if !tag_defs.iter().any(|td| td.name == *requested_tag) {
                            return Err(anyhow::anyhow!(
                                "Tag '{}' not found in govbot.yml. Available tags: {}",
                                requested_tag,
                                tag_defs.iter().map(|td| td.name.clone()).collect::<Vec<_>>().join(", ")
                            ));
                        }
                    }
                    
                    // Fast path: check if bill is already tagged (unless overwrite is set)
                    let mut matched_tags: Vec<String> = Vec::new();
                    let mut should_run_tagging = overwrite;
                    
                    // A bill has a log entry per action, so one run sees it many times. Score it
                    // once: later entries reuse the first result instead of re-reading every tag
                    // file and re-running the model (this was most of a state's tagging time).
                    if let Some(previous) = seen_bills.get(&(tags_dir.clone(), bill_id.clone())) {
                        matched_tags = previous.clone();
                        should_run_tagging = false;
                    } else if !overwrite {
                        match check_existing_tags(&tags_dir, &bill_id, tag_name.as_deref()) {
                            Ok(existing_tags) => {
                                if !existing_tags.is_empty() {
                                    // Bill is already tagged - output the line and skip tagging
                                    matched_tags = existing_tags;
                                    should_run_tagging = false;
                                } else {
                                    // Bill not found in tag file(s) - need to run tagging
                                    should_run_tagging = true;
                                }
                            }
                            Err(e) => {
                                // Error checking tags - run tagging to be safe
                                eprintln!("Warning: Error checking existing tags for {}: {}", bill_id, e);
                                should_run_tagging = true;
                            }
                        }
                    }
                    
                    // Run tagging logic if needed
                    if should_run_tagging {
                        scored_this_run
                            .entry(tags_dir.clone())
                            .or_default()
                            .insert(bill_id.clone());

                        // Choose strategy based on mode
                        let mut tags: Vec<TagResult> = if let Some(matcher) = embedding_matcher.as_ref() {
                            match matcher.match_json_value(&json_value) {
                                Ok(results) => results,
                                Err(e) => {
                                    eprintln!("Error running embedding matcher for bill {}: {}", bill_id, e);
                                    eprintln!("Falling back to keyword-based matching for this entry.");
                                    // Fall back to keyword matching for this entry
                                    govbot::embeddings::match_tags_keywords(&tag_defs, &json_value)
                                }
                            }
                        } else {
                            // Use keyword-based fallback matcher
                            govbot::embeddings::match_tags_keywords(&tag_defs, &json_value)
                        };
                        
                        // Filter to specific tag if requested
                        if let Some(ref requested_tag) = tag_name {
                            tags.retain(|(tag, _)| tag == requested_tag);
                        }
                        
                        // Extract tag names from results
                        matched_tags = tags.iter().map(|(tag_name, _)| tag_name.clone()).collect();
                        seen_bills.insert((tags_dir.clone(), bill_id.clone()), matched_tags.clone());
                        
                        // Save tags to files if we found matches
                        if !tags.is_empty() {
                            let text_hash = hash_text(&bill_text);
                            
                            // Write per-tag files immediately
                            fs::create_dir_all(&tags_dir)?;

                            // Get current timestamp for metadata
                            let now = chrono::Utc::now().to_rfc3339();
                            let model_path_str = if embedding_matcher.is_some() {
                                model_path.to_string_lossy().to_string()
                            } else {
                                "keyword-fallback".to_string()
                            };

                            for (tag_key, score_breakdown) in tags {
                                let tag_path = tags_dir.join(format!("{}.tag.json", tag_key));

                                // Load or create TagFile structure
                                let mut tag_file: TagFile = if tag_path.exists() {
                                        match fs::read_to_string(&tag_path) {
                                            Ok(contents) => {
                                                serde_json::from_str(&contents).unwrap_or_else(|_| {
                                                    // If parsing fails, create a new TagFile
                                                    let tag_def = tag_defs
                                                        .iter()
                                                        .find(|td| td.name == tag_key)
                                                        .cloned()
                                                        .unwrap_or_else(|| govbot::TagDefinition {
                                                            name: tag_key.clone(),
                                                            description: String::new(),
                                                            examples: Vec::new(),
                                                            include_keywords: Vec::new(),
                                                            exclude_keywords: Vec::new(),
                                                            negative_examples: Vec::new(),
                                                            threshold: 0.5,
                                                        });
                                                    
                                                    let tag_config_hash = hash_text(&serde_json::to_string(&tag_def).unwrap_or_default());
                                                    
                                                    TagFile {
                                                        metadata: TagFileMetadata {
                                                            last_run: now.clone(),
                                                            model: model_path_str.clone(),
                                                            tag_config_hash,
                                                        },
                                                        tag_config: tag_def,
                                                        text_cache: HashMap::new(),
                                                        bills: HashMap::new(),
                                                        scored_bills: None,
                                                    }
                                                })
                                            }
                                            Err(_) => {
                                                // Create new TagFile
                                                let tag_def = tag_defs
                                                    .iter()
                                                    .find(|td| td.name == tag_key)
                                                    .cloned()
                                                    .unwrap_or_else(|| govbot::TagDefinition {
                                                        name: tag_key.clone(),
                                                        description: String::new(),
                                                        examples: Vec::new(),
                                                        include_keywords: Vec::new(),
                                                        exclude_keywords: Vec::new(),
                                                        negative_examples: Vec::new(),
                                                        threshold: 0.5,
                                                    });
                                                
                                                let tag_config_hash = hash_text(&serde_json::to_string(&tag_def)?);
                                                
                                                TagFile {
                                                    metadata: TagFileMetadata {
                                                        last_run: now.clone(),
                                                        model: model_path_str.clone(),
                                                        tag_config_hash,
                                                    },
                                                    tag_config: tag_def,
                                                    text_cache: HashMap::new(),
                                                    bills: HashMap::new(),
                                                    scored_bills: None,
                                                }
                                            }
                                        }
                                    } else {
                                        // Create new TagFile
                                        let tag_def = tag_defs
                                            .iter()
                                            .find(|td| td.name == tag_key)
                                            .cloned()
                                            .unwrap_or_else(|| govbot::TagDefinition {
                                                name: tag_key.clone(),
                                                description: String::new(),
                                                examples: Vec::new(),
                                                include_keywords: Vec::new(),
                                                exclude_keywords: Vec::new(),
                                                negative_examples: Vec::new(),
                                                threshold: 0.5,
                                            });
                                        
                                        let tag_config_hash = hash_text(&serde_json::to_string(&tag_def)?);
                                        
                                        TagFile {
                                            metadata: TagFileMetadata {
                                                last_run: now.clone(),
                                                model: model_path_str.clone(),
                                                tag_config_hash,
                                            },
                                            tag_config: tag_def,
                                            text_cache: HashMap::new(),
                                            bills: HashMap::new(),
                                            scored_bills: None,
                                        }
                                    };

                                // Update metadata
                                tag_file.metadata.last_run = now.clone();
                                tag_file.metadata.model = model_path_str.clone();
                                
                                // Update tag config if it changed
                                let current_tag_def = tag_defs
                                    .iter()
                                    .find(|td| td.name == tag_key)
                                    .cloned()
                                    .unwrap_or_else(|| tag_file.tag_config.clone());
                                
                                let current_config_hash = hash_text(&serde_json::to_string(&current_tag_def)?);
                                if current_config_hash != tag_file.metadata.tag_config_hash {
                                    tag_file.tag_config = current_tag_def;
                                    tag_file.metadata.tag_config_hash = current_config_hash;
                                }
                                
                                // Add text to cache if not present
                                if !tag_file.text_cache.contains_key(&text_hash) {
                                    tag_file.text_cache.insert(text_hash.clone(), bill_text.clone());
                                }
                                
                                // Add/update bill result
                                tag_file.bills.insert(bill_id.to_string(), BillTagResult {
                                    text_hash: text_hash.clone(),
                                    score: score_breakdown,
                                });

                                // Write updated TagFile
                                let json_string = serde_json::to_string_pretty(&tag_file)?;
                                write_tag_file(&tag_path, &json_string)?;
                            }
                        }
                    }
                    
                    // Output the line if it matches tags (filter mode)
                    // If a specific tag was requested, only output if that tag matches
                    // Otherwise, output if any tag matches
                    let should_output = if let Some(ref requested_tag) = tag_name {
                        matched_tags.contains(requested_tag)
                    } else {
                        !matched_tags.is_empty()
                    };
                    
                    if should_output {
                        write_json_line(line)?;
                    }
                    
                    processed_count += 1;
                    if processed_count % 50 == 0 {
                        eprintln!("Processed {} entries (matched: {} tags)...", processed_count, matched_tags.len());
                    }
                } else {
                    // No path info - skip this entry (default selector should always provide sources.log)
                    skipped_count += 1;
                }
            }
            Err(_e) => {
                // Skip malformed/empty lines quietly
                skipped_count += 1;
            }
        }

        if read_count % 100 == 0 {
            eprintln!("Read {} lines (processed {}, skipped {})...", read_count, processed_count, skipped_count);
        }
    }
    
    // Every topic this run evaluated: the requested one, or all of them.
    let evaluated_topics: Vec<&govbot::TagDefinition> = tag_defs
        .iter()
        .filter(|td| tag_name.as_ref().map_or(true, |requested| td.name == *requested))
        .collect();
    let model_name = if embedding_matcher.is_some() {
        model_path.to_string_lossy().to_string()
    } else {
        "keyword-fallback".to_string()
    };
    for (tags_dir, bill_ids) in &scored_this_run {
        for tag_def in &evaluated_topics {
            // A bill scored again that no longer matches this topic must lose its old match
            // (an older run's keywords may have matched it): the file reflects this run's definition.
            let stale: std::collections::BTreeSet<String> = bill_ids
                .iter()
                .filter(|b| !seen_bills.get(&(tags_dir.clone(), (*b).clone())).is_some_and(|m| m.contains(&tag_def.name)))
                .cloned()
                .collect();
            record_scored_bills(tags_dir, tag_def, bill_ids, &stale, &model_name)?;
        }
    }

    eprintln!("\nProcessed: {}, Skipped: {}", processed_count, skipped_count);
    eprintln!("\n✅ Tagging complete!");
    
    Ok(())
}

/// Add `bill_ids` to the `scored_bills` of one topic's tag file in one session,
/// creating the file (with empty `bills`) if nothing matched there.
///
/// Matches were already written as they were found, so this only records which
/// bills were looked at. Bills already in `bills` count as scored too: a file from
/// before `scored_bills` existed, or a run interrupted before reaching this point,
/// still proves those were scored.
///
/// An existing file that does not parse is an error naming it, not something to
/// overwrite: it may hold scores that took a long time to compute.
fn record_scored_bills(
    tags_dir: &std::path::Path,
    tag_def: &govbot::TagDefinition,
    bill_ids: &std::collections::BTreeSet<String>,
    no_longer_matching: &std::collections::BTreeSet<String>,
    model_name: &str,
) -> anyhow::Result<()> {
    let tag_path = tags_dir.join(format!("{}.tag.json", tag_def.name));
    let now = chrono::Utc::now().to_rfc3339();
    let mut tag_file: TagFile = match fs::read_to_string(&tag_path) {
        Ok(contents) => serde_json::from_str(&contents).map_err(|e| {
            anyhow::anyhow!(
                "Tag file {} is not valid: {}. Fix or delete it, then run `govbot tag` again.",
                tag_path.display(),
                e
            )
        })?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => TagFile {
            metadata: TagFileMetadata {
                last_run: now.clone(),
                model: model_name.to_string(),
                tag_config_hash: hash_text(&serde_json::to_string(tag_def)?),
            },
            tag_config: tag_def.clone(),
            text_cache: HashMap::new(),
            bills: HashMap::new(),
            scored_bills: None,
        },
        Err(e) => {
            return Err(anyhow::anyhow!("Could not read tag file {}: {}", tag_path.display(), e))
        }
    };

    for b in no_longer_matching {
        tag_file.bills.remove(b);
    }
    // Every bill in `bills` was scored with the definition now in the file.
    let hash = hash_text(&serde_json::to_string(tag_def)?);
    if hash != tag_file.metadata.tag_config_hash {
        tag_file.tag_config = tag_def.clone();
        tag_file.metadata.tag_config_hash = hash;
    }
    let mut scored = tag_file.scored_bills.take().unwrap_or_default();
    scored.extend(tag_file.bills.keys().cloned());
    scored.extend(bill_ids.iter().cloned());
    tag_file.scored_bills = Some(scored);
    tag_file.metadata.last_run = now;
    tag_file.metadata.model = model_name.to_string();

    fs::create_dir_all(tags_dir)?;
    write_tag_file(&tag_path, &serde_json::to_string_pretty(&tag_file)?)?;
    Ok(())
}

async fn run_build_command(cmd: Command) -> anyhow::Result<()> {
    let Command::Build {
        tags,
        limit,
        output_dir,
        output_file,
        govbot_dir,
    } = cmd else {
        unreachable!()
    };
    
    // Check if govbot.yml exists in current directory
    let current_dir = std::env::current_dir()?;
    let config_path = current_dir.join("govbot.yml");
    
    if !config_path.exists() {
        return Err(anyhow::anyhow!("govbot.yml not found in current directory"));
    }
    
    // Load configuration
    let config = load_config(&config_path)?;
    
    // Get tags configuration
    let tags_config = config.get("tags")
        .and_then(|t| t.as_object())
        .ok_or_else(|| anyhow::anyhow!("No tags found in configuration"))?;
    
    // Determine which tags to use
    let tags_to_use: Vec<String> = if tags.is_empty() {
        // Use tags from build config, or all tags
        if let Some(build_tags) = config.get("build")
            .and_then(|p| p.get("tags"))
            .and_then(|t| t.as_array())
        {
            build_tags
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        } else {
            tags_config.keys().cloned().collect()
        }
    } else {
        tags
    };
    
    // Validate tags exist
    for tag in &tags_to_use {
        if !tags_config.contains_key(tag) {
            return Err(anyhow::anyhow!("Tag '{}' not found in configuration", tag));
        }
    }
    
    if tags_to_use.is_empty() {
        return Err(anyhow::anyhow!("No valid tags to process"));
    }
    
    // Get build configuration
    let build_config = config.get("build").and_then(|p| p.as_object());
    
    // Get output directory
    let output_dir_path = if let Some(dir) = output_dir {
        PathBuf::from(dir)
    } else {
        let dir_str = build_config
            .and_then(|p| p.get("output_dir"))
            .and_then(|d| d.as_str())
            .unwrap_or("docs");
        PathBuf::from(dir_str)
    };
    
    // Get output filename
    let output_filename = if let Some(file) = output_file {
        file
    } else {
        build_config
            .and_then(|p| p.get("output_file"))
            .and_then(|f| f.as_str())
            .unwrap_or("feed.xml")
            .to_string()
    };
    
    // Get feed metadata
    let feed_title = build_config
        .and_then(|p| p.get("title"))
        .and_then(|t| t.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            format!("{} Legislation", tags_to_use.iter()
                .map(|t| t.replace('_', " ").split_whitespace()
                    .map(|w| {
                        let mut chars = w.chars();
                        match chars.next() {
                            None => String::new(),
                            Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "))
                .collect::<Vec<_>>()
                .join(" & "))
        });
    
    let feed_description = build_config
        .and_then(|p| p.get("description"))
        .and_then(|d| d.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            let mut descs = Vec::new();
            for tag_name in &tags_to_use {
                if let Some(tag_obj) = tags_config.get(tag_name).and_then(|t| t.as_object()) {
                    if let Some(desc) = tag_obj.get("description").and_then(|d| d.as_str()) {
                        let tag_title = tag_name.replace('_', " ").split_whitespace()
                            .map(|w| {
                                let mut chars = w.chars();
                                match chars.next() {
                                    None => String::new(),
                                    Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        descs.push(format!("{}: {}", tag_title, &desc[..desc.len().min(200)]));
                    }
                }
            }
            if descs.is_empty() {
                "Legislative updates".to_string()
            } else {
                descs.join(" | ")
            }
        });
    
    let feed_link = build_config
        .and_then(|p| p.get("base_url"))
        .and_then(|u| u.as_str())
        .unwrap_or("https://example.com");
    
    let base_url = Some(feed_link);
    
    // Get repos
    let repos = get_repos_from_config(&config);
    
    // Get repos to process
    let repos_to_process: Vec<String> = if repos == vec!["all".to_string()] {
        Vec::new() // Empty means all repos
    } else {
        repos
    };
    
    // Get limit - parse "none" as no limit, otherwise parse as usize
    // Default to 100 if not specified
    let limit_str_opt = limit.or_else(|| {
        build_config
            .and_then(|p| p.get("limit"))
            .and_then(|l| {
                if let Some(s) = l.as_str() {
                    Some(s.to_string())
                } else if let Some(n) = l.as_u64() {
                    Some(n.to_string())
                } else {
                    None
                }
            })
    });
    
    let limit_value: Option<usize> = if let Some(limit_str) = limit_str_opt {
        if limit_str.to_lowercase() == "none" {
            None // No limit
        } else {
            limit_str.parse().ok()
        }
    } else {
        Some(100) // Default to 100 items
    };
    
    // Run logs command and collect entries
    eprintln!("Collecting log entries for tags: {}", tags_to_use.join(", "));
    let mut entries = Vec::new();
    
    // Get the base govbot directory (not the repos subdirectory)
    // The logs command expects the base directory and will append /repos itself
    let base_govbot_dir = if let Some(ref gd) = govbot_dir {
        gd.clone()
    } else if let Ok(gd) = std::env::var("GOVBOT_DIR") {
        gd
    } else {
        // Default: $CWD/govbot_data
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("govbot_data")
            .to_string_lossy()
            .to_string()
    };
    
    // Call logs command as subprocess and parse JSON output
    // Use current executable (govbot binary)
    let exe = std::env::current_exe()
        .unwrap_or_else(|_| PathBuf::from("govbot"));
    
    let mut cmd = ProcessCommand::new(exe);
    cmd.arg("logs")
        .arg("--join")
        .arg("bill,tags")
        .arg("--select")
        .arg("default")
        .arg("--filter")
        .arg("default")
        .arg("--sort")
        .arg("DESC");
    
    // Only add --govbot-dir if it's not the default
    if !base_govbot_dir.is_empty() && base_govbot_dir != "govbot_data" {
        cmd.arg("--govbot-dir").arg(&base_govbot_dir);
    }
    
    if !repos_to_process.is_empty() {
        cmd.arg("--repos");
        for repo in &repos_to_process {
            cmd.arg(repo);
        }
    }
    
    // Don't pass limit to logs command - we'll limit after filtering/sorting
    // This ensures we get the best entries, not just the first N from each repo
    
    let output = cmd.output()?;
    
    // Check return code
    if !output.status.success() {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        eprintln!("Error: logs command failed with exit code: {:?}", output.status.code());
        eprintln!("Stderr: {}", stderr_str);
        return Err(anyhow::anyhow!("Failed to collect log entries"));
    }
    
    // Check if there were any errors in stderr (but compilation messages are OK)
    if !output.stderr.is_empty() {
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        // Filter out compilation messages
        let filtered_stderr: Vec<&str> = stderr_str
            .lines()
            .filter(|line| !line.contains("Compiling") && !line.contains("Finished"))
            .collect();
        if !filtered_stderr.is_empty() {
            eprintln!("Warning from logs command: {}", filtered_stderr.join("\n"));
        }
    }
    
    // Parse JSON lines from output
    let mut total_entries = 0;
    let mut filtered_entries = 0;
    let stdout_str = String::from_utf8_lossy(&output.stdout);
    
    if stdout_str.trim().is_empty() {
        eprintln!("Warning: logs command returned no output. Make sure repositories are cloned and contain log files.");
    }
    
    for line in stdout_str.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(entry) => {
                total_entries += 1;
                if filter_by_tags(&entry, &tags_to_use) {
                    entries.push(entry);
                    filtered_entries += 1;
                }
            }
            Err(e) => {
                // Skip invalid JSON lines (might be compilation output that leaked through)
                if !line.contains("Compiling") && !line.contains("Finished") {
                    eprintln!("Warning: Failed to parse JSON line: {}", e);
                }
            }
        }
    }
    
    if total_entries == 0 {
        eprintln!("Warning: No log entries found. Make sure repositories are cloned and contain log files.");
    } else if filtered_entries == 0 && !tags_to_use.is_empty() {
        eprintln!("Warning: Found {} entries but none matched the specified tags. Entries may not have tags yet - consider running 'govbot tag' first, or build without --tags to include all entries.", total_entries);
    }
    
    // Deduplicate and sort
    entries = deduplicate_entries(entries);
    entries = sort_by_timestamp(entries);
    
    // Apply limit (default is 100)
    let original_count = entries.len();
    if let Some(lim) = limit_value {
        entries.truncate(lim);
        if original_count > lim {
            eprintln!("Limited feed to {} entries (RSS standard). Use --limit none to include all {} entries.", lim, original_count);
        }
    }
    
    // Create output directory
    fs::create_dir_all(&output_dir_path)?;
    
    // Generate RSS
    eprintln!("Generating RSS feed with {} entries...", entries.len());
    let rss_xml = rss::json_to_rss(
        entries.clone(),
        &feed_title,
        &feed_description,
        feed_link,
        base_url.as_deref(),
        "en-us",
    );
    
    // Write RSS feed
    let rss_output_path = output_dir_path.join(&output_filename);
    fs::write(&rss_output_path, rss_xml)?;
    eprintln!("✓ Generated RSS feed: {}", rss_output_path.display());
    
    // Generate HTML
    eprintln!("Generating HTML index with {} entries...", entries.len());
    // Only pass title if it was explicitly set in config (not auto-generated)
    let html_title = build_config
        .and_then(|p| p.get("title"))
        .and_then(|t| t.as_str())
        .filter(|s| !s.trim().is_empty());
    let html_content = rss::json_to_html(
        entries,
        html_title,
        feed_link,
        base_url.as_deref(),
    );
    
    // Write HTML index
    let html_output_path = output_dir_path.join("index.html");
    fs::write(&html_output_path, html_content)?;
    eprintln!("✓ Generated HTML index: {}", html_output_path.display());
    eprintln!("  Tags included: {}", tags_to_use.join(", "));
    
    Ok(())
}

/// Which build `govbot update` would install: the tag to download and its version, after
/// comparing with the running one. None means there is nothing to install.
async fn plan_update(nightly: bool, check: bool) -> anyhow::Result<Option<String>> {
    use govbot::update_check::{self as uc, Decision};
    // CI points the update at a local build: install it without asking the network.
    #[cfg(windows)]
    {
        if govbot::self_update::url_override().is_some() {
            return Ok(Some("nightly".to_string()));
        }
    }
    // The version word to compare; the long form (with commit and date) is only for messages.
    let running = env!("GOVBOT_VERSION");
    let (tag, latest) = if nightly {
        ("nightly".to_string(), uc::latest_nightly_version().await)
    } else {
        // A failed check is an error, not "no release": a bad minute at GitHub must not
        // turn into a nightly install.
        let latest = uc::latest_release_tag().await.map_err(|why| {
            anyhow::anyhow!("Could not check for the latest release ({why}). Try again in a moment, or use --nightly.")
        })?;
        let release = match latest {
            uc::LatestRelease::Tag(tag) => uc::release_version(&tag).map(|v| (tag, v)),
            uc::LatestRelease::None => None,
        };
        match release {
            Some((tag, version)) => (tag, Some(version)),
            None => {
                eprintln!("There is no release with the command-line tool yet, so this uses the nightly build (same as --nightly).");
                ("nightly".to_string(), uc::latest_nightly_version().await)
            }
        }
    };
    let Some(latest) = latest else {
        eprintln!("Could not find out the latest version (offline?). Installing the {tag} build anyway.");
        return Ok((!check).then_some(tag));
    };
    let running_word = running.split_whitespace().next().unwrap_or(running);
    match uc::decide(running, &latest) {
        Decision::Current => {
            eprintln!("Already on {running_word} (the latest {}).", if nightly { "nightly" } else { "release" });
            Ok(None)
        }
        Decision::Ahead => {
            eprintln!("This govbot ({running_word}) is newer than the latest {} ({latest}); nothing to do.", if nightly { "nightly" } else { "release" });
            Ok(None)
        }
        Decision::Update => {
            eprintln!("Updating {running_word} to {latest}.");
            Ok((!check).then_some(tag))
        }
        Decision::Unknown => {
            eprintln!("This govbot says {running_word}, which can't be compared with {latest}; installing {latest}.");
            Ok((!check).then_some(tag))
        }
    }
}

/// `govbot update` on Windows: no `sh` there, and a running govbot.exe can only be renamed,
/// so govbot fetches the build itself (see `self_update`).
#[cfg(windows)]
async fn run_update_command(nightly: bool, check: bool) -> anyhow::Result<()> {
    use govbot::self_update;
    let Some(tag) = plan_update(nightly, check).await? else { return Ok(()) };
    let url = self_update::zip_url(&tag);
    let exe = self_update::running_exe()?;
    eprintln!("Downloading {url}");
    let bytes = reqwest::get(&url).await?.error_for_status()?.bytes().await?;
    self_update::update_from_zip(&exe, &bytes, self_update::starts)?;
    eprintln!("\n✅ Updated {}", exe.display());
    Ok(())
}

#[cfg(not(windows))]
async fn run_update_command(nightly: bool, check: bool) -> anyhow::Result<()> {
    let Some(tag) = plan_update(nightly, check).await? else { return Ok(()) };
    let install_script_url = "https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.sh";

    eprintln!("Downloading and running install script from: {}", install_script_url);

    // Execute the install script by piping curl directly to sh
    // This avoids issues with shebang lines being interpreted as commands
    let mut cmd = ProcessCommand::new("sh");
    cmd.arg("-c");
    cmd.arg(&format!("curl -fsSL {} | sh", install_script_url));
    // The script installs the nightly unless told which release to fetch.
    cmd.env("GOVBOT_TAG", &tag);

    // Inherit stdin/stdout/stderr so the install script can interact with the user
    cmd.stdin(std::process::Stdio::inherit());
    cmd.stdout(std::process::Stdio::inherit());
    cmd.stderr(std::process::Stdio::inherit());

    let status = cmd.status()?;

    if status.success() {
        eprintln!("\n✅ Update completed successfully!");
        eprintln!("You may need to restart your terminal or run 'source ~/.zshrc' (or your shell profile) to use the updated version.");
    } else {
        return Err(anyhow::anyhow!("Update failed with exit code: {}", status.code().unwrap_or(-1)));
    }

    Ok(())
}

/// Every command's future lives in `real_main`'s state machine, which grows with each subcommand. A
/// debug build on Windows (1 MB main-thread stack, big MSVC frames) overflowed before parsing arguments,
/// so run it on a thread with room instead.
fn main() -> anyhow::Result<()> {
    let worker = std::thread::Builder::new()
        .name("govbot-main".into())
        .stack_size(16 << 20)
        .spawn(|| -> anyhow::Result<()> {
            tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(real_main())
        })?;
    match worker.join() {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

async fn real_main() -> anyhow::Result<()> {
    let args = Args::parse();

    match args.command {
        Some(cmd @ Command::Clone { .. }) => {
            run_clone_command(cmd).await
        }
        Some(cmd @ Command::Delete { .. }) => {
            run_delete_command(cmd).await
        }
        Some(Command::Index {
            kind,
            govbot_dir,
            commit_manifest,
            ids,
        }) => {
            let repos_dir = get_govbot_dir(govbot_dir)?;
            let index_root = repos_dir.parent().unwrap_or(&repos_dir).join("index");
            let kinds = govbot::index::kinds_for(&kind);
            let out = govbot::index::run(&repos_dir, &index_root, &kinds, commit_manifest, ids)?;
            println!("{out}");
            Ok(())
        }
        Some(cmd @ Command::Query { .. }) => {
            run_query_command(cmd).await
        }
        Some(cmd @ Command::Logs { .. }) => {
            run_logs_command(cmd).await
        }
        Some(cmd @ Command::Load { .. }) => {
            run_load_command(cmd).await
        }
        Some(cmd @ Command::Roster { .. }) => run_roster_command(cmd),
        Some(Command::Sign { cmd }) => govbot::signing::run_cli(cmd),
        Some(Command::Contribute { cmd }) => {
            // Docker and the spot checks are blocking; keep them off the async runtime's threads.
            let code = tokio::task::spawn_blocking(move || govbot::contribute::run_cli(cmd)).await??;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        Some(Command::Issues { list, add, remove, define, description, keywords, file }) => {
            if (define.is_some() as u8) + (!add.is_empty() as u8) + (!remove.is_empty() as u8) > 1 {
                anyhow::bail!("use one of --define, --add or --remove");
            }
            if !remove.is_empty() {
                let path = file.unwrap_or_else(|| PathBuf::from("govbot.yml"));
                let out = govbot::issues::remove(&path, &remove)?;
                println!("{}", serde_json::to_string_pretty(&out)?);
                return Ok(());
            }
            if let Some(slug) = define {
                let path = file.unwrap_or_else(|| PathBuf::from("govbot.yml"));
                let out = govbot::issues::define(&path, &slug, &description.unwrap_or_default(), &keywords)?;
                println!("{}", serde_json::to_string_pretty(&out)?);
                return Ok(());
            }
            if list {
                println!("{}", serde_json::to_string_pretty(&govbot::issues::list_json())?);
                return Ok(());
            }
            if add.is_empty() {
                anyhow::bail!("use --list, --add housing,schools, --remove <names>, or --define <name> --description <text>");
            }
            let path = file.unwrap_or_else(|| PathBuf::from("govbot.yml"));
            let out = govbot::issues::add(&path, &add)?;
            println!("{}", serde_json::to_string_pretty(&out)?);
            Ok(())
        }
        Some(Command::Audit { state, lower, upper, cd, ward, chamber, tags, since, govbot_dir, tags_dir }) => {
            let data_dir = get_govbot_dir(govbot_dir)?
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("govbot_data"));
            if chamber.is_some() && (lower.is_some() || upper.is_some() || cd.is_some() || ward.is_some()) {
                anyhow::bail!("--chamber audits a whole chamber; it can't be combined with --lower, --upper, --cd or --ward.");
            }
            let req = govbot::query::audit::AuditRequest {
                data_dir,
                tags_dir: tags_dir.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")),
                state: state.to_lowercase(),
                location: govbot::reps::Location { method: "districts", lower, upper, congressional: cd, point: None, ward, ward_near_line: false, sent_to_census: false },
                chamber,
                tags,
                since,
            };
            let out = govbot::query::audit::run(&req, chrono::Utc::now().date_naive())?;
            println!("{}", serde_json::to_string_pretty(&out)?);
            Ok(())
        }
        Some(Command::Reps { state, lower, upper, cd, address_stdin, yes_send_to_census, point, point_stdin, wards, govbot_dir, base_url }) => {
            let data_dir = get_govbot_dir(govbot_dir)?
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("govbot_data"));
            // The point the ward is looked up from: given, or the geocoder's (never printed for an address).
            let mut ward_point = None;
            let (state, mut location) = if address_stdin {
                if !yes_send_to_census {
                    anyhow::bail!("--address-stdin sends the address to the U.S. Census Bureau's geocoder. Add --yes-send-to-census to agree, or give district numbers instead (--lower, --upper, --cd).");
                }
                let opts = govbot::locate::Options { vintage: "auto".into(), manual: vec![], fixture: None, dry_run: true, base_url };
                let home = govbot::locate::resolve(&opts, chrono::Utc::now()).map_err(|e| anyhow::anyhow!("{}", e.message))?;
                if let Some(s) = &state {
                    if s.to_lowercase() != home.state {
                        anyhow::bail!("that address is in {}, not {}", home.state.to_uppercase(), s.to_uppercase());
                    }
                }
                ward_point = home.point;
                let loc = govbot::reps::location_from_home(&home);
                (home.state.clone(), loc)
            } else {
                let state = state.ok_or_else(|| anyhow::anyhow!("give --state, or --address-stdin"))?.to_lowercase();
                let mut loc = govbot::reps::Location { method: "districts", lower, upper, congressional: cd, point: None, ward: None, ward_near_line: false, sent_to_census: false };
                let point = if point_stdin {
                    let mut line = String::new();
                    std::io::stdin().read_line(&mut line)?;
                    Some(line.trim().to_string())
                } else {
                    point
                };
                if let Some(p) = &point {
                    let (lat, lon) = p.split_once(',').ok_or_else(|| anyhow::anyhow!("--point is \"lat,lon\", for example 41.8836,-87.6324"))?;
                    let (lat, lon): (f64, f64) = (lat.trim().parse()?, lon.trim().parse()?);
                    if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 || lon.abs() > 180.0 {
                        anyhow::bail!("--point is out of range: latitude is -90..90, longitude -180..180");
                    }
                    if loc.lower.is_none() && loc.upper.is_none() && loc.congressional.is_none() {
                        anyhow::bail!("--point finds the ward only; give the district numbers too (--lower, --upper, --cd). Turning a point into districts needs boundary files that are not built yet.");
                    }
                    ward_point = Some(govbot::reps::Point { lat, lon });
                    loc.method = "point";
                    loc.point = ward_point;
                }
                (state, loc)
            };
            // Only Illinois has wards we know of. A missing ward map is said, not skipped.
            let mut ward_note = None;
            if let (true, Some(p)) = (state == "il", ward_point) {
                let file = wards.map(PathBuf::from).unwrap_or_else(|| data_dir.join("wards").join("chicago.geojson"));
                match std::fs::read_to_string(&file) {
                    Ok(text) => {
                        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
                        if let Some(hit) = govbot::ward::ward_hit(&json, p) {
                            location.ward = Some(hit.ward);
                            location.ward_near_line = hit.near_line;
                        }
                    }
                    Err(_) => ward_note = Some(format!("The Chicago ward map is not on this computer ({}), so no ward was looked up.", file.display())),
                }
            }
            let mut reps = govbot::reps::lookup(&data_dir, &state, location)?;
            reps.notes.extend(ward_note);
            println!("{}", serde_json::to_string_pretty(&reps)?);
            Ok(())
        }
        Some(Command::Update { nightly, check }) => {
            run_update_command(nightly, check).await
        }
        Some(cmd @ Command::Summarize { .. }) => run_summarize_command(cmd),
        Some(cmd @ Command::Tag { .. }) => {
            run_tag_command(cmd).await
        }
        Some(Command::Locate { vintage, manual, fixture, dry_run, base_url }) => {
            let opts = govbot::locate::Options { vintage, manual, fixture, dry_run, base_url };
            // The lookup is blocking network I/O; keep it off the async runtime's threads.
            let code = tokio::task::spawn_blocking(move || govbot::locate::run(&opts)).await?;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        Some(cmd @ Command::Build { .. }) => {
            run_build_command(cmd).await
        }
        None => {
            let cwd = std::env::current_dir()?;
            let config_path = cwd.join("govbot.yml");
            if !config_path.exists() {
                // Generate govbot.yml: interactive wizard or defaults
                if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                    govbot::wizard::run_wizard()?;
                } else {
                    govbot::wizard::write_default_files(&cwd)?;
                }
                // Exit after generating config; user runs `govbot` again
                // to start the pipeline (matches the wizard's own message).
                return Ok(());
            }
            govbot::pipeline::run_pipeline(&config_path)
        }
    }
}

#[cfg(test)]
mod natural_order_tests {
    use super::natural_cmp;

    #[test]
    fn numbers_in_names_compare_as_numbers() {
        let mut names = vec!["HB10", "100th", "2025", "HB2", "99th", "HB1", "HB01", "104th", "38th", "hb3"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            ["38th", "99th", "100th", "104th", "2025", "HB01", "HB1", "HB2", "HB10", "hb3"]
        );
    }
}
