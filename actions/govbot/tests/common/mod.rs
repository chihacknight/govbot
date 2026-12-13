//! Shared by the bill-text index tests: a temp copy of the mocks with real bill text added.
//! The mock WY 2026 HB0002 is the real Fast Track Permits Act, so it gets both real versions
//! from tests/fixtures/bill_text (the shared mocks have no text and stay untouched).

use std::path::{Path, PathBuf};

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap().flatten() {
        let to = dst.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).unwrap();
        }
    }
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn hb0002_files(data: &Path) -> PathBuf {
    data.join("repos/wy-legislation")
        .join(govbot::layout::state_dir("wy"))
        .join("sessions/2026/bills/HB0002/files")
}

/// A temp data folder: the mocks plus HB0002's Introduced and Enrolled text.
pub fn data_folder() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&manifest_dir().join("mocks/govbot_data"), tmp.path());
    let files = hb0002_files(tmp.path());
    std::fs::create_dir_all(&files).unwrap();
    let fixtures = manifest_dir().join("tests/fixtures/bill_text");
    std::fs::copy(fixtures.join("wy_hb0002_extracted.txt"), files.join("HB0002_Introduced_extracted.txt")).unwrap();
    std::fs::copy(fixtures.join("wy_hb0002_enrolled_extracted.txt"), files.join("HB0002_Enrolled_extracted.txt")).unwrap();
    tmp
}
