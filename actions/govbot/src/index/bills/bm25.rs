//! The keyword (BM25) index of one repo's bill text: how it is written and read.
//!
//! One index lives in a folder of plain binary files:
//!
//! ```text
//! meta.json      format, repo, commit, counts (see [`Meta`])
//! bills.bin      one record per bill: identifier, session, title, text file path, first document
//! docs.bin       one record per document: kind, bill number, section, body
//! docs.off       where each record of docs.bin starts (u64 each, one more than there are docs)
//! doclen.bin     words in each document (u32 each); BM25 needs it for every match
//! terms.bin      the dictionary, sorted: term, how many documents hold it, where its postings are
//! postings.bin   per term: the documents holding it (gaps between ids) and how often
//! ```
//!
//! A document is a passage of a bill, or the bill's identity line (id, title, state and
//! session), so a search for a bill's name finds the bill even when its text never says it.
//!
//! Numbers are little-endian; lengths and ids inside records are LEB128 varints (7 bits a
//! byte), which keeps postings small.
//!
//! **Memory.** The writer never holds the whole index: postings collect in memory up to a
//! budget, then go to a sorted segment file, and [`Writer::finish`] merges the segments. Bills,
//! documents and lengths go straight to disk. The reader loads the dictionary, the lengths, the
//! document offsets and the bill table (a few MB for a large state) and reads a term's postings
//! and a document's text only when asked.

use std::collections::{BinaryHeap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// Bump when any file's layout changes; an index of another format is rebuilt.
pub const FORMAT: u32 = 2;
/// Postings held in memory before they go to a segment file. About this much RAM.
pub const DEFAULT_MEMORY_BUDGET: usize = 32 << 20;

const BILLS: &str = "bills.bin";
const DOCS: &str = "docs.bin";
const DOCS_OFF: &str = "docs.off";
const DOCLEN: &str = "doclen.bin";
const TERMS: &str = "terms.bin";
const POSTINGS: &str = "postings.bin";
const META: &str = "meta.json";

/// What a document is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    /// A bill's identity line, "HB0002 · Fast Track Permits Act. · WY 2026".
    Identity,
    /// A passage of the bill's text.
    Passage,
}

/// One bill in the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillEntry {
    pub identifier: String,
    pub session: String,
    pub title: String,
    /// The indexed version's text file, relative to the repo, in the repo's own names
    /// (`country:us/...`, also on Windows).
    pub path: String,
    /// Its first document (the identity line); its passages follow it, up to the next bill's.
    pub first_doc: u32,
}

/// One document: a passage or a bill's identity line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocEntry {
    pub kind: DocKind,
    /// Position of its bill in `bills.bin`.
    pub bill: u32,
    /// "§16-13-101", "Section 2", or empty.
    pub section: String,
    /// The passage text (no identity header), or the identity line.
    pub body: String,
}

/// `meta.json`: what an index holds and what it was built from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub format: u32,
    pub repo: String,
    /// govbot's locale code, "il".
    pub jurisdiction: String,
    /// The repo's full HEAD commit, if it has one (the mocks don't).
    pub commit: Option<String>,
    /// What decides whether the index is current (see `build::index_key`).
    pub key: String,
    pub bills: u32,
    /// Bills found with no text to index (none extracted yet, or only amendments).
    pub bills_without_text: u32,
    /// Bills whose text file is there but couldn't be read (damaged, not UTF-8): left out of
    /// the index and counted apart from `bills_without_text`. 0 in an index from before.
    #[serde(default)]
    pub unreadable: u32,
    pub docs: u32,
    /// Sum of every document's words: with `docs`, gives BM25's average document length, and
    /// adds up across repos when several are searched together.
    pub total_words: u64,
    pub terms: u32,
    pub chunk_target_words: usize,
    pub chunk_overlap_words: usize,
    /// `chunk::CHUNKER_VERSION` the passages were cut with; 0 in an index from before it was
    /// recorded. A different one makes the index outdated.
    #[serde(default)]
    pub chunker: u32,
    pub built_at: String,
}

// ---------------------------------------------------------------------------------------
// Varints

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Reads LEB128 varints and strings from a byte slice.
struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Cursor { buf, pos: 0 }
    }

    fn done(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let Some(&b) = self.buf.get(self.pos) else { bail!("index file ends inside a number") };
            self.pos += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                return Ok(v);
            }
        }
        bail!("index file has a number that is too long")
    }

    fn string(&mut self) -> Result<String> {
        let len = self.varint()? as usize;
        let end = self.pos.checked_add(len).filter(|&e| e <= self.buf.len());
        let Some(end) = end else { bail!("index file ends inside a string") };
        let s = std::str::from_utf8(&self.buf[self.pos..end]).context("index file has invalid UTF-8")?;
        self.pos = end;
        Ok(s.to_string())
    }
}

/// Reads one varint from a stream; `None` at a clean end of stream.
fn read_varint(r: &mut impl Read) -> Result<Option<u64>> {
    let mut v = 0u64;
    let mut byte = [0u8; 1];
    for (i, shift) in (0..64).step_by(7).enumerate() {
        if r.read(&mut byte)? == 0 {
            if i == 0 {
                return Ok(None);
            }
            bail!("segment ends inside a number");
        }
        v |= u64::from(byte[0] & 0x7f) << shift;
        if byte[0] < 0x80 {
            return Ok(Some(v));
        }
    }
    bail!("segment has a number that is too long")
}

fn read_varint_required(r: &mut impl Read) -> Result<u64> {
    read_varint(r)?.context("segment ends early")
}

// ---------------------------------------------------------------------------------------
// Writing

/// Builds one index folder. Call [`Writer::add_bill`] and [`Writer::add_doc`] in order, then
/// [`Writer::finish`]. Nothing is valid until `finish` returns.
pub struct Writer {
    dir: PathBuf,
    bills: BufWriter<File>,
    docs: BufWriter<File>,
    docs_off: BufWriter<File>,
    doclen: BufWriter<File>,
    docs_written: u64,
    n_bills: u32,
    n_docs: u32,
    total_words: u64,
    /// term -> (doc, frequency), docs ascending.
    pending: HashMap<String, Vec<(u32, u32)>>,
    pending_bytes: usize,
    budget: usize,
    segments: Vec<PathBuf>,
    scratch: Vec<u8>,
}

impl Writer {
    /// Starts an index in `dir`, which must not exist yet.
    pub fn create(dir: &Path, memory_budget: usize) -> Result<Self> {
        std::fs::create_dir_all(dir.parent().unwrap_or(dir))?;
        std::fs::create_dir(dir).with_context(|| format!("creating {}", dir.display()))?;
        let open = |name: &str| -> Result<BufWriter<File>> {
            Ok(BufWriter::new(File::create(dir.join(name)).with_context(|| format!("creating {name}"))?))
        };
        let mut docs_off = open(DOCS_OFF)?;
        docs_off.write_all(&0u64.to_le_bytes())?;
        Ok(Writer {
            dir: dir.to_path_buf(),
            bills: open(BILLS)?,
            docs: open(DOCS)?,
            docs_off,
            doclen: open(DOCLEN)?,
            docs_written: 0,
            n_bills: 0,
            n_docs: 0,
            total_words: 0,
            pending: HashMap::new(),
            pending_bytes: 0,
            budget: memory_budget.max(1),
            segments: Vec::new(),
            scratch: Vec::new(),
        })
    }

    /// Adds a bill; returns its number for [`Writer::add_doc`]. Add a bill's documents right
    /// after it: its first document is the next one added (`bill.first_doc` is ignored).
    pub fn add_bill(&mut self, bill: &BillEntry) -> Result<u32> {
        self.scratch.clear();
        for s in [&bill.identifier, &bill.session, &bill.title, &bill.path] {
            put_str(&mut self.scratch, s);
        }
        put_varint(&mut self.scratch, u64::from(self.n_docs));
        let mut rec = Vec::with_capacity(self.scratch.len() + 4);
        put_varint(&mut rec, self.scratch.len() as u64);
        rec.extend_from_slice(&self.scratch);
        self.bills.write_all(&rec)?;
        self.n_bills += 1;
        Ok(self.n_bills - 1)
    }

    /// Adds a document with its words counted (`word_count`, for BM25's length) and its search
    /// terms (from `tokenize`, repeats included).
    pub fn add_doc(&mut self, doc: &DocEntry, word_count: usize, terms: &[String]) -> Result<u32> {
        let id = self.n_docs;
        self.scratch.clear();
        self.scratch.push(match doc.kind {
            DocKind::Identity => 0,
            DocKind::Passage => 1,
        });
        put_varint(&mut self.scratch, u64::from(doc.bill));
        put_str(&mut self.scratch, &doc.section);
        put_str(&mut self.scratch, &doc.body);
        self.docs.write_all(&self.scratch)?;
        self.docs_written += self.scratch.len() as u64;
        self.docs_off.write_all(&self.docs_written.to_le_bytes())?;
        let words = u32::try_from(word_count).unwrap_or(u32::MAX);
        self.doclen.write_all(&words.to_le_bytes())?;
        self.total_words += u64::from(words);

        let mut freq: HashMap<&str, u32> = HashMap::new();
        for t in terms {
            *freq.entry(t.as_str()).or_default() += 1;
        }
        for (term, f) in freq {
            match self.pending.get_mut(term) {
                Some(list) => list.push((id, f)),
                None => {
                    self.pending_bytes += term.len() + 64; // the key, the map slot, the Vec
                    self.pending.insert(term.to_string(), vec![(id, f)]);
                }
            }
            self.pending_bytes += 8;
        }
        self.n_docs += 1;
        if self.pending_bytes >= self.budget {
            self.spill()?;
        }
        Ok(id)
    }

    /// Writes the postings held in memory to a sorted segment file and forgets them.
    fn spill(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let path = self.dir.join(format!("segment-{}.tmp", self.segments.len()));
        let mut w = BufWriter::new(File::create(&path)?);
        let mut terms: Vec<(String, Vec<(u32, u32)>)> = self.pending.drain().collect();
        terms.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut buf = Vec::new();
        for (term, list) in terms {
            buf.clear();
            put_str(&mut buf, &term);
            put_varint(&mut buf, list.len() as u64);
            for (doc, f) in list {
                put_varint(&mut buf, u64::from(doc));
                put_varint(&mut buf, u64::from(f));
            }
            w.write_all(&buf)?;
        }
        w.flush()?;
        self.pending_bytes = 0;
        self.segments.push(path);
        Ok(())
    }

    /// Merges the segments into the dictionary and postings, writes `meta.json` (filling in the
    /// counts) and returns it.
    pub fn finish(mut self, mut meta: Meta) -> Result<Meta> {
        self.spill()?;
        for w in [&mut self.bills, &mut self.docs, &mut self.docs_off, &mut self.doclen] {
            w.flush()?;
        }
        let terms = merge_segments(&self.segments, &self.dir)?;
        for s in &self.segments {
            let _ = std::fs::remove_file(s);
        }
        meta.format = FORMAT;
        meta.bills = self.n_bills;
        meta.docs = self.n_docs;
        meta.total_words = self.total_words;
        meta.terms = terms;
        std::fs::write(self.dir.join(META), serde_json::to_vec_pretty(&meta)?)?;
        Ok(meta)
    }
}

/// One segment being read during the merge: its next term and that term's postings.
struct SegmentReader {
    r: BufReader<File>,
    term: String,
    postings: Vec<(u32, u32)>,
}

impl SegmentReader {
    fn advance(&mut self) -> Result<bool> {
        let Some(len) = read_varint(&mut self.r)? else { return Ok(false) };
        let mut bytes = vec![0u8; len as usize];
        self.r.read_exact(&mut bytes)?;
        self.term = String::from_utf8(bytes).context("segment has invalid UTF-8")?;
        let count = read_varint_required(&mut self.r)?;
        self.postings.clear();
        for _ in 0..count {
            let doc = read_varint_required(&mut self.r)? as u32;
            let f = read_varint_required(&mut self.r)? as u32;
            self.postings.push((doc, f));
        }
        Ok(true)
    }
}

/// Merges sorted segments into `terms.bin` and `postings.bin`; returns the number of terms.
/// Segments hold increasing document ids (each covers the documents added after the one before),
/// so a term's postings are its segments' lists in segment order.
fn merge_segments(segments: &[PathBuf], dir: &Path) -> Result<u32> {
    let mut readers = Vec::with_capacity(segments.len());
    for path in segments {
        let mut s = SegmentReader { r: BufReader::new(File::open(path)?), term: String::new(), postings: Vec::new() };
        if s.advance()? {
            readers.push(s);
        }
    }
    // Smallest term first, then lowest segment (the heap is a max-heap, hence Reverse).
    let mut heap: BinaryHeap<std::cmp::Reverse<(String, usize)>> =
        readers.iter().enumerate().map(|(i, s)| std::cmp::Reverse((s.term.clone(), i))).collect();

    let mut terms_w = BufWriter::new(File::create(dir.join(TERMS))?);
    let mut postings_w = BufWriter::new(File::create(dir.join(POSTINGS))?);
    let mut offset = 0u64;
    let mut n_terms = 0u32;
    let mut entry = Vec::new();
    let mut list = Vec::new();

    while let Some(std::cmp::Reverse((term, first))) = heap.pop() {
        // Every segment holding this term, in segment order.
        let mut holders = vec![first];
        while let Some(std::cmp::Reverse((next, _))) = heap.peek() {
            if *next != term {
                break;
            }
            let std::cmp::Reverse((_, i)) = heap.pop().expect("peeked");
            holders.push(i);
        }
        holders.sort_unstable();

        list.clear();
        let mut df = 0u64;
        let mut last = 0u32;
        for &i in &holders {
            for &(doc, f) in &readers[i].postings {
                put_varint(&mut list, u64::from(doc - last));
                put_varint(&mut list, u64::from(f));
                last = doc;
                df += 1;
            }
        }
        postings_w.write_all(&list)?;

        entry.clear();
        put_str(&mut entry, &term);
        put_varint(&mut entry, df);
        put_varint(&mut entry, offset);
        put_varint(&mut entry, list.len() as u64);
        terms_w.write_all(&entry)?;
        offset += list.len() as u64;
        n_terms += 1;

        for i in holders {
            if readers[i].advance()? {
                heap.push(std::cmp::Reverse((readers[i].term.clone(), i)));
            }
        }
    }
    terms_w.flush()?;
    postings_w.flush()?;
    Ok(n_terms)
}

// ---------------------------------------------------------------------------------------
// Reading

/// One dictionary entry.
#[derive(Debug, Clone)]
struct TermEntry {
    term: String,
    df: u32,
    offset: u64,
    len: u32,
}

/// An open index: what search needs is in memory, the rest is read on demand.
pub struct Bm25Index {
    dir: PathBuf,
    pub meta: Meta,
    terms: Vec<TermEntry>,
    doclen: Vec<u32>,
    docs_off: Vec<u64>,
    bills: Vec<BillEntry>,
}

impl Bm25Index {
    /// Opens the index in `dir`. An index of another format is an error naming the fix.
    pub fn open(dir: &Path) -> Result<Self> {
        let meta: Meta = serde_json::from_slice(&std::fs::read(dir.join(META)).with_context(|| format!("reading {}", dir.join(META).display()))?)
            .context("parsing meta.json")?;
        if meta.format != FORMAT {
            bail!("the index in {} has format {}, this govbot reads {FORMAT}: run `govbot index bills`", dir.display(), meta.format);
        }

        let raw = std::fs::read(dir.join(TERMS))?;
        let mut c = Cursor::new(&raw);
        let mut terms = Vec::with_capacity(meta.terms as usize);
        while !c.done() {
            terms.push(TermEntry {
                term: c.string()?,
                df: c.varint()? as u32,
                offset: c.varint()?,
                len: c.varint()? as u32,
            });
        }

        let doclen: Vec<u32> = std::fs::read(dir.join(DOCLEN))?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let docs_off: Vec<u64> = std::fs::read(dir.join(DOCS_OFF))?
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect();

        let raw = std::fs::read(dir.join(BILLS))?;
        let mut c = Cursor::new(&raw);
        let mut bills = Vec::with_capacity(meta.bills as usize);
        while !c.done() {
            let _len = c.varint()?;
            bills.push(BillEntry {
                identifier: c.string()?,
                session: c.string()?,
                title: c.string()?,
                path: c.string()?,
                first_doc: c.varint()? as u32,
            });
        }

        if terms.len() != meta.terms as usize
            || doclen.len() != meta.docs as usize
            || docs_off.len() != meta.docs as usize + 1
            || bills.len() != meta.bills as usize
        {
            bail!("the index in {} is incomplete: run `govbot index bills`", dir.display());
        }
        Ok(Bm25Index { dir: dir.to_path_buf(), meta, terms, doclen, docs_off, bills })
    }

    fn lookup(&self, term: &str) -> Option<&TermEntry> {
        self.terms.binary_search_by(|e| e.term.as_str().cmp(term)).ok().map(|i| &self.terms[i])
    }

    /// The folder this index was opened from.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// How many documents hold `term` (0 if none).
    pub fn df(&self, term: &str) -> u32 {
        self.lookup(term).map_or(0, |e| e.df)
    }

    /// The documents holding `term`, ascending, with how often it occurs in each.
    pub fn postings(&self, term: &str) -> Result<Vec<(u32, u32)>> {
        let Some(e) = self.lookup(term) else { return Ok(Vec::new()) };
        let mut f = File::open(self.dir.join(POSTINGS))?;
        f.seek(SeekFrom::Start(e.offset))?;
        let mut buf = vec![0u8; e.len as usize];
        f.read_exact(&mut buf)?;
        let mut c = Cursor::new(&buf);
        let mut out = Vec::with_capacity(e.df as usize);
        let mut doc = 0u32;
        while !c.done() {
            doc += c.varint()? as u32;
            out.push((doc, c.varint()? as u32));
        }
        Ok(out)
    }

    /// Words in document `id`.
    pub fn doc_len(&self, id: u32) -> u32 {
        self.doclen[id as usize]
    }

    /// Reads document `id`.
    pub fn doc(&self, id: u32) -> Result<DocEntry> {
        let (start, end) = (self.docs_off[id as usize], self.docs_off[id as usize + 1]);
        let mut f = File::open(self.dir.join(DOCS))?;
        f.seek(SeekFrom::Start(start))?;
        let mut buf = vec![0u8; (end - start) as usize];
        f.read_exact(&mut buf)?;
        let kind = match buf.first() {
            Some(0) => DocKind::Identity,
            Some(1) => DocKind::Passage,
            _ => bail!("document {id} has an unknown kind"),
        };
        let mut c = Cursor::new(&buf[1..]);
        Ok(DocEntry { kind, bill: c.varint()? as u32, section: c.string()?, body: c.string()? })
    }

    /// Bill number `i`.
    pub fn bill(&self, i: u32) -> &BillEntry {
        &self.bills[i as usize]
    }

    /// Every bill, in the order they were added.
    pub fn bills(&self) -> &[BillEntry] {
        &self.bills
    }

    /// Bill `i`'s passages: the documents after its identity line, up to the next bill's.
    pub fn passages_of(&self, i: u32) -> std::ops::Range<u32> {
        let start = self.bills[i as usize].first_doc + 1;
        let end = self.bills.get(i as usize + 1).map_or(self.meta.docs, |b| b.first_doc);
        start..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> Meta {
        Meta {
            format: 0,
            repo: "wy-legislation".into(),
            jurisdiction: "wy".into(),
            commit: None,
            key: "k".into(),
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
        }
    }

    fn terms(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    /// Writes the same small index with `budget`; returns its folder.
    fn build(root: &Path, name: &str, budget: usize) -> PathBuf {
        let dir = root.join(name);
        let mut w = Writer::create(&dir, budget).unwrap();
        for (i, id) in ["HB1", "HB2", "SF3"].iter().enumerate() {
            let b = w
                .add_bill(&BillEntry {
                    identifier: id.to_string(),
                    session: "2026".into(),
                    title: format!("Title {i}"),
                    path: format!("country:us/state:wy/sessions/2026/bills/{id}/files/x_extracted.txt"),
                    first_doc: 0,
                })
                .unwrap();
            let ident = format!("{id} title {i} wy 2026");
            w.add_doc(&DocEntry { kind: DocKind::Identity, bill: b, section: String::new(), body: ident.clone() }, 5, &terms(&ident.to_lowercase())).unwrap();
            for p in 0..3 {
                let body = format!("rent landlord lease {} section {p} rent", ["tenant", "permit", "water"][i]);
                w.add_doc(&DocEntry { kind: DocKind::Passage, bill: b, section: format!("Section {p}"), body: body.clone() }, 7, &terms(&body)).unwrap();
            }
        }
        w.finish(meta()).unwrap();
        dir
    }

    #[test]
    fn writes_and_reads_back() {
        let tmp = tempfile::tempdir().unwrap();
        let idx = Bm25Index::open(&build(tmp.path(), "one", DEFAULT_MEMORY_BUDGET)).unwrap();
        assert_eq!((idx.meta.bills, idx.meta.docs, idx.meta.total_words), (3, 12, 3 * (5 + 3 * 7)));

        // "rent" is in every passage, twice; never in an identity line.
        let rent = idx.postings("rent").unwrap();
        assert_eq!(rent.len(), 9);
        assert!(rent.iter().all(|&(_, f)| f == 2));
        assert_eq!(idx.df("rent"), 9);
        assert_eq!(idx.postings("permit").unwrap(), vec![(5, 1), (6, 1), (7, 1)]);
        assert!(idx.postings("absent").unwrap().is_empty());
        assert_eq!(idx.df("absent"), 0);

        let d = idx.doc(6).unwrap();
        assert_eq!(d.kind, DocKind::Passage);
        assert_eq!(d.section, "Section 1");
        assert_eq!(d.body, "rent landlord lease permit section 1 rent");
        assert_eq!(idx.bill(d.bill).identifier, "HB2");
        assert_eq!(idx.doc(4).unwrap().kind, DocKind::Identity);
        assert_eq!(idx.doc_len(4), 5);
        assert_eq!(idx.bill(1).first_doc, 4);
        assert_eq!(idx.passages_of(1), 5..8);
        assert_eq!(idx.passages_of(2), 9..12);
    }

    /// A tiny budget forces a segment per document; the merged files must be byte-for-byte the
    /// ones built in one segment.
    #[test]
    fn spilled_segments_merge_to_the_same_index() {
        let tmp = tempfile::tempdir().unwrap();
        let one = build(tmp.path(), "one", DEFAULT_MEMORY_BUDGET);
        let many = build(tmp.path(), "many", 1);
        for name in [BILLS, DOCS, DOCS_OFF, DOCLEN, TERMS, POSTINGS] {
            assert_eq!(std::fs::read(one.join(name)).unwrap(), std::fs::read(many.join(name)).unwrap(), "{name}");
        }
        let leftovers: Vec<_> = std::fs::read_dir(&many).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(leftovers.is_empty(), "segment files are removed");
    }

    #[test]
    fn varints_round_trip() {
        let mut buf = Vec::new();
        let values = [0u64, 1, 127, 128, 300, 16_383, 16_384, u64::from(u32::MAX), u64::MAX];
        for v in values {
            put_varint(&mut buf, v);
        }
        let mut c = Cursor::new(&buf);
        for v in values {
            assert_eq!(c.varint().unwrap(), v);
        }
        assert!(c.done());
    }

    #[test]
    fn rejects_another_format() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = build(tmp.path(), "one", DEFAULT_MEMORY_BUDGET);
        let mut m: Meta = serde_json::from_slice(&std::fs::read(dir.join(META)).unwrap()).unwrap();
        m.format = FORMAT + 1;
        std::fs::write(dir.join(META), serde_json::to_vec(&m).unwrap()).unwrap();
        let err = Bm25Index::open(&dir).err().unwrap().to_string();
        assert!(err.contains("govbot index bills"), "{err}");
    }
}
