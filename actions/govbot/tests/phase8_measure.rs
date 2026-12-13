//! Phase 8 measurements for the passage index (actions/rag/docs/design.md, Phase 8). Not a
//! test: it only runs when asked, against real data, and prints numbers. Each mode is meant to
//! run in its own process, under `/usr/bin/time -v` for peak memory:
//!
//! ```text
//! cargo test --release --test phase8_measure -- --ignored --nocapture
//!   PHASE8=text   GOVBOT_DIR=<data> PHASE8_REPOS=il-legislation,... PHASE8_SAMPLE=<out.jsonl>
//!       clean + chunk every bill of each repo; one in PHASE8_STRIDE (default 1000) passages
//!       is written to the sample
//!   PHASE8=embed  MODEL_DIR=<dir with model.onnx, tokenizer.json> PHASE8_SAMPLE=<in.jsonl>
//!                 PHASE8_THREADS=<n, or unset for all cores> [PHASE8_OUT=<vectors.jsonl>]
//!   PHASE8=scan   PHASE8_N=<vectors> PHASE8_FILE=<scratch file>
//!       write N random 384-dim vectors, then time reading them back and a brute-force scan
//!   PHASE8=load   GOVBOT_DIR=<data, after `govbot index bills`>
//!       open each repo's keyword index as a search would, and time a few term lookups
//! ```

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use govbot::embeddings::{EmbeddingService, MAX_TOKENS};
use govbot::index::bills::corpus::for_each_bill_text;
use govbot::index::bills::{load_cleaned_text, split, Identity, Options};
use govbot::query::ocd::Jurisdiction;
use govbot::query::scan::ControlFlow;

const DIM: usize = 384;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

#[test]
#[ignore]
fn phase8() {
    match env("PHASE8").as_str() {
        "text" => text(),
        "embed" => embed(),
        "scan" => scan(),
        "load" => load(),
        other => panic!("unknown PHASE8 mode {other}"),
    }
}

fn text() {
    let repos = PathBuf::from(env("GOVBOT_DIR")).join("repos");
    let stride: usize = std::env::var("PHASE8_STRIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(1000);
    let mut sample = std::io::BufWriter::new(std::fs::File::create(env("PHASE8_SAMPLE")).unwrap());
    let shadowed = govbot::git::shadowed_session_dirs(&repos);
    let mut seen = 0usize;
    for repo in env("PHASE8_REPOS").split(',') {
        let locale = govbot::locale_generated::locale_for_folder(repo).unwrap_or_else(|| panic!("unknown repo {repo}"));
        let jurisdiction = Jurisdiction::new(locale);
        let root = govbot::query::scan::cloned_roots(&repos, &jurisdiction)
            .into_iter()
            .find(|(folder, _)| folder == repo)
            .unwrap_or_else(|| panic!("{repo} is not cloned"))
            .1;
        let start = Instant::now();
        let (mut bills, mut with_text, mut chunks, mut words) = (0usize, 0usize, 0usize, 0usize);
        for_each_bill_text(&repos, &jurisdiction, repo, &root, &shadowed, |bill| {
            bills += 1;
            let Some(version) = bill.authoritative() else { return Ok(ControlFlow::Continue) };
            let Ok((text, _)) = load_cleaned_text(&version.text_path) else { return Ok(ControlFlow::Continue) };
            with_text += 1;
            let id = Identity {
                bill_id: bill.record.identifier.clone(),
                title: bill.record.title().to_string(),
                jurisdiction: bill.record.jurisdiction.locale.clone(),
                session: bill.session(),
            };
            for chunk in split(&text, &id, Options::default()) {
                if seen % stride == 0 {
                    serde_json::to_writer(&mut sample, &chunk.text).unwrap();
                    sample.write_all(b"\n").unwrap();
                }
                seen += 1;
                chunks += 1;
                words += chunk.word_count;
            }
            Ok(ControlFlow::Continue)
        })
        .unwrap();
        println!(
            "text {repo}: {bills} bills, {with_text} with text, {chunks} passages, {words} words, {:.1} s",
            start.elapsed().as_secs_f64()
        );
    }
}

fn read_sample(path: &str) -> Vec<String> {
    std::io::BufReader::new(std::fs::File::open(path).unwrap())
        .lines()
        .map(|l| serde_json::from_str::<String>(&l.unwrap()).unwrap())
        .collect()
}

fn embed() {
    let dir = PathBuf::from(env("MODEL_DIR"));
    let texts = read_sample(&env("PHASE8_SAMPLE"));
    let threads: Option<usize> = std::env::var("PHASE8_THREADS").ok().and_then(|s| s.parse().ok());

    // How many passages the model can't read whole (counted without truncation).
    // tokenizer.json carries its own 128-token truncation; turn it off to count.
    let mut tokenizer = tokenizers::Tokenizer::from_file(dir.join("tokenizer.json")).unwrap();
    tokenizer.with_truncation(None).unwrap();
    let over = texts
        .iter()
        .filter(|t| tokenizer.encode(t.as_str(), true).unwrap().get_ids().len() > MAX_TOKENS)
        .count();

    let start = Instant::now();
    let mut service =
        EmbeddingService::with_threads(dir.join("model.onnx"), dir.join("tokenizer.json"), threads).unwrap();
    let load = start.elapsed().as_secs_f64();

    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let start = Instant::now();
    let vectors = service.embed_batch(&refs).unwrap();
    let secs = start.elapsed().as_secs_f64();
    println!(
        "embed threads={}: {} passages in {secs:.1} s = {:.1} passages/s (model load {load:.2} s); {over} over {MAX_TOKENS} tokens",
        threads.map_or("all".to_string(), |n| n.to_string()),
        vectors.len(),
        vectors.len() as f64 / secs,
    );
    if let Ok(out) = std::env::var("PHASE8_OUT") {
        let mut w = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
        for v in &vectors {
            serde_json::to_writer(&mut w, v).unwrap();
            w.write_all(b"\n").unwrap();
        }
    }
}

/// A small deterministic generator, so the scan needs no extra dependency.
fn xorshift(state: &mut u64) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 40) as f32 / (1u64 << 24) as f32 - 0.5
}

fn scan() {
    let n: usize = env("PHASE8_N").parse().unwrap();
    let path = PathBuf::from(env("PHASE8_FILE"));
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;

    let start = Instant::now();
    {
        let mut w = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut v = [0f32; DIM];
        for _ in 0..n {
            v.iter_mut().for_each(|x| *x = xorshift(&mut rng));
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            for x in &v {
                w.write_all(&(x / norm).to_le_bytes()).unwrap();
            }
        }
    }
    let mb = (n * DIM * 4) as f64 / 1e6;
    println!("scan: wrote {n} vectors ({mb:.0} MB) in {:.1} s", start.elapsed().as_secs_f64());
    let query: Vec<f32> = (0..DIM).map(|_| xorshift(&mut rng)).collect();

    // Whole file into memory, then one pass.
    let start = Instant::now();
    let bytes = std::fs::read(&path).unwrap();
    let read = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let best = top_dot(&bytes, &query);
    println!(
        "scan whole: read {read:.2} s ({:.0} MB/s), scan {:.3} s, best {best:.4}",
        mb / read,
        start.elapsed().as_secs_f64()
    );
    drop(bytes);

    // In 16 MB blocks, never holding the file.
    let start = Instant::now();
    let best = block_scan(&path, &query, 16 << 20);
    println!("scan blocks (16 MB): read + scan {:.2} s, best {best:.4}", start.elapsed().as_secs_f64());
    std::fs::remove_file(&path).unwrap();
}

fn top_dot(bytes: &[u8], query: &[f32]) -> f32 {
    let mut best = f32::MIN;
    for row in bytes.chunks_exact(DIM * 4) {
        let mut dot = 0f32;
        for (b, q) in row.chunks_exact(4).zip(query) {
            dot += f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * q;
        }
        best = best.max(dot);
    }
    best
}

fn block_scan(path: &Path, query: &[f32], block: usize) -> f32 {
    use std::io::Read;
    let row = DIM * 4;
    let mut f = std::fs::File::open(path).unwrap();
    let mut buf = vec![0u8; block / row * row];
    let mut best = f32::MIN;
    loop {
        let mut filled = 0;
        while filled < buf.len() {
            match f.read(&mut buf[filled..]).unwrap() {
                0 => break,
                k => filled += k,
            }
        }
        if filled == 0 {
            break;
        }
        best = best.max(top_dot(&buf[..filled], query));
        if filled < buf.len() {
            break;
        }
    }
    best
}

fn load() {
    let index_root = PathBuf::from(env("GOVBOT_DIR")).join("index");
    let mut repos: Vec<_> = std::fs::read_dir(&index_root).unwrap().flatten().map(|e| e.path()).collect();
    repos.sort();
    for repo in repos {
        let kind_dir = repo.join("bills");
        let start = Instant::now();
        let Some(idx) = govbot::index::bills::build::open_current(&kind_dir).unwrap() else { continue };
        let open = start.elapsed().as_secs_f64();
        if idx.meta.docs == 0 {
            continue;
        }
        let mut line = format!(
            "load {}: {} docs, {} terms, open {:.3} s;",
            idx.meta.repo, idx.meta.docs, idx.meta.terms, open
        );
        for term in ["landlord", "rent", "tenant", "the"] {
            let start = Instant::now();
            let postings = idx.postings(term).unwrap();
            line += &format!(" {term} {} in {:.4} s;", postings.len(), start.elapsed().as_secs_f64());
        }
        let start = Instant::now();
        for id in (0..idx.meta.docs).step_by((idx.meta.docs as usize / 10).max(1)).take(10) {
            idx.doc(id).unwrap();
        }
        line += &format!(" 10 passages read in {:.4} s", start.elapsed().as_secs_f64());
        println!("{line}");
    }
}
