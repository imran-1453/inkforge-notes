#!/usr/bin/env bash
set -euo pipefail

# Build InkCore.xcframework (aarch64-apple-ios + aarch64-apple-ios-sim)
# and UniFFI Swift cold-path bindings for InkForge Notes.
# Mirrors .github/workflows/ios-xcframework.yml so local macOS builds and CI stay 100% identical.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"

OUTPUT_XCFRAMEWORK="${1:-apple/Frameworks/InkCore.xcframework}"
MAX_SLICE_BYTES=15728640 # 15 MiB

require_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "ERROR: required command '$1' not found in PATH." >&2
        exit 1
    fi
}

require_cmd cargo
require_cmd rustup
require_cmd cbindgen
require_cmd xcrun
require_cmd xcodebuild
require_cmd clang

for TARGET in aarch64-apple-ios aarch64-apple-ios-sim; do
    if ! rustup target list --installed | grep -qx "${TARGET}"; then
        echo "ERROR: Rust target '${TARGET}' is not installed. Run: rustup target add ${TARGET}" >&2
        exit 1
    fi
done

echo "==> [1/5] Building host dylib & generating UniFFI Swift cold-path bindings"
mkdir -p build/uniffi apple/Generated
cargo build --locked -p ink-ffi --release

HOST_DYLIB="target/release/libink_ffi.dylib"
if [ ! -f "${HOST_DYLIB}" ]; then
    echo "ERROR: expected host dylib at ${HOST_DYLIB}" >&2
    exit 1
fi

cargo run --locked -p ink-ffi --features bindgen-cli --bin uniffi-bindgen -- \
    generate \
    --library "${HOST_DYLIB}" \
    --language swift \
    --out-dir build/uniffi
cp build/uniffi/ink_ffi.swift apple/Generated/ink_ffi.swift

echo "==> [2/5] Building libink_ffi.a staticlib slices (iPadOS device + Apple Silicon Simulator)"
# Use `--crate-type staticlib` via `cargo rustc` because `ink-ffi` also declares `rlib`,
# which otherwise disables `lto = "fat"` and embeds `.llvmbc` bitcode in `libink_ffi.a`.
cargo rustc --locked -p ink-ffi --release --lib --crate-type staticlib --target aarch64-apple-ios
cargo rustc --locked -p ink-ffi --release --lib --crate-type staticlib --target aarch64-apple-ios-sim

echo "==> [3/5] Stripping debug symbols & enforcing < 15 MB per-slice size gate"
for SLICE in \
    target/aarch64-apple-ios/release/libink_ffi.a \
    target/aarch64-apple-ios-sim/release/libink_ffi.a; do
    if [ ! -f "${SLICE}" ]; then
        echo "ERROR: missing staticlib slice ${SLICE}" >&2
        exit 1
    fi
    BEFORE_BYTES="$(wc -c < "${SLICE}" | tr -d '[:space:]')"
    xcrun strip -S "${SLICE}"
    AFTER_BYTES="$(wc -c < "${SLICE}" | tr -d '[:space:]')"
    echo "  ${SLICE}: ${BEFORE_BYTES} -> ${AFTER_BYTES} bytes"
    if [ "${AFTER_BYTES}" -gt "${MAX_SLICE_BYTES}" ]; then
        echo "ERROR: iOS static library ${SLICE} (${AFTER_BYTES} B) exceeded 15 MB gate (${MAX_SLICE_BYTES} B)!" >&2
        exit 1
    fi
done

echo "==> [4/5] Generating ink_core.h, verifying C11 syntax & writing combined module.modulemap"
mkdir -p build/include
cbindgen --config crates/ink-ffi/cbindgen.toml \
    --crate ink-ffi \
    --output build/include/ink_core.h

clang -fsyntax-only -std=c11 -x c build/include/ink_core.h

if [ ! -f build/uniffi/ink_ffiFFI.h ]; then
    echo "ERROR: expected UniFFI C header at build/uniffi/ink_ffiFFI.h" >&2
    exit 1
fi
cp build/uniffi/ink_ffiFFI.h build/include/ink_ffiFFI.h

cat <<'EOF' > build/include/module.modulemap
module InkCoreFFI {
    header "ink_core.h"
    export *
}

module ink_ffiFFI {
    header "ink_ffiFFI.h"
    export *
}
EOF

echo "==> [5/5] Packaging ${OUTPUT_XCFRAMEWORK}"
mkdir -p "$(dirname "${OUTPUT_XCFRAMEWORK}")"
rm -rf "${OUTPUT_XCFRAMEWORK}"
xcodebuild -create-xcframework \
    -library target/aarch64-apple-ios/release/libink_ffi.a \
    -headers build/include \
    -library target/aarch64-apple-ios-sim/release/libink_ffi.a \
    -headers build/include \
    -output "${OUTPUT_XCFRAMEWORK}"

test -f "${OUTPUT_XCFRAMEWORK}/ios-arm64/libink_ffi.a"
test -f "${OUTPUT_XCFRAMEWORK}/ios-arm64-simulator/libink_ffi.a"
clang -fsyntax-only -std=c11 -x c "${OUTPUT_XCFRAMEWORK}/ios-arm64/Headers/ink_core.h"

echo "OK: packaged ${OUTPUT_XCFRAMEWORK}"
du -sh "${OUTPUT_XCFRAMEWORK}"
