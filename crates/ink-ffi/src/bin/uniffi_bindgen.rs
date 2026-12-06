//! Version-locked `uniffi-bindgen` CLI wrapper for generating `Swift` / `Kotlin` cold-path
//! bindings from the compiled `ink-ffi` library.

fn main() {
    uniffi::uniffi_bindgen_main();
}
