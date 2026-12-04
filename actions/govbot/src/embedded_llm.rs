//! The embedded summary model: llama.cpp through llama-cpp-2 (WIP, CI proof only).
//! For now it only proves the C++ library builds, links and starts on every platform.

/// Starts llama.cpp and says which CPU features this build uses.
pub fn system_info() -> anyhow::Result<String> {
    let _backend = llama_cpp_2::llama_backend::LlamaBackend::init()?;
    Ok(format!("llama.cpp backend started, {} cpus", std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)))
}
