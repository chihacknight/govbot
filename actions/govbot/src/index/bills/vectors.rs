//! Vectors for a repo's keyword index: stage 2 of `govbot index bills`, and the meaning half of
//! `govbot query passages`.
//!
//! A vector is 384 numbers the embedding model (all-MiniLM-L6-v2, the one `govbot tag` uses)
//! computes from a text, so that texts about the same thing get vectors pointing the same way.
//! Every document of an index gets one: a passage from its identity line and its text, an
//! identity document from itself ([`embed_text`]).
//!
//! They live in the index's own folder, beside the keyword files:
//!
//! ```text
//! vectors.json   model, numbers per vector, how many documents are done and were cut
//! vectors.bin    one row of f32 numbers per document, in document order (made full size at once)
//! vectors.done   one byte per document: 0 not yet, 1 done, 2 done but its text was cut to fit
//! ```
//!
//! **Slow, so resumable.** On a laptop the model does about 75 documents a second, so a big
//! state takes hours. Documents are embedded in blocks of [`BLOCK`]; a block's rows are written
//! and flushed to disk before its `done` bytes are, so a stop at any moment loses at most the
//! block in progress, and the next run carries on from the first document not done. A search
//! uses whatever is done (and says how much that is).
//!
//! **Reused.** When a repo's text changes, its keyword index is rebuilt into a new folder;
//! before that folder goes live, [`carry_over`] copies the vector of every document whose text is
//! unchanged (matched by a hash of the text), so only new and changed text is embedded again.

use std::collections::{BinaryHeap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::bm25::{Bm25Index, DocKind};
use super::chunk::Identity;
use crate::embeddings::EmbeddingService;

/// Documents embedded, written and marked done at a time.
pub const BLOCK: usize = 512;
/// Rows read at a time when searching: ~6 MB of vectors, so memory stays small.
const SCAN_ROWS: usize = 4096;
const FORMAT: u32 = 1;
const META: &str = "vectors.json";
const ROWS: &str = "vectors.bin";
const DONE: &str = "vectors.done";

/// The model the real embedder uses; a vector file made by another can't be searched with it.
pub const MODEL: &str = "all-MiniLM-L6-v2";

/// Turns texts into vectors. The real one runs the model; tests use [`FakeEmbedder`].
pub trait Embedder {
    fn model(&self) -> &str;
    fn dims(&self) -> usize;
    /// One unit-length vector per text, and the positions of texts cut to fit the model.
    fn embed(&mut self, texts: &[&str]) -> Result<(Vec<Vec<f32>>, Vec<usize>)>;
}

/// all-MiniLM-L6-v2 through ONNX Runtime ([`EmbeddingService`]).
pub struct OnnxEmbedder(EmbeddingService);

impl OnnxEmbedder {
    /// Loads the model from `data_dir`, downloading it the first time. `threads`: ONNX Runtime's
    /// threads per call (`None`: every core).
    pub fn load(data_dir: &Path, threads: Option<usize>) -> Result<Self> {
        let (model, tokenizer) = crate::embeddings::ensure_model_files(data_dir)?;
        Ok(OnnxEmbedder(EmbeddingService::with_threads(model, tokenizer, threads)?))
    }

    /// Loads the model only if it is already downloaded and is the pinned one (a search never
    /// downloads it).
    pub fn load_if_present(data_dir: &Path) -> Result<Option<Self>> {
        // Only the pinned files (ONNX Runtime runs them): a changed or replaced one is as good as absent.
        let Some((model, tokenizer)) = crate::embeddings::pinned_model_files_present(data_dir) else {
            return Ok(None);
        };
        Ok(Some(OnnxEmbedder(EmbeddingService::new(model, tokenizer)?)))
    }
}

impl Embedder for OnnxEmbedder {
    fn model(&self) -> &str {
        MODEL
    }
    fn dims(&self) -> usize {
        384
    }
    fn embed(&mut self, texts: &[&str]) -> Result<(Vec<Vec<f32>>, Vec<usize>)> {
        self.0.embed_batch_counting(texts)
    }
}

/// The embedder for `govbot index bills` (`threads`: the model's threads per call), loaded
/// from `data_dir` and downloaded there the first time. `GOVBOT_EMBEDDER=fake` gives
/// [`FakeEmbedder`] instead, for tests.
pub fn embedder_for_build(data_dir: &Path, threads: Option<usize>) -> Result<Box<dyn Embedder>> {
    if fake_requested() {
        return Ok(Box::new(FakeEmbedder));
    }
    Ok(Box::new(OnnxEmbedder::load(data_dir, threads)?))
}

/// The embedder for a search: as [`embedder_for_build`], but never downloads (`None` when the
/// model isn't there).
pub fn embedder_for_search(data_dir: &Path) -> Result<Option<Box<dyn Embedder>>> {
    if fake_requested() {
        return Ok(Some(Box::new(FakeEmbedder)));
    }
    Ok(OnnxEmbedder::load_if_present(data_dir)?.map(|e| Box::new(e) as Box<dyn Embedder>))
}

fn fake_requested() -> bool {
    std::env::var("GOVBOT_EMBEDDER").is_ok_and(|v| v == "fake")
}

/// For tests only (`GOVBOT_EMBEDDER=fake`): a vector from the text's words (each word adds 1 to a slot picked by its hash),
/// so texts sharing words point the same way. Instant, and needs no model.
pub struct FakeEmbedder;

impl Embedder for FakeEmbedder {
    fn model(&self) -> &str {
        "fake"
    }
    fn dims(&self) -> usize {
        32
    }
    fn embed(&mut self, texts: &[&str]) -> Result<(Vec<Vec<f32>>, Vec<usize>)> {
        let vectors = texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; 32];
                for word in super::tokenize(t) {
                    let h = Sha256::digest(word.as_bytes());
                    v[h[0] as usize % 32] += 1.0;
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    v.iter_mut().for_each(|x| *x /= norm);
                }
                v
            })
            .collect();
        Ok((vectors, Vec::new()))
    }
}

/// `vectors.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorMeta {
    pub format: u32,
    pub model: String,
    pub dims: usize,
    /// Documents in the index (rows in vectors.bin).
    pub docs: u32,
    /// Documents with a vector so far.
    pub done: u32,
    /// Of those, documents whose text was longer than the model reads.
    pub truncated: u32,
}

/// The text a document's vector is made from: an identity document's own line, or a passage's
/// identity line (with its section) then its text, so a passage found alone still says what bill
/// it is from.
pub fn embed_text(index: &Bm25Index, doc: u32) -> Result<String> {
    let d = index.doc(doc)?;
    if d.kind == DocKind::Identity {
        return Ok(d.body);
    }
    let bill = index.bill(d.bill);
    let id = Identity {
        bill_id: bill.identifier.clone(),
        title: bill.title.clone(),
        jurisdiction: index.meta.jurisdiction.clone(),
        session: bill.session.clone(),
    };
    Ok(format!("{}\n\n{}", id.header(&d.section), d.body))
}

fn text_key(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// The vectors beside one index, open for reading or writing.
pub struct Vectors {
    pub meta: VectorMeta,
    rows: File,
    done_file: File,
    /// One byte per document; see the module docs.
    done: Vec<u8>,
}

impl Vectors {
    /// Opens the vectors in `dir` for reading, if any.
    pub fn open(dir: &Path) -> Result<Option<Self>> {
        Self::open_with(dir, false)
    }

    fn open_with(dir: &Path, write: bool) -> Result<Option<Self>> {
        let Ok(raw) = std::fs::read(dir.join(META)) else { return Ok(None) };
        let meta: VectorMeta = serde_json::from_slice(&raw).context("reading vectors.json")?;
        if meta.format != FORMAT {
            bail!("the vectors in {} have format {}, this govbot reads {FORMAT}", dir.display(), meta.format);
        }
        let mut done_file = OpenOptions::new().read(true).write(write).open(dir.join(DONE))?;
        let mut done = Vec::new();
        done_file.read_to_end(&mut done)?;
        let rows = OpenOptions::new().read(true).write(write).open(dir.join(ROWS))?;
        if done.len() != meta.docs as usize || rows.metadata()?.len() != meta.docs as u64 * meta.dims as u64 * 4 {
            bail!("the vectors in {} are incomplete", dir.display());
        }
        // The counts come from the marks, not the JSON: a stop between marking a block done and
        // saving vectors.json would otherwise leave `done` short for good (nothing left to embed).
        let mut meta = meta;
        meta.done = done.iter().filter(|&&m| m != 0).count() as u32;
        meta.truncated = done.iter().filter(|&&m| m == 2).count() as u32;
        Ok(Some(Vectors { meta, rows, done_file, done }))
    }

    /// Opens the vectors in `dir` made with `model` and `dims`, or starts empty ones (replacing
    /// any made with another model) for an index of `docs` documents.
    pub fn open_or_create(dir: &Path, model: &str, dims: usize, docs: u32) -> Result<Self> {
        if let Ok(Some(v)) = Self::open_with(dir, true) {
            if v.meta.model == model && v.meta.dims == dims && v.meta.docs == docs {
                return Ok(v);
            }
        }
        let rows = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(dir.join(ROWS))?;
        rows.set_len(docs as u64 * dims as u64 * 4)?; // zeros, not yet written to disk on most systems
        let done_file = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(dir.join(DONE))?;
        done_file.set_len(docs as u64)?;
        let meta = VectorMeta { format: FORMAT, model: model.to_string(), dims, docs, done: 0, truncated: 0 };
        let v = Vectors { meta, rows, done_file, done: vec![0; docs as usize] };
        v.save_meta(dir)?;
        Ok(v)
    }

    fn save_meta(&self, dir: &Path) -> Result<()> {
        let tmp = dir.join(format!("{META}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.meta)?)?;
        std::fs::rename(&tmp, dir.join(META))?;
        Ok(())
    }

    pub fn is_done(&self, doc: u32) -> bool {
        self.done[doc as usize] != 0
    }

    /// Writes rows for `docs` (with `cut` marking texts cut to fit), flushes them, then marks
    /// them done: a stop between the two leaves them to be embedded again, never half-written.
    fn write(&mut self, docs: &[u32], vectors: &[Vec<f32>], cut: &[bool]) -> Result<()> {
        let dims = self.meta.dims;
        for (&doc, v) in docs.iter().zip(vectors) {
            if v.len() != dims {
                bail!("the embedder gave {} numbers, the vectors hold {dims}", v.len());
            }
            let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            self.rows.seek(SeekFrom::Start(doc as u64 * dims as u64 * 4))?;
            self.rows.write_all(&bytes)?;
        }
        self.rows.sync_data()?;
        for (&doc, &was_cut) in docs.iter().zip(cut) {
            let mark = if was_cut { 2 } else { 1 };
            self.done_file.seek(SeekFrom::Start(doc as u64))?;
            self.done_file.write_all(&[mark])?;
            if self.done[doc as usize] == 0 {
                self.meta.done += 1;
                self.meta.truncated += u32::from(was_cut);
            }
            self.done[doc as usize] = mark;
        }
        self.done_file.sync_data()?;
        Ok(())
    }

    fn read_row(&mut self, doc: u32) -> Result<Vec<f32>> {
        let dims = self.meta.dims;
        let mut bytes = vec![0u8; dims * 4];
        self.rows.seek(SeekFrom::Start(doc as u64 * dims as u64 * 4))?;
        self.rows.read_exact(&mut bytes)?;
        Ok(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect())
    }

    /// The `k` documents whose vectors are closest to `query` (a unit vector, so the dot product
    /// is the cosine), best first; ties go to the lower document number. Reads the rows a block
    /// at a time and skips documents not done or that `allow` refuses.
    pub fn top_k(&mut self, query: &[f32], k: usize, allow: &dyn Fn(u32) -> bool) -> Result<Vec<(u32, f32)>> {
        let dims = self.meta.dims;
        if query.len() != dims {
            bail!("the question's vector has {} numbers, these vectors {dims}", query.len());
        }
        let mut heap: BinaryHeap<Worst> = BinaryHeap::with_capacity(k + 1);
        let mut block = vec![0u8; SCAN_ROWS * dims * 4];
        self.rows.seek(SeekFrom::Start(0))?;
        let docs = self.meta.docs as usize;
        let mut start = 0;
        while start < docs && k > 0 {
            let n = SCAN_ROWS.min(docs - start);
            let bytes = &mut block[..n * dims * 4];
            self.rows.read_exact(bytes)?;
            for r in 0..n {
                let doc = (start + r) as u32;
                if self.done[doc as usize] == 0 || !allow(doc) {
                    continue;
                }
                let row = &bytes[r * dims * 4..(r + 1) * dims * 4];
                let hit = Worst(dot(query, row), doc);
                if heap.len() < k {
                    heap.push(hit);
                } else if heap.peek().is_some_and(|w| hit < *w) {
                    heap.pop();
                    heap.push(hit);
                }
            }
            start += n;
        }
        let mut hits: Vec<(u32, f32)> = heap.into_sorted_vec().into_iter().map(|Worst(s, d)| (d, s)).collect();
        hits.truncate(k);
        Ok(hits)
    }
}

/// A hit ordered so the heap's top is the worst: lower score, then higher document number.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Worst(f32, u32);

impl Eq for Worst {}
impl PartialOrd for Worst {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Worst {
    /// "Greater" means worse, so `into_sorted_vec` lists best first.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.total_cmp(&self.0).then(self.1.cmp(&other.1))
    }
}

/// The dot product of `query` and a row of little-endian f32 bytes, summed in four lanes (a
/// fixed order, so equal vectors always give equal scores, to the last bit).
fn dot(query: &[f32], row: &[u8]) -> f32 {
    let x = |i: usize| f32::from_le_bytes([row[i * 4], row[i * 4 + 1], row[i * 4 + 2], row[i * 4 + 3]]);
    let (mut s0, mut s1, mut s2, mut s3) = (0f32, 0f32, 0f32, 0f32);
    let mut i = 0;
    while i + 4 <= query.len() {
        s0 += query[i] * x(i);
        s1 += query[i + 1] * x(i + 1);
        s2 += query[i + 2] * x(i + 2);
        s3 += query[i + 3] * x(i + 3);
        i += 4;
    }
    while i < query.len() {
        s0 += query[i] * x(i);
        i += 1;
    }
    s0 + s1 + s2 + s3
}

/// What filling in one index's vectors did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VectorReport {
    /// `done` (every document has a vector), or `stopped` (a `limit` was reached).
    pub status: &'static str,
    pub docs: u32,
    /// Had a vector before this run (an earlier run, or carried over from the previous index).
    pub already: u32,
    pub embedded: u32,
    pub truncated: u32,
    pub seconds: f64,
}

/// Embeds every document of the index in `dir` that has no vector yet, a block at a time.
/// `progress(done, docs)` is called after each block. `limit` stops after that many documents
/// (for trying it out; the rest wait for the next run).
pub fn fill(dir: &Path, embedder: &mut dyn Embedder, limit: Option<usize>, progress: &mut dyn FnMut(u32, u32)) -> Result<VectorReport> {
    let start = Instant::now();
    let index = Bm25Index::open(dir)?;
    let mut v = Vectors::open_or_create(dir, embedder.model(), embedder.dims(), index.meta.docs)?;
    let already = v.meta.done;
    let mut todo: Vec<u32> = (0..index.meta.docs).filter(|&d| !v.is_done(d)).collect();
    let stopped = limit.is_some_and(|l| todo.len() > l);
    if let Some(l) = limit {
        todo.truncate(l);
    }
    let mut embedded = 0u32;
    for block in todo.chunks(BLOCK) {
        let texts: Vec<String> = block.iter().map(|&d| embed_text(&index, d)).collect::<Result<_>>()?;
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (vectors, cut_at) = embedder.embed(&refs)?;
        if vectors.len() != block.len() {
            bail!("the embedder gave {} vectors for {} texts", vectors.len(), block.len());
        }
        let mut cut = vec![false; block.len()];
        cut_at.into_iter().for_each(|i| cut[i] = true);
        v.write(block, &vectors, &cut)?;
        v.save_meta(dir)?;
        embedded += block.len() as u32;
        progress(v.meta.done, v.meta.docs);
    }
    Ok(VectorReport {
        status: if stopped { "stopped" } else { "done" },
        docs: v.meta.docs,
        already,
        embedded,
        truncated: v.meta.truncated,
        seconds: start.elapsed().as_secs_f64(),
    })
}

/// Copies into the new index in `new_dir` the vector of every document whose text is unchanged
/// from the index in `old_dir` (see the module docs). Returns how many were copied.
pub fn carry_over(old_dir: &Path, new_dir: &Path) -> Result<u32> {
    let Some(mut old_v) = Vectors::open(old_dir)? else { return Ok(0) };
    if old_v.meta.done == 0 {
        return Ok(0);
    }
    let old = Bm25Index::open(old_dir)?;
    let mut by_text: HashMap<[u8; 32], u32> = HashMap::with_capacity(old_v.meta.done as usize);
    for doc in 0..old.meta.docs {
        if old_v.is_done(doc) {
            by_text.insert(text_key(&embed_text(&old, doc)?), doc);
        }
    }
    let new = Bm25Index::open(new_dir)?;
    let (model, dims) = (old_v.meta.model.clone(), old_v.meta.dims);
    let mut new_v = Vectors::open_or_create(new_dir, &model, dims, new.meta.docs)?;
    let (mut docs, mut rows, mut cut) = (Vec::new(), Vec::new(), Vec::new());
    for doc in 0..new.meta.docs {
        if let Some(&from) = by_text.get(&text_key(&embed_text(&new, doc)?)) {
            docs.push(doc);
            rows.push(old_v.read_row(from)?);
            cut.push(old_v.done[from as usize] == 2);
        }
        if docs.len() == BLOCK || (doc + 1 == new.meta.docs && !docs.is_empty()) {
            new_v.write(&docs, &rows, &cut)?;
            docs.clear();
            rows.clear();
            cut.clear();
        }
    }
    new_v.save_meta(new_dir)?;
    Ok(new_v.meta.done)
}

#[cfg(test)]
mod tests {
    /// A model file that is not the pinned one is never loaded for a search, as if absent.
    #[test]
    fn search_ignores_unpinned_model_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("model.onnx"), b"not the model").unwrap();
        std::fs::write(dir.path().join("tokenizer.json"), b"{}").unwrap();
        assert!(OnnxEmbedder::load_if_present(dir.path()).unwrap().is_none());
    }

    use super::*;
    use crate::index::bills::bm25::{BillEntry, DocEntry, Meta, Writer};

    /// An index of one bill with these passages.
    fn index_of(dir: &Path, passages: &[&str]) {
        let mut w = Writer::create(dir, 1 << 20).unwrap();
        let b = w
            .add_bill(&BillEntry {
                identifier: "HB1".into(),
                session: "2026".into(),
                title: "Rent".into(),
                path: "p".into(),
                first_doc: 0,
            })
            .unwrap();
        let ident = "HB1 · Rent · WY 2026";
        w.add_doc(&DocEntry { kind: DocKind::Identity, bill: b, section: String::new(), body: ident.into() }, 5, &[]).unwrap();
        for p in passages {
            w.add_doc(&DocEntry { kind: DocKind::Passage, bill: b, section: "Section 1".into(), body: p.to_string() }, 1, &[]).unwrap();
        }
        let meta = Meta {
            format: 0,
            repo: "r".into(),
            jurisdiction: "wy".into(),
            commit: None,
            key: String::new(),
            bills: 0,
            bills_without_text: 0,
            unreadable: 0,
            docs: 0,
            total_words: 0,
            terms: 0,
            chunk_target_words: 110,
            chunk_overlap_words: 22,
            chunker: crate::index::bills::chunk::CHUNKER_VERSION,
            built_at: String::new(),
        };
        w.finish(meta).unwrap();
    }

    /// Counts how many texts it was asked to embed.
    struct Counting(FakeEmbedder, usize);
    impl Embedder for Counting {
        fn model(&self) -> &str {
            self.0.model()
        }
        fn dims(&self) -> usize {
            self.0.dims()
        }
        fn embed(&mut self, texts: &[&str]) -> Result<(Vec<Vec<f32>>, Vec<usize>)> {
            self.1 += texts.len();
            self.0.embed(texts)
        }
    }

    #[test]
    fn embeds_each_document_with_its_identity_line() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("i");
        index_of(&dir, &["landlords may not raise rent"]);
        let idx = Bm25Index::open(&dir).unwrap();
        assert_eq!(embed_text(&idx, 0).unwrap(), "HB1 · Rent · WY 2026");
        assert_eq!(embed_text(&idx, 1).unwrap(), "HB1 · Rent · WY 2026 · Section 1\n\nlandlords may not raise rent");
    }

    #[test]
    fn fills_in_blocks_resumes_and_finds_the_nearest() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("i");
        let passages: Vec<String> = (0..1100).map(|i| format!("water rights permit number {i}")).collect();
        let mut refs: Vec<&str> = passages.iter().map(String::as_str).collect();
        refs.push("landlord tenant lease rent deposit");
        index_of(&dir, &refs);

        // A run stopped after one block keeps it; the next does only the rest.
        let mut e = Counting(FakeEmbedder, 0);
        let first = fill(&dir, &mut e, Some(BLOCK), &mut |_, _| {}).unwrap();
        assert_eq!((first.status, first.embedded), ("stopped", BLOCK as u32));
        let second = fill(&dir, &mut e, None, &mut |_, _| {}).unwrap();
        assert_eq!((second.status, second.already, second.embedded), ("done", BLOCK as u32, 1102 - BLOCK as u32));
        assert_eq!(e.1, 1102, "nothing embedded twice");
        assert_eq!(fill(&dir, &mut e, None, &mut |_, _| {}).unwrap().embedded, 0);

        // A stop after marking a block done but before saving vectors.json leaves the JSON's
        // count short: the marks are what count, so the vectors still read as complete.
        let meta = std::fs::read_to_string(dir.join(META)).unwrap();
        assert!(meta.contains("\"done\": 1102"), "{meta}");
        std::fs::write(dir.join(META), meta.replace("\"done\": 1102", "\"done\": 590")).unwrap();
        assert_eq!(Vectors::open(&dir).unwrap().unwrap().meta.done, 1102);

        let mut v = Vectors::open(&dir).unwrap().unwrap();
        let (q, _) = FakeEmbedder.embed(&["rent lease landlord"]).unwrap();
        let hits = v.top_k(&q[0], 3, &|_| true).unwrap();
        assert_eq!(hits[0].0, 1101, "{hits:?}");
        assert!(hits[0].1 > hits[1].1);
        assert_eq!(v.top_k(&q[0], 2000, &|_| true).unwrap().len(), 1102);
    }

    #[test]
    fn carries_unchanged_vectors_to_a_rebuilt_index() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        index_of(&old, &["alpha text", "beta text", "gamma text"]);
        index_of(&new, &["alpha text", "changed text", "gamma text", "added text"]);
        fill(&old, &mut FakeEmbedder, None, &mut |_, _| {}).unwrap();

        assert_eq!(carry_over(&old, &new).unwrap(), 3, "the identity line, alpha and gamma");
        let mut e = Counting(FakeEmbedder, 0);
        fill(&new, &mut e, None, &mut |_, _| {}).unwrap();
        assert_eq!(e.1, 2, "only the changed and added passages are embedded");

        let mut v = Vectors::open(&new).unwrap().unwrap();
        let idx = Bm25Index::open(&new).unwrap();
        let (fresh, _) = FakeEmbedder.embed(&[embed_text(&idx, 3).unwrap().as_str()]).unwrap();
        assert_eq!(v.read_row(3).unwrap(), fresh[0], "a carried vector is the one the text would get");
    }

    #[test]
    fn heap_order_is_score_then_document() {
        let mut hits = vec![Worst(0.5, 3), Worst(0.9, 7), Worst(0.5, 1)];
        hits.sort();
        assert_eq!(hits, vec![Worst(0.9, 7), Worst(0.5, 1), Worst(0.5, 3)]);
    }
}
