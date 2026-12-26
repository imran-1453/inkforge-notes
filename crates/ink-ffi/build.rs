//! Pure-`std` Cargo build script for `ink-ffi`.
//!
//! Tracks C-ABI header inputs via `cargo:rerun-if-changed` and optionally invokes `cbindgen`
//! from `PATH` when `INK_FFI_GENERATE_HEADER` is set. Offline, Windows, Linux, and iOS builds
//! without `INK_FFI_GENERATE_HEADER` (or without `cbindgen` installed) never fail.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![warn(missing_docs)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const WATCHED_FILES: &[&str] = &[
    "cbindgen.toml",
    "module.modulemap",
    "src/hot_path.rs",
    "src/guard.rs",
    "src/packing.rs",
    "src/android_jni.rs",
    "../ink-contracts/src/lib.rs",
];

fn main() {
    for path in WATCHED_FILES {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=INK_FFI_GENERATE_HEADER");
    println!("cargo:rerun-if-env-changed=INK_FFI_HEADER_OUT");

    if env::var_os("INK_FFI_GENERATE_HEADER").is_none() {
        return;
    }

    let Some(cbindgen_bin) = find_cbindgen_on_path() else {
        println!(
            "cargo:warning=INK_FFI_GENERATE_HEADER is set, but `cbindgen` was not found on PATH; \
             skipping ink_core.h generation."
        );
        return;
    };

    let Some(manifest_dir) = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from) else {
        println!("cargo:warning=CARGO_MANIFEST_DIR is unset; skipping ink_core.h generation.");
        return;
    };
    let Some(out_dir) = env::var_os("OUT_DIR").map(PathBuf::from) else {
        println!("cargo:warning=OUT_DIR is unset; skipping ink_core.h generation.");
        return;
    };

    let config_path = manifest_dir.join("cbindgen.toml");
    let out_header = out_dir.join("ink_core.h");

    match Command::new(&cbindgen_bin)
        .current_dir(&manifest_dir)
        .arg("--config")
        .arg(&config_path)
        .arg("--crate")
        .arg("ink-ffi")
        .arg("--output")
        .arg(&out_header)
        .status()
    {
        Ok(status) if status.success() => {
            copy_optional_header_output(&out_header);
        }
        Ok(status) => {
            println!(
                "cargo:warning=cbindgen exited with {status}; skipping ink_core.h generation."
            );
        }
        Err(err) => {
            println!(
                "cargo:warning=failed to run cbindgen ({err}); skipping ink_core.h generation."
            );
        }
    }
}

fn find_cbindgen_on_path() -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let binary_name = format!("cbindgen{}", env::consts::EXE_SUFFIX);
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(&binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn copy_optional_header_output(generated_header: &Path) {
    let Some(extra_out) = env::var_os("INK_FFI_HEADER_OUT") else {
        return;
    };
    if extra_out.is_empty() {
        return;
    }

    let extra_path = PathBuf::from(extra_out);
    if let Some(parent) = extra_path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = fs::create_dir_all(parent) {
                println!(
                    "cargo:warning=failed to create directory `{}` for INK_FFI_HEADER_OUT ({err}); \
                     skipping header copy.",
                    parent.display()
                );
                return;
            }
        }
    }

    if let Err(err) = fs::copy(generated_header, &extra_path) {
        println!(
            "cargo:warning=failed to copy generated ink_core.h to `{}` ({err}).",
            extra_path.display()
        );
    }
}
