#!/usr/bin/env bash
set -euo pipefail

# Build Android arm64-v8a cdylib (libink_ffi.so) with 16 KB ELF PT_LOAD page alignment
# required by Android 15+ / Google Play, and enforce the < 15 MB artifact size gate.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

OUTPUT_DIR="${1:-build/android/jniLibs/arm64-v8a}"
MAX_SO_BYTES=15728640 # 15 MiB
MIN_PAGE_ALIGN=16384  # 16 KiB (0x4000)

if ! command -v cargo >/dev/null 2>&1; then
    echo "ERROR: required command 'cargo' not found in PATH." >&2
    exit 1
fi

if ! cargo ndk --version >/dev/null 2>&1; then
    echo "ERROR: 'cargo-ndk' is not installed. Run: cargo install cargo-ndk" >&2
    exit 1
fi

find_readelf() {
    if command -v readelf >/dev/null 2>&1; then
        command -v readelf
        return 0
    fi
    if command -v llvm-readelf >/dev/null 2>&1; then
        command -v llvm-readelf
        return 0
    fi
    if [ -n "${ANDROID_NDK_HOME:-}" ]; then
        local candidate
        for candidate in "${ANDROID_NDK_HOME}"/toolchains/llvm/prebuilt/*/bin/llvm-readelf; do
            if [ -x "${candidate}" ]; then
                printf '%s\n' "${candidate}"
                return 0
            fi
        done
    fi
    return 1
}

READELF_BIN="$(find_readelf || true)"
if [ -z "${READELF_BIN}" ]; then
    echo "ERROR: neither 'readelf' nor 'llvm-readelf' was found in PATH or ANDROID_NDK_HOME." >&2
    exit 1
fi

echo "==> [1/3] Building Android arm64-v8a cdylib with 16 KB max-page-size linker flag"
PAGE_SIZE_FLAG="-C link-arg=-Wl,-z,max-page-size=16384"
if [ -n "${RUSTFLAGS:-}" ]; then
    export RUSTFLAGS="${RUSTFLAGS} ${PAGE_SIZE_FLAG}"
else
    export RUSTFLAGS="${PAGE_SIZE_FLAG}"
fi

cargo ndk -t arm64-v8a build --locked --release -p ink-ffi

SO_PATH="target/aarch64-linux-android/release/libink_ffi.so"
if [ ! -f "${SO_PATH}" ]; then
    echo "ERROR: expected compiled shared library at ${SO_PATH}" >&2
    exit 1
fi

echo "==> [2/3] Verifying 16 KB (0x4000) ELF PT_LOAD alignment via ${READELF_BIN}"
LOAD_ALIGNS="$("${READELF_BIN}" -lW "${SO_PATH}" | awk '$1 == "LOAD" { print $NF }')"
if [ -z "${LOAD_ALIGNS}" ]; then
    echo "ERROR: no PT_LOAD segments found in ${SO_PATH}" >&2
    exit 1
fi

while IFS= read -r ALIGN_RAW; do
    [ -z "${ALIGN_RAW}" ] && continue
    ALIGN_DEC="$((ALIGN_RAW))"
    echo "  PT_LOAD Align: ${ALIGN_RAW} (${ALIGN_DEC} bytes)"
    if [ "${ALIGN_DEC}" -lt "${MIN_PAGE_ALIGN}" ] || [ "$((ALIGN_DEC % MIN_PAGE_ALIGN))" -ne 0 ]; then
        echo "ERROR: PT_LOAD alignment ${ALIGN_RAW} (${ALIGN_DEC} B) does not satisfy 16 KB (0x4000) alignment!" >&2
        exit 1
    fi
done <<< "${LOAD_ALIGNS}"

echo "==> [3/3] Enforcing < 15 MB size gate & staging jniLibs artifact"
SIZE_BYTES="$(wc -c < "${SO_PATH}" | tr -d '[:space:]')"
echo "  ${SO_PATH} = ${SIZE_BYTES} bytes"
if [ "${SIZE_BYTES}" -gt "${MAX_SO_BYTES}" ]; then
    echo "ERROR: Android shared library ${SO_PATH} (${SIZE_BYTES} B) exceeded 15 MB gate (${MAX_SO_BYTES} B)!" >&2
    exit 1
fi

mkdir -p "${OUTPUT_DIR}"
cp "${SO_PATH}" "${OUTPUT_DIR}/libink_ffi.so"
echo "OK: built and verified ${OUTPUT_DIR}/libink_ffi.so (${SIZE_BYTES} bytes, >= 16 KB PT_LOAD aligned)"
