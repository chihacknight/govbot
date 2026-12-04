#![cfg(feature = "embedded-llm")]
//! llama.cpp is built into govbot and starts (runs on every CI platform).

#[test]
fn llama_cpp_starts() {
    let said = govbot::embedded_llm::system_info().unwrap();
    assert!(said.contains("started"), "{said}");
}
