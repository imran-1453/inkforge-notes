//! Unified `InkForge` native FFI umbrella crate (`Swift 6` / `Metal 3` & future Android JNI).
//!
//! - [`hot_path`]: 240 Hz zero-copy `extern "C"` C-ABI bridge (owned by Dev A / Imran).
//! - [`cold_path`]: Asynchronous document, storage, CRDT, sync & study `UniFFI` bridge
//!   (owned by Dev B / Süleyman).
//!
//! Both paths compile into a single `libink_ffi.a` (`InkCore.xcframework`) to avoid duplicate
//! Rust standard library/allocator symbols on `iPadOS`.

pub mod cold_path;
pub mod hot_path;

pub use hot_path::*;

uniffi::setup_scaffolding!();
