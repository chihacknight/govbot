use ort::inputs;
use ort::session::Session;
use ort::value::Value;
use std::collections::HashMap;
use std::path::Path;
use tokenizers::{Tokenizer, TruncationParams};

use ndarray::Array1;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::selectors::{exclude_text, keyword_text, ocd_files_select_default};

/// Breakdown of scoring components for a tag match
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub final_score: f64,
    pub base_embedding: Option<f64>,
    pub example_similarity: Option<f64>,
    /// Keywords from include_keywords that matched in the text
    #[serde(default)]
    pub keyword_match: Vec<String>,
    pub negative_penalty: f64,
}

/// Tag file structure with metadata, text cache, and bill results
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagFile {
    pub metadata: TagFileMetadata,
    pub tag_config: TagDefinition,
    #[serde(default)]
    pub text_cache: HashMap<String, String>,
    /// Only the bills that matched (score at or above the threshold).
    pub bills: HashMap<String, BillTagResult>,
    /// Every bill id `govbot tag` has scored for this topic in this session, matched
    /// or not. `bills` alone cannot tell "scored, no match" from "never scored",
    /// and a run usually covers only part of a session (`govbot logs --limit`).
    ///
    /// A list rather than a count so re-running over the same bills is idempotent.
    /// `None` in files written before this field existed: coverage is unknown, which
    /// readers must not treat as either complete or unscored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scored_bills: Option<std::collections::BTreeSet<String>>,
    /// Which definition and text each bill was scored with (see `tagcache`), so a rerun skips
    /// what is unchanged. `None` in older files: they are scored again once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scored_under: Option<crate::tagcache::ScoredUnder>,
}

/// Metadata about the tag file
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagFileMetadata {
    pub last_run: String,
    pub model: String,
    pub tag_config_hash: String,
}

/// Result for a single bill
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BillTagResult {
    pub text_hash: String,
    pub score: ScoreBreakdown,
}

/// Hash text for deduplication
pub fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Tag definition provided by the creator
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct TagDefinition {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default)]
    pub include_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    #[serde(default)]
    pub negative_examples: Vec<String>,
    /// Minimum similarity score (0.0 - 1.0). Default to 0.5 if not provided.
    #[serde(default = "default_threshold")]
    pub threshold: f32,
}

fn default_threshold() -> f32 {
    0.5
}

#[derive(Debug, Deserialize)]
pub struct RawTag {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default)]
    pub include_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    #[serde(default)]
    pub negative_examples: Vec<String>,
    #[serde(default = "default_threshold")]
    pub threshold: f32,
}

#[derive(Debug, Deserialize)]
pub struct RawTagConfig {
    pub tags: std::collections::HashMap<String, RawTag>,
}

pub fn load_tags_config<P: AsRef<Path>>(path: P) -> anyhow::Result<Vec<TagDefinition>> {
    let contents = std::fs::read_to_string(path)?;
    let raw: RawTagConfig = serde_yaml::from_str(&contents)
        .map_err(|e| anyhow::anyhow!("Failed to parse govbot.yml: {}", e))?;

    let mut tags = Vec::new();
    for (name, raw_tag) in raw.tags {
        tags.push(TagDefinition {
            name,
            description: raw_tag.description,
            examples: raw_tag.examples,
            include_keywords: raw_tag.include_keywords,
            exclude_keywords: raw_tag.exclude_keywords,
            negative_examples: raw_tag.negative_examples,
            threshold: raw_tag.threshold,
        });
    }
    Ok(tags)
}

/// Download a file from a URL to a local path
fn download_file(url: &str, path: &Path) -> anyhow::Result<()> {
    eprintln!("Downloading {}...", url);

    // `reqwest::blocking` builds its own tokio runtime and panics when that runtime
    // is dropped inside an async context, which is where every caller here sits: the
    // commands are `async fn`s run with `block_on` on the big-stack thread in `main`.
    // Doing the download on a plain thread keeps the blocking runtime out of the async one.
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

/// The model's files as published at one fixed Hugging Face commit of Xenova's ONNX export of
/// all-MiniLM-L6-v2 (July 2025), with their SHA-256. Pinned, not `main`: the files are run by ONNX
/// Runtime, so a changed or tampered upload must never load, and a different model would make
/// vectors that don't compare with the ones already built. Update the commit and both hashes
/// together, and bump `vectors::FORMAT` if the model's numbers change.
const MODEL_COMMIT: &str = "751bff37182d3f1213fa05d7196b954e230abad9";
const MODEL_FILES: [(&str, &str, &str); 2] = [
    ("tokenizer.json", "tokenizer.json", "da0e79933b9ed51798a3ae27893d3c5fa4a201126cef75586296df9b4d2c62a0"),
    ("onnx/model.onnx", "model.onnx", "759c3cd2b7fe7e93933ad23c4c9181b7396442a2ed746ec7c1d46192c469c46e"),
];

/// Remembers which model files on disk were checked (`<file> <size> <modified ns>` lines in
/// `model.verified`), so a 90 MB file is hashed once, not on every run, and again only if it changes.
const VERIFIED: &str = "model.verified";

fn stamp(path: &Path) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    let modified = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some(format!("{} {modified}", m.len()))
}

/// Whether the file at `path` is the pinned one: by its stamp in `model.verified`, else by
/// hashing it (and noting the stamp when it matches).
fn is_pinned(model_dir: &Path, local: &str, sha256: &str) -> anyhow::Result<bool> {
    let path = model_dir.join(local);
    let Some(stamp) = stamp(&path) else { return Ok(false) };
    let line = format!("{local} {stamp}");
    let verified = std::fs::read_to_string(model_dir.join(VERIFIED)).unwrap_or_default();
    if verified.lines().any(|l| l == line) {
        return Ok(true);
    }
    if crate::contribute::sha256_file(&path)? != sha256 {
        return Ok(false);
    }
    let mut kept: Vec<&str> = verified.lines().filter(|l| !l.starts_with(&format!("{local} "))).collect();
    kept.push(&line);
    std::fs::write(model_dir.join(VERIFIED), kept.join("\n") + "\n")?;
    Ok(true)
}

/// The model's files in `model_dir` if both are already there and are the pinned ones (hash
/// checked, or noted as checked before); `None` otherwise. Never downloads.
pub fn pinned_model_files_present(model_dir: &Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    for (_, local, sha256) in MODEL_FILES {
        if !is_pinned(model_dir, local, sha256).unwrap_or(false) {
            return None;
        }
    }
    Some((model_dir.join("model.onnx"), model_dir.join("tokenizer.json")))
}

/// The embedding model's files in `model_dir` (`model.onnx`, `tokenizer.json`), downloaded
/// from [`MODEL_COMMIT`] and checked against their SHA-256 before they are kept. Files already
/// there (an older govbot downloaded them from `main` without a check) are checked once too. One
/// that doesn't match, damaged or replaced, is an error saying to delete it, never overwritten
/// or downloaded over unasked: callers then work without the model (`govbot tag` by keywords).
/// Used by `govbot tag` and by `govbot index bills` for bill text vectors; the folder is the
/// data folder.
pub fn ensure_model_files(model_dir: &Path) -> anyhow::Result<(std::path::PathBuf, std::path::PathBuf)> {
    let model_path = model_dir.join("model.onnx");
    let tokenizer_path = model_dir.join("tokenizer.json");
    let mut missing = Vec::new();
    for (remote, local, sha256) in MODEL_FILES {
        let path = model_dir.join(local);
        if is_pinned(model_dir, local, sha256)? {
            continue;
        }
        if path.exists() {
            anyhow::bail!(
                "{} is not the embedding model file govbot expects (its SHA-256 differs); delete it and govbot downloads the right one",
                path.display()
            );
        }
        missing.push((remote, local, sha256));
    }
    if missing.is_empty() {
        return Ok((model_path, tokenizer_path));
    }
    std::fs::create_dir_all(model_dir)?;
    eprintln!("Downloading all-MiniLM-L6-v2 (ONNX) to {}...", model_dir.display());
    for (remote, local, sha256) in missing {
        let path = model_dir.join(local);
        let url = format!("https://huggingface.co/Xenova/all-MiniLM-L6-v2/resolve/{MODEL_COMMIT}/{remote}");
        // Into a temporary name first, so a stopped or wrong download never looks like a model.
        let tmp = model_dir.join(format!("{local}.part"));
        download_file(&url, &tmp).map_err(|e| anyhow::anyhow!("Failed to download {url}: {e}"))?;
        let got = crate::contribute::sha256_file(&tmp)?;
        if got != sha256 {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("{url} is not the expected file (SHA-256 {got}, expected {sha256}); nothing was kept");
        }
        std::fs::rename(&tmp, &path)?;
        is_pinned(model_dir, local, sha256)?; // notes its stamp
    }
    eprintln!("✅ Successfully downloaded embedding files!");
    Ok((model_path, tokenizer_path))
}

/// Token limit all-MiniLM-L6-v2 was trained with; longer inputs are truncated.
pub const MAX_TOKENS: usize = 256;
/// Default number of texts run through the model per call.
pub const DEFAULT_BATCH_SIZE: usize = 32;

/// Lightweight embedding service powered by ONNX Runtime.
///
/// Vectors are truncated to [`MAX_TOKENS`] tokens, mean-pooled over the attention
/// mask (padding excluded) and L2-normalised, so a dot product equals cosine
/// similarity and a batch gives the same vectors as one-at-a-time calls.
pub struct EmbeddingService {
    session: Session,
    tokenizer: Tokenizer,
    /// Vectors already made for the same text; see `embed`. `None`: always run the model.
    cache: Option<crate::tagcache::VectorCache>,
    /// Texts this service sent to the model (cache misses and uncached calls).
    pub model_texts: usize,
}

impl EmbeddingService {
    pub fn new<P: AsRef<Path>>(model_path: P, tokenizer_path: P) -> anyhow::Result<Self> {
        Self::with_threads(model_path, tokenizer_path, None)
    }

    /// Like [`EmbeddingService::new`], with ONNX Runtime held to `threads` threads per model
    /// call (`None`: its default, every core). A small machine indexing in the background
    /// passes 1 or 2.
    pub fn with_threads<P: AsRef<Path>>(model_path: P, tokenizer_path: P, threads: Option<usize>) -> anyhow::Result<Self> {
        let mut tokenizer = Tokenizer::from_file(tokenizer_path.as_ref())
            .map_err(|e| anyhow::anyhow!("Failed to load tokenizer: {}", e))?;
        // We pad by hand per batch, so turn off any padding baked into tokenizer.json.
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("Failed to set truncation: {}", e))?;

        let mut builder = Session::builder()?;
        if let Some(n) = threads {
            builder = builder.with_intra_threads(n)?;
        }
        let session = builder.commit_from_file(model_path)?;

        Ok(Self { session, tokenizer, cache: None, model_texts: 0 })
    }

    /// Embed one text (a batch of one); see [`EmbeddingService::embed_batch`].
    /// Uses the vector cache when one is set: the same text never runs the model twice.
    pub fn embed(&mut self, text: &str) -> anyhow::Result<Array1<f32>> {
        if let Some(v) = self.cache.as_mut().and_then(|c| c.get(text)) {
            return Ok(Array1::from(v));
        }
        let mut out = self.embed_batch(&[text])?;
        let v = out.remove(0);
        if let Some(c) = self.cache.as_mut() {
            c.put(text, &v);
        }
        Ok(Array1::from(v))
    }

    /// Swaps the vector cache, flushing the old one first. Returns the old one.
    pub fn set_cache(&mut self, cache: Option<crate::tagcache::VectorCache>) -> anyhow::Result<Option<crate::tagcache::VectorCache>> {
        if let Some(old) = self.cache.as_mut() {
            old.flush()?;
        }
        Ok(std::mem::replace(&mut self.cache, cache))
    }

    pub fn flush_cache(&mut self) -> anyhow::Result<()> {
        match self.cache.as_mut() {
            Some(c) => c.flush(),
            None => Ok(()),
        }
    }

    /// (vectors reused, texts embedded) since this service started.
    pub fn cache_stats(&self) -> (usize, usize) {
        (self.cache.as_ref().map_or(0, |c| c.hits), self.model_texts)
    }

    /// Embed many texts, [`DEFAULT_BATCH_SIZE`] per model call, padding within a batch.
    /// Returns one L2-normalised vector per input, in input order.
    pub fn embed_batch(&mut self, texts: &[&str]) -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(self.embed_batch_counting(texts)?.0)
    }

    /// [`EmbeddingService::embed_batch`], also returning the positions of the texts that were
    /// longer than [`MAX_TOKENS`] and so were cut: their vectors describe only their start.
    pub fn embed_batch_counting(&mut self, texts: &[&str]) -> anyhow::Result<(Vec<Vec<f32>>, Vec<usize>)> {
        let mut out = Vec::with_capacity(texts.len());
        self.model_texts += texts.len();
        let mut cut = Vec::new();
        for (n, chunk) in texts.chunks(DEFAULT_BATCH_SIZE).enumerate() {
            let base = n * DEFAULT_BATCH_SIZE;
            for i in self.embed_chunk(chunk, &mut out)? {
                cut.push(base + i);
            }
        }
        Ok((out, cut))
    }

    /// Embeds `texts` onto `out`; returns the positions (in `texts`) that were cut to fit.
    fn embed_chunk(&mut self, texts: &[&str], out: &mut Vec<Vec<f32>>) -> anyhow::Result<Vec<usize>> {
        let encodings = self
            .tokenizer
            .encode_batch(texts.to_vec(), true)
            .map_err(|e| anyhow::anyhow!("Tokenizer encode failed: {}", e))?;
        let cut: Vec<usize> = encodings.iter().enumerate().filter(|(_, e)| !e.get_overflowing().is_empty()).map(|(i, _)| i).collect();
        let batch = encodings.len();
        let max_len = encodings
            .iter()
            .map(|e| e.get_ids().len())
            .max()
            .unwrap_or(0);
        if batch == 0 || max_len == 0 {
            return Ok(cut);
        }

        // Right-pad with zeros (id 0 = [PAD], mask 0, type 0).
        let mut input_ids = vec![0_i64; batch * max_len];
        let mut attention = vec![0_i64; batch * max_len];
        let mut token_types = vec![0_i64; batch * max_len];
        for (r, enc) in encodings.iter().enumerate() {
            let base = r * max_len;
            for (c, ((&id, &m), &t)) in enc
                .get_ids()
                .iter()
                .zip(enc.get_attention_mask())
                .zip(enc.get_type_ids())
                .enumerate()
            {
                input_ids[base + c] = id as i64;
                attention[base + c] = m as i64;
                token_types[base + c] = t as i64;
            }
        }
        let shape = vec![batch as i64, max_len as i64];
        let mask_for_pool = attention.clone();

        let outputs = self.session.run(inputs![
            "input_ids" => Value::from_array((shape.clone(), input_ids))?,
            "attention_mask" => Value::from_array((shape.clone(), attention))?,
            "token_type_ids" => Value::from_array((shape, token_types))?,
        ])?;

        // last_hidden_state: [batch, seq_len, hidden_dim]
        let hidden = outputs["last_hidden_state"].try_extract_array::<f32>()?;
        let hs = hidden.shape();
        if hs.len() != 3 || hs[0] != batch || hs[1] != max_len {
            return Err(anyhow::anyhow!("Unexpected embedding shape {:?}", hs));
        }
        let hidden_dim = hs[2];

        for r in 0..batch {
            let mut pooled = vec![0f32; hidden_dim];
            for i in 0..max_len {
                if mask_for_pool[r * max_len + i] == 0 {
                    continue;
                }
                for (h, p) in pooled.iter_mut().enumerate() {
                    *p += hidden[[r, i, h]];
                }
            }
            let norm = pooled.iter().map(|v| v * v).sum::<f32>().sqrt();
            // Masked sum then L2-normalise (the mean's divisor cancels in the norm).
            let scale = if norm > 1e-12 { 1.0 / norm } else { 0.0 };
            for p in pooled.iter_mut() {
                *p *= scale;
            }
            out.push(pooled);
        }
        Ok(cut)
    }

    pub fn cosine_similarity(&self, a: &Array1<f32>, b: &Array1<f32>) -> f32 {
        let dot = a.dot(b);
        let norm_a = a.dot(a).sqrt();
        let norm_b = b.dot(b).sqrt();
        dot / (norm_a * norm_b).max(1e-9)
    }
}

/// Return all keywords from the list that appear in the text (case-insensitive).
///
/// - A phrase (has a space) matches as written, starting at a word start.
/// - A single word matches whole, with an optional plural ending: `tenant` finds "tenants",
///   `bus` finds "buses", `lgbtq` finds "lgbtq+".
/// - A word ending in `*` is a prefix: `immigra*` finds "immigration" and "immigrants".
pub(crate) fn find_matching_keywords(text: &str, keywords: &[String]) -> Vec<String> {
    let text_lower = text.to_lowercase();
    let mut matches = Vec::new();

    for keyword in keywords {
        let keyword_lower = keyword.to_lowercase();
        let is_match = if keyword_lower.contains(' ') {
            // A phrase starts at a word start ("tribute to" is not in "contribute to").
            let starts_word = keyword_lower.chars().next().is_some_and(|c| c.is_alphanumeric());
            if starts_word {
                Regex::new(&format!(r"\b{}", regex::escape(&keyword_lower))).map(|re| re.is_match(&text_lower)).unwrap_or_else(|_| text_lower.contains(&keyword_lower))
            } else {
                text_lower.contains(&keyword_lower)
            }
        } else if let Some(stem) = keyword_lower.strip_suffix('*') {
            Regex::new(&format!(r"\b{}", regex::escape(stem)))
                .map(|re| re.is_match(&text_lower))
                .unwrap_or_else(|_| text_lower.contains(stem))
        } else {
            let escaped = regex::escape(&keyword_lower);
            let pattern = format!(r"\b{}(?:e?s)?(?:\+|\b)", escaped);
            Regex::new(&pattern)
                .map(|re| re.is_match(&text_lower))
                .unwrap_or_else(|_| text_lower.contains(&keyword_lower))
        };

        if is_match {
            matches.push(keyword.clone());
        }
    }

    matches
}

/// Matcher that precomputes tag embeddings and scores logs against them
pub struct TagMatcher {
    embeddings: std::sync::Mutex<EmbeddingService>,
    tag_embeddings: HashMap<String, Array1<f32>>,
    example_embeddings: HashMap<String, Vec<Array1<f32>>>,
    negative_example_embeddings: HashMap<String, Vec<Array1<f32>>>,
    tags: HashMap<String, TagDefinition>,
}

impl TagMatcher {
    pub fn from_files<P: AsRef<Path>>(
        model_path: P,
        tokenizer_path: P,
        tags_path: P,
    ) -> anyhow::Result<Self> {
        Self::from_files_cached(model_path, tokenizer_path, tags_path, None)
    }

    /// Like `from_files`, with a vector cache for the topics' own texts (descriptions,
    /// examples), so a topic that has not changed is not embedded again. The cache stays on
    /// the service for bills until `set_cache` swaps it.
    pub fn from_files_cached<P: AsRef<Path>>(
        model_path: P,
        tokenizer_path: P,
        tags_path: P,
        cache: Option<crate::tagcache::VectorCache>,
    ) -> anyhow::Result<Self> {
        Self::from_definitions_cached(model_path, tokenizer_path, load_tags_config(tags_path)?, cache)
    }

    /// The same, for definitions already in hand (`govbot issues --score` scores a proposed one).
    pub fn from_definitions<P: AsRef<Path>>(
        model_path: P,
        tokenizer_path: P,
        tag_defs: Vec<TagDefinition>,
    ) -> anyhow::Result<Self> {
        Self::from_definitions_cached(model_path, tokenizer_path, tag_defs, None)
    }

    fn from_definitions_cached<P: AsRef<Path>>(
        model_path: P,
        tokenizer_path: P,
        tag_defs: Vec<TagDefinition>,
        cache: Option<crate::tagcache::VectorCache>,
    ) -> anyhow::Result<Self> {
        let mut embeddings = EmbeddingService::new(&model_path, &tokenizer_path)?;
        embeddings.cache = cache;

        // Precompute tag embeddings
        let mut tag_embeddings = HashMap::new();
        let mut example_embeddings = HashMap::new();
        let mut negative_example_embeddings = HashMap::new();
        let mut tags_map = HashMap::new();

        for tag in tag_defs {
            // Combine description + examples for richer embedding
            let mut text = tag.description.clone();
            if !tag.examples.is_empty() {
                text.push_str(" Examples: ");
                text.push_str(&tag.examples.join(" | "));
            }
            let emb = embeddings.embed(&text)?;
            tag_embeddings.insert(tag.name.clone(), emb);

            // Precompute embeddings for individual examples
            let mut example_embs = Vec::new();
            for example in &tag.examples {
                let example_emb = embeddings.embed(example)?;
                example_embs.push(example_emb);
            }
            example_embeddings.insert(tag.name.clone(), example_embs);

            // Precompute embeddings for negative examples
            let mut neg_example_embs = Vec::new();
            for neg_example in &tag.negative_examples {
                let neg_emb = embeddings.embed(neg_example)?;
                neg_example_embs.push(neg_emb);
            }
            negative_example_embeddings.insert(tag.name.clone(), neg_example_embs);

            tags_map.insert(tag.name.clone(), tag);
        }

        embeddings.flush_cache()?;
        Ok(Self {
            embeddings: std::sync::Mutex::new(embeddings),
            tag_embeddings,
            example_embeddings,
            negative_example_embeddings,
            tags: tags_map,
        })
    }

    /// Calculate composite score using multiple signals
    fn calculate_composite_score(
        &self,
        log_embedding: &Array1<f32>,
        log_text: &str,
        exclude_text: &str,
        tag_name: &str,
        tag_def: &TagDefinition,
        embeddings: &mut EmbeddingService,
    ) -> ScoreBreakdown {
        // 4. Exclude keywords: zero out if exclude keywords match (check first).
        // We don't currently expose which exclude keyword matched; we just block the tag.
        if !tag_def.exclude_keywords.is_empty() {
            let exclude_matches = find_matching_keywords(exclude_text, &tag_def.exclude_keywords);
            if !exclude_matches.is_empty() {
                return ScoreBreakdown {
                    final_score: 0.0,
                    base_embedding: None,
                    example_similarity: None,
                    keyword_match: Vec::new(),
                    negative_penalty: 0.0,
                };
            }
        }

        // 3. Include keywords: if keywords match, they have the heaviest impact
        let include_matches = if tag_def.include_keywords.is_empty() {
            Vec::new()
        } else {
            find_matching_keywords(log_text, &tag_def.include_keywords)
        };
        let has_keyword_match = !include_matches.is_empty();

        let mut score = 0.0;
        let mut weight_sum = 0.0;
        let mut base_embedding_score: Option<f32> = None;
        let mut example_similarity_score: Option<f32> = None;

        // 1. Base score: embedding similarity to description + examples
        // Industry standard: embeddings are the primary signal
        if let Some(tag_emb) = self.tag_embeddings.get(tag_name) {
            let base_score = embeddings.cosine_similarity(log_embedding, tag_emb);
            base_embedding_score = Some(base_score);
            // Weight embeddings less when keywords match (keywords will add boost)
            let weight = if has_keyword_match { 0.35 } else { 0.5 };
            score += base_score * weight;
            weight_sum += weight;
        }

        // 2. Example similarity: max similarity to individual examples
        if let Some(example_embs) = self.example_embeddings.get(tag_name) {
            if !example_embs.is_empty() {
                let max_example_score = example_embs
                    .iter()
                    .map(|example_emb| embeddings.cosine_similarity(log_embedding, example_emb))
                    .fold(0.0f32, f32::max);
                example_similarity_score = Some(max_example_score);
                let weight = if has_keyword_match { 0.25 } else { 0.35 };
                score += max_example_score * weight;
                weight_sum += weight;
            }
        }

        // 3. Keyword boost: additive boost when keywords match
        // Keywords are explicit signals and should have strong weight
        // This ensures keyword matches are strong but still respect embedding quality
        if has_keyword_match {
            // Strong boost for keywords - they are explicit signals from the tag definition
            // Higher than typical industry systems because keywords are curated and highly reliable
            let keyword_boost = 0.4;
            score += keyword_boost;
            weight_sum += keyword_boost;
        }

        // Normalize the weighted combination
        if weight_sum > 0.0 {
            score = score / weight_sum;
        }

        // If keywords matched, ensure minimum score meets threshold (before negative penalty)
        // Keywords are explicit signals, so they should guarantee threshold unless negated
        if has_keyword_match {
            score = score.max(tag_def.threshold);
        }

        // 5. Negative examples: penalty if too similar to negative examples
        let mut negative_penalty = 0.0f32;
        if let Some(neg_example_embs) = self.negative_example_embeddings.get(tag_name) {
            if !neg_example_embs.is_empty() {
                let max_neg_score = neg_example_embs
                    .iter()
                    .map(|neg_emb| embeddings.cosine_similarity(log_embedding, neg_emb))
                    .fold(0.0f32, f32::max);
                // Apply penalty: subtract up to 0.25 based on negative similarity
                // Higher negative similarity = stronger penalty
                negative_penalty = max_neg_score * 0.25;
                score = (score - negative_penalty).max(0.0);
            }
        }

        // Clamp to [0, 1]
        let final_score = score.min(1.0).max(0.0);

        ScoreBreakdown {
            final_score: final_score as f64,
            base_embedding: base_embedding_score.map(|s| s as f64),
            example_similarity: example_similarity_score.map(|s| s as f64),
            keyword_match: include_matches,
            negative_penalty: negative_penalty as f64,
        }
    }

    /// Match a serde_json::Value log entry against tags, returning (tag, score_breakdown)
    pub fn match_json_value(
        &self,
        value: &serde_json::Value,
    ) -> anyhow::Result<Vec<(String, ScoreBreakdown)>> {
        self.match_json_value_for(value, None)
    }

    /// Like `match_json_value`, scoring only the named topics (all when `only` is `None`).
    /// The bill is embedded once however many topics are asked for, and not at all when its
    /// vector is cached.
    pub fn match_json_value_for(
        &self,
        value: &serde_json::Value,
        only: Option<&std::collections::HashSet<String>>,
    ) -> anyhow::Result<Vec<(String, ScoreBreakdown)>> {
        let mut results = self.score_json_value_for(value, only)?;
        results.retain(|(name, b)| self.tags.get(name).is_some_and(|d| b.final_score >= d.threshold as f64));
        Ok(results)
    }

    /// Scores of the named topics (all when `only` is `None`), matched or not, best first.
    pub fn score_json_value_for(
        &self,
        value: &serde_json::Value,
        only: Option<&std::collections::HashSet<String>>,
    ) -> anyhow::Result<Vec<(String, ScoreBreakdown)>> {
        let text = ocd_files_select_default(value);
        let kw_text = keyword_text(value);
        let ex_text = exclude_text(value);
        let mut embeddings = self.embeddings.lock().unwrap();
        let log_embedding = embeddings.embed(&text)?;

        let mut results = Vec::new();
        for (name, tag_def) in &self.tags {
            if only.is_some_and(|set| !set.contains(name)) {
                continue;
            }
            let score_breakdown = self.calculate_composite_score(
                &log_embedding,
                &kw_text,
                &ex_text,
                name,
                tag_def,
                &mut *embeddings,
            );
            results.push((name.clone(), score_breakdown));
        }

        // Sort descending by final score
        results.sort_by(|a, b| {
            b.1.final_score
                .partial_cmp(&a.1.final_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(results)
    }

    /// Score a log entry against every tag, matched or not (for near-misses).
    pub fn score_json_value(&self, value: &serde_json::Value) -> anyhow::Result<Vec<(String, ScoreBreakdown)>> {
        self.score_json_value_for(value, None)
    }

    /// Swaps the vector cache (see `EmbeddingService::set_cache`).
    pub fn set_cache(&self, cache: Option<crate::tagcache::VectorCache>) -> anyhow::Result<()> {
        self.embeddings.lock().unwrap().set_cache(cache).map(|_| ())
    }

    pub fn flush_cache(&self) -> anyhow::Result<()> {
        self.embeddings.lock().unwrap().flush_cache()
    }

    /// (vectors reused, texts embedded) since the matcher was built.
    pub fn cache_stats(&self) -> (usize, usize) {
        self.embeddings.lock().unwrap().cache_stats()
    }

    /// Access tag definitions (name -> definition)
    pub fn tag_definitions(&self) -> &HashMap<String, TagDefinition> {
        &self.tags
    }
}

/// Keyword-based fallback matcher when embedding mode is unavailable
/// Matches tags based on include_keywords and exclude_keywords from tag definitions
pub fn match_tags_keywords(
    tag_defs: &[TagDefinition],
    json_entry: &serde_json::Value,
) -> Vec<(String, ScoreBreakdown)> {
    let text = keyword_text(json_entry);
    let text_lower = text.to_lowercase();
    let exclude_lower = exclude_text(json_entry).to_lowercase();

    let mut results = Vec::new();

    for tag_def in tag_defs {
        // Check exclude_keywords first - if any match, skip this tag
        if !tag_def.exclude_keywords.is_empty() {
            let exclude_matches = find_matching_keywords(&exclude_lower, &tag_def.exclude_keywords);
            if !exclude_matches.is_empty() {
                continue;
            }
        }

        // Check include_keywords - if any match, create a match
        let include_matches = if tag_def.include_keywords.is_empty() {
            Vec::new()
        } else {
            find_matching_keywords(&text_lower, &tag_def.include_keywords)
        };

        if !include_matches.is_empty() {
            // If keywords match, assign a score based on threshold
            // Use threshold as the base score, or 0.6 if threshold is lower
            let score = tag_def.threshold.max(0.6) as f64;

            // Only include if score meets threshold
            if score >= tag_def.threshold as f64 {
                results.push((
                    tag_def.name.clone(),
                    ScoreBreakdown {
                        final_score: score,
                        base_embedding: None,
                        example_similarity: None,
                        keyword_match: include_matches,
                        negative_penalty: 0.0,
                    },
                ));
            }
        }
    }

    // Sort by score descending
    results.sort_by(|a, b| {
        b.1.final_score
            .partial_cmp(&a.1.final_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    results
}

#[cfg(test)]
mod tests {

    /// A file already on disk is hashed once and remembered; a change to it is noticed.
    #[test]
    fn checks_files_on_disk_once_and_notices_a_change() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("t.json"), "abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(super::is_pinned(dir, "t.json", abc).unwrap());
        assert!(std::fs::read_to_string(dir.join(super::VERIFIED)).unwrap().starts_with("t.json 3 "));
        assert!(super::is_pinned(dir, "t.json", "not checked again: the stamp matches").unwrap());
        std::fs::write(dir.join("t.json"), "abcd").unwrap();
        assert!(!super::is_pinned(dir, "t.json", abc).unwrap(), "a changed file is hashed again");
        assert!(!super::is_pinned(dir, "missing.json", abc).unwrap());
    }

    /// A model file that isn't the pinned one is refused, before anything is downloaded.
    #[test]
    fn refuses_a_model_file_that_is_not_the_pinned_one() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("tokenizer.json"), "placeholder").unwrap();
        let e = super::ensure_model_files(tmp.path()).unwrap_err().to_string();
        assert!(e.contains("tokenizer.json is not the embedding model file") && e.contains("delete it"), "{e}");
        assert_eq!(std::fs::read_to_string(tmp.path().join("tokenizer.json")).unwrap(), "placeholder", "never overwritten");
        assert!(!tmp.path().join("model.onnx").exists(), "nothing downloaded");
    }
    use super::*;
    use std::path::PathBuf;

    /// Load the model from `$GOVBOT_DIR` (or `./govbot_data`), the same place
    /// `govbot tag` looks. Returns None (test skips) when the files are absent.
    fn service() -> Option<EmbeddingService> {
        let dir = std::env::var("GOVBOT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("govbot_data"));
        let (m, t) = (dir.join("model.onnx"), dir.join("tokenizer.json"));
        if !m.exists() || !t.exists() {
            eprintln!("skipping: no model files in {}", dir.display());
            return None;
        }
        Some(EmbeddingService::new(m, t).expect("load model"))
    }

    const A: &str = "A bill to fund public school construction.";
    const B: &str = "An act relating to the regulation of firearms sales in the state, including background checks and waiting periods for all purchases.";

    #[test]
    fn output_is_unit_norm() {
        let Some(mut svc) = service() else { return };
        for v in svc.embed_batch(&[A, B]).unwrap() {
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((n - 1.0).abs() < 1e-4, "norm {n}");
        }
    }

    #[test]
    fn batch_equals_single() {
        let Some(mut svc) = service() else { return };
        let batch = svc.embed_batch(&[A, B]).unwrap();
        for (i, t) in [A, B].iter().enumerate() {
            let single = svc.embed(t).unwrap();
            for (x, y) in batch[i].iter().zip(single.iter()) {
                assert!((x - y).abs() < 1e-5, "{x} vs {y}");
            }
        }
    }

    #[test]
    fn long_input_is_truncated() {
        let Some(mut svc) = service() else { return };
        let long = "education funding ".repeat(2000);
        let cut = "education funding ".repeat(200);
        let v = svc.embed(&long).unwrap();
        assert_eq!(v.len(), 384);
        // Past 256 tokens nothing more is read, so a much longer text of the same
        // repeated phrase embeds the same as one already over the limit.
        let w = svc.embed(&cut).unwrap();
        assert!(svc.cosine_similarity(&v, &w) > 0.9999);
        // Batches larger than the batch size also work and keep order.
        let many: Vec<&str> = (0..DEFAULT_BATCH_SIZE + 3)
            .map(|i| if i % 2 == 0 { A } else { B })
            .collect();
        let out = svc.embed_batch(&many).unwrap();
        assert_eq!(out.len(), many.len());
    }

    /// Throughput print: `cargo test bench_throughput -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_throughput() {
        let Some(mut svc) = service() else { return };
        let texts: Vec<&str> = (0..128).map(|i| if i % 2 == 0 { A } else { B }).collect();
        let t = std::time::Instant::now();
        for x in &texts {
            svc.embed(x).unwrap();
        }
        let single = texts.len() as f64 / t.elapsed().as_secs_f64();
        let t = std::time::Instant::now();
        svc.embed_batch(&texts).unwrap();
        let batch = texts.len() as f64 / t.elapsed().as_secs_f64();
        println!("single: {single:.0} texts/s, batch(32): {batch:.0} texts/s");
    }
}
