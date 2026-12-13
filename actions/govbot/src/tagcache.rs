//! What `govbot tag` remembers between runs, so a rerun does work only for what changed.
//!
//! - [`VectorCache`]: embedding vectors in one append-only file, keyed by sha256 of the exact
//!   text the model saw. The file name carries the model id, so another model never reads
//!   these vectors. Bills and issues share it (an issue's text hashes the same way).
//! - [`Scored`]: for one topic in one session, which bills were scored under which definition
//!   and with which text. A bill is skipped only when the definition, the model and the
//!   bill's text all match; non-matches count, which is most bills.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 4] = b"GBV1";

/// Bump when the way a text becomes a vector changes (pooling, truncation, normalising): every
/// cached vector is then made again. A different model or tokenizer file changes `model_id` anyway.
pub const EMBED_VERSION: u32 = 1;

/// Bump when scoring changes (`calculate_composite_score`, the keyword rules, thresholds' use,
/// what a bill's text is): every stored score is then made again, because `scored_under` is only
/// trusted for the same key (see [`scoring_key`]). Edits to a topic's definition need no bump.
pub const SCORER_VERSION: u32 = 1;

/// What stored scores are keyed on: the model and tokenizer (by content, see [`model_id`]) and
/// the scorer version. `model_id` is `None` in keyword mode.
pub fn scoring_key(model_id: Option<&str>, scorer_version: u32) -> String {
    match model_id {
        Some(id) => format!("{id}/scorer{scorer_version}"),
        None => format!("keyword-fallback/scorer{scorer_version}"),
    }
}

/// Which model made the vectors: a hash of the model file's size and first megabyte, the
/// tokenizer file, and the token limit. Cheap (no 87 MB hash) and changes with any of them.
pub fn model_id(model_path: &Path, tokenizer_path: &Path) -> String {
    let mut h = Sha256::new();
    if let Ok(meta) = std::fs::metadata(model_path) {
        h.update(meta.len().to_le_bytes());
    }
    if let Ok(mut f) = std::fs::File::open(model_path) {
        use std::io::Read;
        let mut head = vec![0u8; 1 << 20];
        let n = f.read(&mut head).unwrap_or(0);
        h.update(&head[..n]);
    }
    if let Ok(bytes) = std::fs::read(tokenizer_path) {
        h.update(&bytes);
    }
    h.update((crate::embeddings::MAX_TOKENS as u64).to_le_bytes());
    h.update(EMBED_VERSION.to_le_bytes());
    format!("{:x}", h.finalize())[..12].to_string()
}

/// 16 hex digits of the text's sha256: enough to tell a bill's text changed.
pub fn short_hash(text: &str) -> String {
    crate::embeddings::hash_text(text)[..16].to_string()
}

fn key_of(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// Vectors by text hash. Reads the whole file on open; `put` buffers; `flush` appends.
pub struct VectorCache {
    path: PathBuf,
    dim: usize,
    map: HashMap<[u8; 32], Vec<f32>>,
    pending: Vec<[u8; 32]>,
    pub hits: usize,
    pub misses: usize,
}

impl VectorCache {
    /// `<dir>/vectors-<model_id>.bin`. A missing file is an empty cache; a file that does not
    /// parse is set aside (renamed `.bad`) and the cache starts empty: it holds nothing that
    /// can't be computed again.
    pub fn open(dir: &Path, model_id: &str) -> Result<VectorCache> {
        let path = dir.join(format!("vectors-{model_id}.bin"));
        let mut cache = VectorCache { path, dim: 0, map: HashMap::new(), pending: Vec::new(), hits: 0, misses: 0 };
        let bytes = match std::fs::read(&cache.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(cache),
            Err(e) => return Err(e).with_context(|| format!("reading {}", cache.path.display())),
        };
        if !cache.parse(&bytes) {
            let _ = std::fs::rename(&cache.path, cache.path.with_extension("bad"));
            cache.map.clear();
            cache.dim = 0;
        }
        Ok(cache)
    }

    /// Records are 32 key bytes then `dim` f32s. A torn last record (a crash mid-append) is
    /// dropped; anything else wrong returns false.
    fn parse(&mut self, b: &[u8]) -> bool {
        if b.len() < 8 || &b[..4] != MAGIC {
            return false;
        }
        let dim = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
        if dim == 0 || dim > 8192 {
            return false;
        }
        let rec = 32 + dim * 4;
        for chunk in b[8..].chunks_exact(rec) {
            let key: [u8; 32] = chunk[..32].try_into().unwrap();
            let v = chunk[32..].chunks_exact(4).map(|x| f32::from_le_bytes(x.try_into().unwrap())).collect();
            self.map.insert(key, v);
        }
        self.dim = dim;
        true
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn get(&mut self, text: &str) -> Option<Vec<f32>> {
        match self.map.get(&key_of(text)) {
            Some(v) => {
                self.hits += 1;
                Some(v.clone())
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    pub fn put(&mut self, text: &str, vector: &[f32]) {
        if self.dim == 0 {
            self.dim = vector.len();
        }
        if vector.len() != self.dim {
            return;
        }
        let key = key_of(text);
        if self.map.insert(key, vector.to_vec()).is_none() {
            self.pending.push(key);
        }
    }

    /// Appends what `put` buffered. Cheap to call often.
    pub fn flush(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let fresh = !self.path.exists();
        let mut out = Vec::new();
        if fresh {
            out.extend_from_slice(MAGIC);
            out.extend_from_slice(&(self.dim as u32).to_le_bytes());
        }
        for key in self.pending.drain(..) {
            out.extend_from_slice(&key);
            for x in &self.map[&key] {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        f.write_all(&out)?;
        Ok(())
    }
}

/// What one topic's tag file says about how its bills were scored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoredUnder {
    /// Hash of the topic definition (`tag_config_hash`) the scores were made with.
    pub config_hash: String,
    pub model: String,
    /// bill id -> `short_hash` of the text scored. Every scored bill, matched or not.
    pub text: BTreeMap<String, String>,
    /// bill id -> final score (3 decimals) for every bill scored, matched or not, so a reader can
    /// see near misses. Empty in keyword mode, which scores only matches.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scores: BTreeMap<String, f32>,
}

impl ScoredUnder {
    pub fn new(config_hash: &str, model: &str) -> Self {
        ScoredUnder { config_hash: config_hash.to_string(), model: model.to_string(), text: BTreeMap::new(), scores: BTreeMap::new() }
    }

    /// Whether these records were made under this definition and model. When not, nothing in
    /// them can be trusted for the current one.
    pub fn is_for(&self, config_hash: &str, model: &str) -> bool {
        self.config_hash == config_hash && self.model == model
    }

    /// True when the bill was scored with exactly this text.
    pub fn has(&self, bill_id: &str, text_hash: &str) -> bool {
        self.text.get(bill_id).is_some_and(|h| h == text_hash)
    }
}

use crate::embeddings::{hash_text, BillTagResult, ScoreBreakdown, TagDefinition, TagFile, TagFileMetadata, TagMatcher};
use std::fs;

pub type TagResult = (String, ScoreBreakdown);

/// Write a tag file so a reader (`govbot audit`, running while tagging goes on) sees either the old
/// file or the new one, never half of one: write beside it, then rename over it.
pub fn write_tag_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// One topic's tag file held in memory while a run goes on.
pub struct TopicTags {
    path: PathBuf,
    file: TagFile,
    dirty: bool,
    /// Why every bill is scored for this topic, when it is (`None`: reusing earlier scores).
    why: Option<&'static str>,
    scored: usize,
}

/// The tag files of one session folder, one per evaluated topic.
pub struct SessionTags {
    topics: std::collections::BTreeMap<String, TopicTags>,
    /// Bills this run did not need to score for any topic.
    skipped: usize,
}

impl SessionTags {
    /// Reads each evaluated topic's tag file. Scores in it are reused only when they were made
    /// with this definition and model (`scored_under`); otherwise the topic starts empty and
    /// every bill is scored for it. A file that does not parse is an error naming it.
    pub fn load(
        tags_dir: &std::path::Path,
        topics: &[&crate::TagDefinition],
        model_name: &str,
        scoring_key: &str,
        overwrite: bool,
    ) -> anyhow::Result<SessionTags> {
        let mut out = std::collections::BTreeMap::new();
        let now = chrono::Utc::now().to_rfc3339();
        for def in topics {
            let path = tags_dir.join(format!("{}.tag.json", def.name));
            let config_hash = hash_text(&serde_json::to_string(def)?);
            let existing: Option<TagFile> = match std::fs::read_to_string(&path) {
                Ok(contents) => Some(serde_json::from_str(&contents).map_err(|e| {
                    anyhow::anyhow!(
                        "Tag file {} is not valid: {}. Fix or delete it, then run `govbot tag` again.",
                        path.display(),
                        e
                    )
                })?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(anyhow::anyhow!("Could not read tag file {}: {}", path.display(), e)),
            };
            let reusable = !overwrite
                && existing
                    .as_ref()
                    .is_some_and(|f| f.scored_under.as_ref().is_some_and(|s| s.is_for(&config_hash, scoring_key)));
            let (mut file, why, dirty) = match existing {
                Some(file) if reusable => (file, None, false),
                existing => {
                    let why = if overwrite {
                        "rebuilding (--overwrite)"
                    } else if existing.is_none() {
                        "new"
                    } else {
                        "scored with an older definition or model"
                    };
                    let mut file = existing.unwrap_or_else(|| TagFile {
                        metadata: TagFileMetadata {
                            last_run: now.clone(),
                            model: model_name.to_string(),
                            tag_config_hash: config_hash.clone(),
                        },
                        tag_config: (*def).clone(),
                        text_cache: HashMap::new(),
                        bills: HashMap::new(),
                        scored_bills: None,
                        scored_under: None,
                    });
                    file.bills.clear();
                    file.text_cache.clear();
                    file.scored_bills = Some(Default::default());
                    file.scored_under = Some(ScoredUnder::new(&config_hash, scoring_key));
                    (file, Some(why), true)
                }
            };
            file.tag_config = (*def).clone();
            file.metadata.tag_config_hash = config_hash;
            file.metadata.model = model_name.to_string();
            out.insert(def.name.clone(), TopicTags { path, file, dirty, why, scored: 0 });
        }
        Ok(SessionTags { topics: out, skipped: 0 })
    }

    /// `il/104th` from `.../state:il/sessions/104th/tags`.
    fn place(tags_dir: &Path) -> String {
        let session = tags_dir.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or("?");
        let state = tags_dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(|n| n.trim_start_matches("state:").trim_start_matches("state_"))
            .unwrap_or("?");
        format!("{state}/{session}")
    }

    /// Lines saying, per topic, whether it is scored from scratch or already scored.
    pub fn describe(&self, tags_dir: &Path) -> Vec<String> {
        let session = Self::place(tags_dir);
        self.topics
            .iter()
            .map(|(name, t)| match t.why {
                Some(why) => format!("{name} ({session}): {why}; scoring every bill (vectors are reused when cached)."),
                None => {
                    let n = t.file.scored_under.as_ref().map_or(0, |s| s.text.len());
                    format!("{name} ({session}): already scored ({n} bills); only new or changed bills are scored.")
                }
            })
            .collect()
    }

    /// The topics this bill (with this text) has not been scored for.
    pub fn needing_score(&self, bill_id: &str, short_hash: &str) -> std::collections::HashSet<String> {
        self.topics
            .iter()
            .filter(|(_, t)| !t.file.scored_under.as_ref().is_some_and(|s| s.has(bill_id, short_hash)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Stores the results for the topics in `needed`: a bill that no longer matches loses its
    /// old match, and every scored bill is recorded, matched or not.
    pub fn record(
        &mut self,
        bill_id: &str,
        short_hash: &str,
        text_hash: &str,
        text: &str,
        needed: &std::collections::HashSet<String>,
        results: Vec<TagResult>,
        scores: &HashMap<String, f64>,
    ) {
        let mut results: HashMap<String, crate::ScoreBreakdown> = results.into_iter().collect();
        for name in needed {
            let Some(t) = self.topics.get_mut(name) else { continue };
            t.file.bills.remove(bill_id);
            if let Some(score) = results.remove(name) {
                t.file.text_cache.entry(text_hash.to_string()).or_insert_with(|| text.to_string());
                t.file.bills.insert(bill_id.to_string(), BillTagResult { text_hash: text_hash.to_string(), score });
            }
            if let Some(under) = t.file.scored_under.as_mut() {
                under.text.insert(bill_id.to_string(), short_hash.to_string());
                match scores.get(name) {
                    Some(x) => under.scores.insert(bill_id.to_string(), (*x as f32 * 1000.0).round() / 1000.0),
                    None => under.scores.remove(bill_id),
                };
            }
            t.file.scored_bills.get_or_insert_with(Default::default).insert(bill_id.to_string());
            t.file.metadata.last_run = chrono::Utc::now().to_rfc3339();
            t.scored += 1;
            t.dirty = true;
        }
    }

    pub fn matches_of(&self, bill_id: &str) -> Vec<String> {
        self.topics
            .iter()
            .filter(|(_, t)| t.file.bills.contains_key(bill_id))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Per topic: what was skipped and what was scored this run.
    pub fn summary(&self, tags_dir: &std::path::Path) -> Vec<String> {
        let place = Self::place(tags_dir);
        self.topics
            .iter()
            .map(|(name, t)| {
                let total = t.file.scored_under.as_ref().map_or(0, |s| s.text.len());
                let kept = total.saturating_sub(t.scored);
                match t.why {
                    Some(why) => format!("{name} ({place}): {why}, scored {} bills.", t.scored),
                    None => format!("{name} ({place}): already scored {kept} bills, scored {} new or changed.", t.scored),
                }
            })
            .collect()
    }
}

/// Scores one bill for the topics that need it and returns every topic it matches, from this
/// run or an earlier one. The bool says whether anything was scored. The bill's text is embedded
/// at most once however many topics are scored, and not at all when its vector is cached.
pub fn score_bill(
    session: &mut SessionTags,
    matcher: Option<&TagMatcher>,
    defs: &[TagDefinition],
    json: &serde_json::Value,
    bill_id: &str,
    bill_text: &str,
) -> (Vec<String>, bool) {
    let short = short_hash(bill_text);
    let needed = session.needing_score(bill_id, &short);
    if needed.is_empty() {
        session.skipped += 1;
        return (session.matches_of(bill_id), false);
    }
    let by_keywords = || -> Vec<TagResult> {
        crate::embeddings::match_tags_keywords(defs, json).into_iter().filter(|(t, _)| needed.contains(t)).collect()
    };
    // Every needed topic's score, then the ones at or over their threshold are the matches.
    let all: Vec<TagResult> = match matcher {
        Some(m) => match m.score_json_value_for(json, Some(&needed)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("Error running embedding matcher for bill {bill_id}: {e}");
                eprintln!("Falling back to keyword-based matching for this entry.");
                by_keywords()
            }
        },
        None => by_keywords(),
    };
    let scores: HashMap<String, f64> = all.iter().map(|(n, b)| (n.clone(), b.final_score)).collect();
    let results: Vec<TagResult> = all
        .into_iter()
        .filter(|(n, b)| defs.iter().find(|d| d.name == *n).is_some_and(|d| b.final_score >= d.threshold as f64))
        .collect();
    session.record(bill_id, &short, &hash_text(bill_text), bill_text, &needed, results, &scores);
    (session.matches_of(bill_id), true)
}

/// Writes every changed tag file, and the bill vectors made so far.
pub fn flush_tag_state(
    sessions: &mut std::collections::BTreeMap<PathBuf, SessionTags>,
    matcher: Option<&TagMatcher>,
) -> anyhow::Result<()> {
    for (tags_dir, session) in sessions.iter_mut() {
        for topic in session.topics.values_mut() {
            if topic.dirty {
                fs::create_dir_all(tags_dir)?;
                write_tag_file(&topic.path, &serde_json::to_string_pretty(&topic.file)?)?;
                topic.dirty = false;
            }
        }
    }
    if let Some(matcher) = matcher {
        matcher.flush_cache()?;
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn vectors_survive_a_reopen_and_a_torn_tail() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = VectorCache::open(dir.path(), "m1").unwrap();
        c.put("a bill", &[0.5, 0.25, 1.0]);
        c.put("another", &[1.0, 2.0, 3.0]);
        c.flush().unwrap();
        c.put("third", &[4.0, 5.0, 6.0]);
        c.flush().unwrap();
        let mut again = VectorCache::open(dir.path(), "m1").unwrap();
        assert_eq!(again.len(), 3);
        assert_eq!(again.get("a bill").unwrap(), vec![0.5, 0.25, 1.0]);
        assert!(again.get("unknown").is_none());
        assert_eq!((again.hits, again.misses), (1, 1));
        // A crash mid-append leaves half a record: the whole ones still load.
        let path = dir.path().join("vectors-m1.bin");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(&[7u8; 20]);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(VectorCache::open(dir.path(), "m1").unwrap().len(), 3);
        // Another model id is a different file.
        assert_eq!(VectorCache::open(dir.path(), "m2").unwrap().len(), 0);
    }

    #[test]
    fn a_garbage_file_is_set_aside_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("vectors-m1.bin"), b"nonsense").unwrap();
        let c = VectorCache::open(dir.path(), "m1").unwrap();
        assert_eq!(c.len(), 0);
        assert!(dir.path().join("vectors-m1.bad").exists());
    }

    #[test]
    fn scored_under_needs_the_same_definition_model_and_text() {
        let mut s = ScoredUnder::new("cfg", "model");
        s.text.insert("HB1".into(), short_hash("text"));
        assert!(s.is_for("cfg", "model"));
        assert!(!s.is_for("cfg2", "model"));
        assert!(!s.is_for("cfg", "other"));
        assert!(s.has("HB1", &short_hash("text")));
        assert!(!s.has("HB1", &short_hash("changed")));
        assert!(!s.has("HB2", &short_hash("text")));
    }

    // The tests below run the real model (skipped when `$GOVBOT_DIR` or ./govbot_data has none)
    // and count what it is asked to embed.

    fn model_dir() -> Option<PathBuf> {
        let dir = std::env::var("GOVBOT_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("govbot_data"));
        if dir.join("model.onnx").exists() && dir.join("tokenizer.json").exists() {
            Some(dir)
        } else {
            eprintln!("skipping: no model files in {}", dir.display());
            None
        }
    }

    fn bill(id: &str, title: &str) -> serde_json::Value {
        serde_json::json!({ "id": id, "bill": { "title": title } })
    }

    /// One `govbot tag` pass over `bills` as a fresh process would do it: topics from `yaml`,
    /// everything else remembered only in the files under `work`. Returns (texts embedded,
    /// bills scored per topic).
    fn pass(models: &Path, work: &Path, yaml: &str, bills: &[(&str, &str)]) -> (usize, BTreeMap<String, usize>) {
        pass_with(models, work, yaml, bills, SCORER_VERSION)
    }

    fn pass_with(models: &Path, work: &Path, yaml: &str, bills: &[(&str, &str)], scorer_version: u32) -> (usize, BTreeMap<String, usize>) {
        let tags_yaml = work.join("govbot.yml");
        std::fs::write(&tags_yaml, yaml).unwrap();
        let (model, tokenizer) = (models.join("model.onnx"), models.join("tokenizer.json"));
        let id = model_id(&model, &tokenizer);
        let cache_dir = work.join("index").join("repo").join("bills");
        let issue_cache = VectorCache::open(&work.join("index").join("_issues"), &id).unwrap();
        let matcher = TagMatcher::from_files_cached(&model, &tokenizer, &tags_yaml, Some(issue_cache)).unwrap();
        matcher.set_cache(Some(VectorCache::open(&cache_dir, &id).unwrap())).unwrap();
        let defs = crate::embeddings::load_tags_config(&tags_yaml).unwrap();
        let refs: Vec<&TagDefinition> = defs.iter().collect();
        let tags_dir = work.join("tags");
        let mut session = SessionTags::load(&tags_dir, &refs, &model.to_string_lossy(), &scoring_key(Some(&id), scorer_version), false).unwrap();
        for (bill_id, title) in bills {
            let json = bill(bill_id, title);
            let text = crate::selectors::ocd_files_select_default(&json);
            score_bill(&mut session, Some(&matcher), &defs, &json, bill_id, &text);
        }
        let scored = session.topics.iter().map(|(n, t)| (n.clone(), t.scored)).collect();
        flush_tag_state(&mut BTreeMap::from([(tags_dir, session)]), Some(&matcher)).unwrap();
        (matcher.cache_stats().1, scored)
    }

    const TWO: &str = "tags:\n  housing:\n    description: Rent, tenants, evictions and housing.\n  schools:\n    description: Public schools, teachers and students.\n";
    const BILLS: [(&str, &str); 3] =
        [("HB1", "Limits rent increases"), ("HB2", "Funds school lunches"), ("HB3", "Names a state bird")];

    #[test]
    fn the_same_topics_again_run_no_model_at_all() {
        let Some(models) = model_dir() else { return };
        let work = tempfile::tempdir().unwrap();
        let (first, scored) = pass(&models, work.path(), TWO, &BILLS);
        assert_eq!(first, 2 + 3, "two topics and three bills embedded once");
        assert_eq!(scored["housing"], 3);
        // Every scored bill has its score on file, matched or not (readers want the near misses).
        let file: TagFile = serde_json::from_str(&std::fs::read_to_string(work.path().join("tags/schools.tag.json")).unwrap()).unwrap();
        let under = file.scored_under.unwrap();
        assert_eq!(under.scores.len(), 3);
        assert_eq!(under.text.len(), 3);
        assert!(under.scores.values().all(|s| (0.0..=1.0).contains(s)));
        let (again, scored) = pass(&models, work.path(), TWO, &BILLS);
        assert_eq!(again, 0, "nothing to embed");
        assert_eq!(scored.values().sum::<usize>(), 0, "nothing to score: non-matches are remembered too");
    }

    #[test]
    fn a_new_scorer_version_scores_everything_again_from_cached_vectors() {
        let Some(models) = model_dir() else { return };
        let work = tempfile::tempdir().unwrap();
        pass_with(&models, work.path(), TWO, &BILLS, 1);
        let (embedded, scored) = pass_with(&models, work.path(), TWO, &BILLS, 2);
        assert_eq!(embedded, 0, "vectors are still good");
        assert_eq!((scored["housing"], scored["schools"]), (3, 3), "every score is made again");
        let (_, again) = pass_with(&models, work.path(), TWO, &BILLS, 2);
        assert_eq!(again.values().sum::<usize>(), 0);
    }

    #[test]
    fn another_model_or_version_is_another_key_and_another_vector_file() {
        let dir = tempfile::tempdir().unwrap();
        let (m, t) = (dir.path().join("m.onnx"), dir.path().join("t.json"));
        std::fs::write(&m, b"model one").unwrap();
        std::fs::write(&t, b"tokens").unwrap();
        let one = model_id(&m, &t);
        std::fs::write(&m, b"model two").unwrap();
        let two = model_id(&m, &t);
        assert_ne!(one, two, "a changed model file is a different model, whatever its path");
        std::fs::write(&t, b"other tokens").unwrap();
        assert_ne!(two, model_id(&m, &t), "so is a changed tokenizer");
        assert_ne!(scoring_key(Some(&one), 1), scoring_key(Some(&two), 1));
        assert_ne!(scoring_key(Some(&one), 1), scoring_key(Some(&one), 2));
        assert_ne!(scoring_key(None, 1), scoring_key(Some(&one), 1));
        let under = ScoredUnder::new("cfg", &scoring_key(Some(&one), 1));
        assert!(!under.is_for("cfg", &scoring_key(Some(&one), 2)));
        assert!(!under.is_for("cfg", &scoring_key(Some(&two), 1)));
    }

    #[test]
    fn a_new_topic_embeds_no_bill_and_scores_only_itself() {
        let Some(models) = model_dir() else { return };
        let work = tempfile::tempdir().unwrap();
        pass(&models, work.path(), TWO, &BILLS);
        let three = format!("{TWO}  birds:\n    description: Birds and wildlife.\n");
        let (embedded, scored) = pass(&models, work.path(), &three, &BILLS);
        assert_eq!(embedded, 1, "only the new topic's own text; every bill vector came from the cache");
        assert_eq!(scored["birds"], 3);
        assert_eq!(scored["housing"] + scored["schools"], 0);
    }

    #[test]
    fn one_changed_bill_embeds_one_text_and_is_scored_for_every_topic() {
        let Some(models) = model_dir() else { return };
        let work = tempfile::tempdir().unwrap();
        pass(&models, work.path(), TWO, &BILLS);
        let mut changed = BILLS;
        changed[2] = ("HB3", "Names a state bird and funds bird habitat");
        let (embedded, scored) = pass(&models, work.path(), TWO, &changed);
        assert_eq!(embedded, 1);
        assert_eq!((scored["housing"], scored["schools"]), (1, 1));
    }

    #[test]
    fn a_changed_definition_scores_only_that_topic_and_embeds_no_bill() {
        let Some(models) = model_dir() else { return };
        let work = tempfile::tempdir().unwrap();
        pass(&models, work.path(), TWO, &BILLS);
        let edited = TWO.replace("Rent, tenants, evictions and housing.", "Rent, tenants, landlords, evictions and housing.");
        let (embedded, scored) = pass(&models, work.path(), &edited, &BILLS);
        assert_eq!(embedded, 1, "the edited topic's text; bills came from the cache");
        assert_eq!(scored["housing"], 3);
        assert_eq!(scored["schools"], 0);
    }
}
