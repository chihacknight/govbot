//! Bill text for the passage index behind `govbot index bills` (being built; see
//! `actions/rag/docs/design.md` §3.1): read each version's extracted text, clean it, and
//! (in later steps) chunk it and index it for `govbot query passages`.
//!
//! The Go code in `actions/rag/` is the reference: each file here names the Go file it ports,
//! and the Go eval harness checks the two give the same results.

pub mod bm25;
pub mod build;
pub mod chunk;
pub mod clean;
pub mod corpus;
pub mod extracted_text;
pub mod tokenize;
pub mod vectors;

use std::path::Path;

pub use chunk::{split, Chunk, Identity, Options};
pub use clean::{clean, CleaningReport};
pub use extracted_text::ExtractedText;
pub use tokenize::tokenize;

/// One version's `*_extracted.txt`, cleaned and ready to chunk: the header block removed,
/// then [`clean`]. The one call code outside this module needs for "this version's text".
pub fn load_cleaned_text(path: &Path) -> std::io::Result<(String, CleaningReport)> {
    let et = extracted_text::read(path)?;
    Ok(clean(&et.body))
}
