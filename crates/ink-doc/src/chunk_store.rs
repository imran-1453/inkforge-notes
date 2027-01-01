//! Content-addressed Zstd chunk store (`chunks/<sha256>.zst`), deduplicated PDF blob store
//! (`pdfs/<sha256>.pdf`), and unreferenced-blob garbage collection.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::atomic_io;
use crate::error::DocError;
use crate::manifest::{is_valid_sha256_hex, Sha256Hex};
use crate::path_guard;

/// Zstd compression level tuned for fast decompression (`> 400 MB/s`) and strong compression.
pub const ZSTD_COMPRESSION_LEVEL: i32 = 3;

/// Hard upper bound (64 MiB) on the decompressed size of any single content-addressed chunk
/// to defend against Zstd decompression bombs (`CONTRACTS.md` §5.4).
pub const MAX_DECOMPRESSED_CHUNK_BYTES: usize = 64 * 1024 * 1024;

/// Largest `.zst` file a chunk of [`MAX_DECOMPRESSED_CHUNK_BYTES`] can become (`ZSTD_compressBound`
/// plus frame overhead). Anything bigger is damaged or hostile and is not read.
pub(crate) const MAX_COMPRESSED_CHUNK_BYTES: u64 =
    (MAX_DECOMPRESSED_CHUNK_BYTES + (MAX_DECOMPRESSED_CHUNK_BYTES >> 8) + 1024) as u64;

/// Hard upper bound (512 MiB) on any single imported PDF blob (`CONTRACTS.md` §4.5).
pub const MAX_IMPORT_PDF_BYTES: u64 = 512 * 1024 * 1024;

/// Streaming I/O buffer size (64 KiB) used when hashing and copying PDF files.
const PDF_STREAM_BUF_BYTES: usize = 64 * 1024;

/// Computes the canonical lowercase 64-character SHA-256 hex digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> Sha256Hex {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

/// Returns the on-disk path `chunks/<hash>.zst` after validating `hash` as 64 lowercase hex chars.
pub fn chunk_path(package_dir: &Path, hash: &str) -> Result<PathBuf, DocError> {
    if !is_valid_sha256_hex(hash) {
        return Err(DocError::ChunkChecksumMismatch {
            hash: hash.to_owned(),
        });
    }
    Ok(package_dir.join("chunks").join(format!("{hash}.zst")))
}

/// Returns the on-disk path `pdfs/<hash>.pdf` after validating `hash` as 64 lowercase hex chars.
pub fn pdf_path(package_dir: &Path, hash: &str) -> Result<PathBuf, DocError> {
    if !is_valid_sha256_hex(hash) {
        return Err(DocError::MissingPdf(hash.to_owned()));
    }
    Ok(package_dir.join("pdfs").join(format!("{hash}.pdf")))
}

/// Compresses `raw_payload` with Zstd level 3 (with xxHash64 frame checksum) and stores it
/// content-addressed at `chunks/<sha256>.zst`, skipping the write if it is already there intact.
pub fn put_chunk(package_dir: &Path, raw_payload: &[u8]) -> Result<Sha256Hex, DocError> {
    if raw_payload.len() > MAX_DECOMPRESSED_CHUNK_BYTES {
        return Err(DocError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "chunk payload exceeds MAX_DECOMPRESSED_CHUNK_BYTES (64 MiB)",
        )));
    }
    let hash = sha256_hex(raw_payload);
    put_chunk_checked(package_dir, &hash, raw_payload)?;
    Ok(hash)
}

/// Verifies `raw_payload.len() <= MAX_DECOMPRESSED_CHUNK_BYTES` and
/// `sha256_hex(raw_payload) == expected_hash`, compresses with Zstd level 3
/// (`include_checksum(true)`), and writes atomically to `chunks/<expected_hash>.zst`.
///
/// An existing file with that name is kept only if it reads back as `raw_payload`; a damaged one
/// is replaced. Returns once the chunk has been read back from disk.
pub fn put_chunk_checked(
    package_dir: &Path,
    expected_hash: &str,
    raw_payload: &[u8],
) -> Result<(), DocError> {
    if raw_payload.len() > MAX_DECOMPRESSED_CHUNK_BYTES {
        return Err(DocError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "chunk payload exceeds MAX_DECOMPRESSED_CHUNK_BYTES (64 MiB)",
        )));
    }
    if !is_valid_sha256_hex(expected_hash) {
        return Err(DocError::ChunkChecksumMismatch {
            hash: expected_hash.to_owned(),
        });
    }
    let actual_hash = sha256_hex(raw_payload);
    if actual_hash != expected_hash {
        return Err(DocError::ChunkChecksumMismatch {
            hash: expected_hash.to_owned(),
        });
    }

    path_guard::check_package_dir(package_dir, "chunks")?;
    crate::packager::reject_vault_header(package_dir)?;
    let target = chunk_path(package_dir, expected_hash)?;
    if path_guard::metadata_without_links(&target)?.is_some()
        && read_chunk_file(package_dir, expected_hash).is_ok()
    {
        return Ok(());
    }

    let compressed = compress_zstd(raw_payload)?;
    atomic_io::write_atomic(&target, &compressed)?;
    read_chunk_file(package_dir, expected_hash).map(drop)
}

/// Reads and decompresses `chunks/<hash>.zst`, enforcing the size caps and verifying
/// both Zstd xxHash64 frame integrity and the uncompressed SHA-256 digest.
pub fn read_chunk(package_dir: &Path, hash: &str) -> Result<Vec<u8>, DocError> {
    path_guard::check_package_dir(package_dir, "chunks")?;
    crate::packager::reject_vault_header(package_dir)?;
    read_chunk_file(package_dir, hash)
}

fn read_chunk_file(package_dir: &Path, hash: &str) -> Result<Vec<u8>, DocError> {
    let path = chunk_path(package_dir, hash)?;
    let damaged = || DocError::ChunkChecksumMismatch {
        hash: hash.to_owned(),
    };
    let (file, len) =
        path_guard::open_file(&path)?.ok_or_else(|| DocError::MissingChunk(hash.to_owned()))?;
    if len > MAX_COMPRESSED_CHUNK_BYTES {
        return Err(damaged());
    }
    let mut compressed = Vec::new();
    // The file may still grow after the check above.
    file.take(MAX_COMPRESSED_CHUNK_BYTES)
        .read_to_end(&mut compressed)?;

    let decoded = decompress_zstd_capped(&compressed).map_err(|_| damaged())?;
    if sha256_hex(&decoded) != hash {
        return Err(damaged());
    }

    Ok(decoded)
}

fn pdf_matches(file: impl Read, len: u64, hash: &str) -> bool {
    let mut digest = Sha256::new();
    matches!(io::copy(&mut file.take(len.saturating_add(1)), &mut digest), Ok(n) if n == len)
        && format!("{:x}", digest.finalize()) == hash
}

/// Deduplicates raw PDF bytes by SHA-256 under `pdfs/<sha256>.pdf`.
///
/// If the target file matches, returns its hash with zero disk writes
/// (preserving existing mtime and adding 0 bytes of disk growth).
pub fn put_pdf_dedup(package_dir: &Path, pdf_bytes: &[u8]) -> Result<Sha256Hex, DocError> {
    let hash = sha256_hex(pdf_bytes);
    path_guard::check_package_dir(package_dir, "pdfs")?;
    crate::packager::reject_vault_header(package_dir)?;
    let target = package_dir.join("pdfs").join(format!("{hash}.pdf"));
    let matches = match path_guard::open_file(&target) {
        Ok(Some((file, len))) => len == pdf_bytes.len() as u64 && pdf_matches(file, len, &hash),
        Ok(None) | Err(DocError::Io(_)) => false,
        Err(error) => return Err(error),
    };
    if matches {
        return Ok(hash);
    }

    atomic_io::ensure_disk_space(package_dir, pdf_bytes.len() as u64)?;
    atomic_io::write_atomic(&target, pdf_bytes)?;
    Ok(hash)
}

/// Streams a local PDF file into `pdfs/<sha256>.pdf` using a bounded 64 KiB buffer, enforcing
/// size (`1..=MAX_IMPORT_PDF_BYTES`), `%PDF-` header presence, symlink rejection, and SHA-256
/// deduplication.
///
/// The caller's `source_path` is read-only and never modified or removed.
pub fn put_pdf_from_file_dedup(
    package_dir: &Path,
    source_path: &Path,
) -> Result<Sha256Hex, DocError> {
    let (mut src, declared_len) = path_guard::open_file(source_path)?.ok_or_else(|| {
        DocError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!("PDF source file not found: '{}'", source_path.display()),
        ))
    })?;
    if declared_len == 0 || declared_len > MAX_IMPORT_PDF_BYTES {
        return Err(DocError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("PDF source size {declared_len} bytes is outside 1..={MAX_IMPORT_PDF_BYTES}"),
        )));
    }

    path_guard::check_package_dir(package_dir, "pdfs")?;
    crate::packager::reject_vault_header(package_dir)?;
    atomic_io::ensure_disk_space(package_dir, declared_len)?;

    let pdfs_dir = package_dir.join("pdfs");
    fs::create_dir_all(&pdfs_dir)?;

    let tmp_path = pdfs_dir.join(format!(".import.pdf.tmp.{}", ulid::Ulid::new()));
    let stream_res: Result<(Sha256Hex, u64), DocError> = (|| {
        let mut dst = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        let mut buf = vec![0u8; PDF_STREAM_BUF_BYTES];
        let mut hasher = Sha256::new();
        let mut header_prefix = Vec::with_capacity(1024);
        let mut total: u64 = 0;

        let mut next_check = 0;
        loop {
            // An open descriptor survives unlink on Unix. The importer revokes its
            // private temporary source on cancellation, so poll by name every MiB.
            if total >= next_check {
                if path_guard::metadata_without_links(source_path)?.is_none() {
                    return Err(DocError::Io(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "PDF import cancelled",
                    )));
                }
                next_check = total + 1024 * 1024;
            }
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            let next_total = total.saturating_add(n as u64);
            if next_total > MAX_IMPORT_PDF_BYTES {
                return Err(DocError::Io(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "PDF source exceeded {MAX_IMPORT_PDF_BYTES} byte limit while streaming"
                    ),
                )));
            }
            let chunk = &buf[..n];
            if header_prefix.len() < 1024 {
                let take = (1024 - header_prefix.len()).min(chunk.len());
                header_prefix.extend_from_slice(&chunk[..take]);
            }
            hasher.update(chunk);
            dst.write_all(chunk)?;
            total = next_total;
        }

        if total != declared_len || !header_prefix.windows(5).any(|w| w == b"%PDF-") {
            return Err(DocError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "source file does not contain a valid %PDF- header",
            )));
        }

        dst.sync_all()?;
        drop(dst);
        let digest = hasher.finalize();
        Ok((format!("{digest:x}"), total))
    })();

    let (hash, streamed_len) = match stream_res {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    let target = pdfs_dir.join(format!("{hash}.pdf"));
    let already_intact = match path_guard::open_file(&target) {
        Ok(Some((file, len))) => len == streamed_len && pdf_matches(file, len, &hash),
        Ok(None) | Err(DocError::Io(_)) => false,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };
    if already_intact {
        let _ = fs::remove_file(&tmp_path);
        return Ok(hash);
    }

    if let Err(err) = fs::rename(&tmp_path, &target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(DocError::Io(err));
    }
    atomic_io::sync_dir(&pdfs_dir)?;
    Ok(hash)
}

/// Verifies that `pdfs/<pdf_hash>.pdf` exists as a plain regular file (no links), stays within
/// `1..=MAX_IMPORT_PDF_BYTES`, and matches its SHA-256 digest by streaming, then returns its path.
pub fn verify_pdf_file(package_dir: &Path, pdf_hash: &str) -> Result<PathBuf, DocError> {
    let target = pdf_path(package_dir, pdf_hash)?;
    path_guard::check_package_dir(package_dir, "pdfs")?;
    crate::packager::reject_vault_header(package_dir)?;
    let (file, len) =
        path_guard::open_file(&target)?.ok_or_else(|| DocError::MissingPdf(pdf_hash.to_owned()))?;
    if len == 0 || len > MAX_IMPORT_PDF_BYTES || !pdf_matches(file, len, pdf_hash) {
        return Err(DocError::ChunkChecksumMismatch {
            hash: pdf_hash.to_owned(),
        });
    }
    Ok(target)
}

/// Removes unreferenced `.zst` files in `chunks/` and `.pdf` files in `pdfs/`.
///
/// Only regular files named `<sha256>.zst` or `<sha256>.pdf` are removed. Returns the total number
/// of removed blob files.
pub fn gc_unreferenced_blobs(
    package_dir: &Path,
    referenced_chunks: &BTreeSet<Sha256Hex>,
    referenced_pdfs: &BTreeSet<Sha256Hex>,
) -> Result<usize, DocError> {
    crate::packager::require_plain(package_dir)?;
    gc_checked(package_dir, referenced_chunks, referenced_pdfs)
}

pub(crate) fn gc_checked(
    package_dir: &Path,
    referenced_chunks: &BTreeSet<Sha256Hex>,
    referenced_pdfs: &BTreeSet<Sha256Hex>,
) -> Result<usize, DocError> {
    path_guard::check_package_dirs(package_dir)?;
    let mut removed = 0usize;
    removed += gc_dir_with_suffix(&package_dir.join("chunks"), ".zst", referenced_chunks)?;
    removed += gc_dir_with_suffix(&package_dir.join("pdfs"), ".pdf", referenced_pdfs)?;
    Ok(removed)
}

fn gc_dir_with_suffix(
    dir: &Path,
    suffix: &str,
    referenced: &BTreeSet<Sha256Hex>,
) -> Result<usize, DocError> {
    if !dir.exists() {
        return Ok(0);
    }

    let mut removed = 0usize;
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let path = entry.path();
        if !path_guard::is_plain_file(&entry)? {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if let Some(stem) = file_name.strip_suffix(suffix) {
            if is_valid_sha256_hex(stem) && !referenced.contains(stem) {
                fs::remove_file(&path)?;
                removed += 1;
            }
        }
    }

    if removed > 0 {
        atomic_io::sync_dir(dir)?;
    }

    Ok(removed)
}

pub(crate) fn compress_zstd(raw_payload: &[u8]) -> Result<Vec<u8>, DocError> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), ZSTD_COMPRESSION_LEVEL)?;
    encoder.include_checksum(true)?;
    encoder.write_all(raw_payload)?;
    let compressed = encoder.finish()?;
    Ok(compressed)
}

pub(crate) fn decompress_zstd_capped(compressed: &[u8]) -> Result<Vec<u8>, io::Error> {
    let decoder = zstd::stream::read::Decoder::new(compressed)?;
    let limit = (MAX_DECOMPRESSED_CHUNK_BYTES as u64).saturating_add(1);
    let mut limited = decoder.take(limit);
    let mut out = Vec::new();
    limited.read_to_end(&mut out)?;
    if out.len() > MAX_DECOMPRESSED_CHUNK_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "decompressed chunk exceeded 64 MiB safety cap",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn sha256_hex_matches_known_empty_and_abc_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn put_and_read_chunk_roundtrip_dedup_and_tamper_detection() {
        let dir = TempDir::new().expect("tempdir");
        let payload = b"stroke-chunk-binary-payload-repeated-repeated-repeated";

        let hash = put_chunk(dir.path(), payload).expect("put_chunk");
        let path = chunk_path(dir.path(), &hash).expect("chunk_path");
        let mtime_before = fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime");

        // Second put with same content must deduplicate without rewriting.
        put_chunk_checked(dir.path(), &hash, payload).expect("dedup put_chunk_checked");
        let mtime_after = fs::metadata(&path)
            .expect("meta")
            .modified()
            .expect("mtime");
        assert_eq!(mtime_before, mtime_after);

        let decoded = read_chunk(dir.path(), &hash).expect("read_chunk");
        assert_eq!(decoded, payload);

        // Flip 1 byte in the compressed chunk -> ChunkChecksumMismatch.
        let mut raw_zst = fs::read(&path).expect("read zst");
        let mid = raw_zst.len() / 2;
        raw_zst[mid] ^= 0xFF;
        fs::write(&path, &raw_zst).expect("corrupt zst");

        let err = read_chunk(dir.path(), &hash).expect_err("tampered chunk must fail");
        assert!(matches!(err, DocError::ChunkChecksumMismatch { .. }));
    }

    #[test]
    fn put_chunk_replaces_a_damaged_file_with_the_same_name() {
        let dir = TempDir::new().expect("tempdir");
        let hash = put_chunk(dir.path(), b"good bytes").expect("put");
        let path = chunk_path(dir.path(), &hash).expect("path");
        let good = fs::read(&path).expect("read");
        for damaged in [&good[..good.len() / 2], b"", b"something else"] {
            fs::write(&path, damaged).expect("damage");
            assert_eq!(put_chunk(dir.path(), b"good bytes").expect("repair"), hash);
            assert_eq!(read_chunk(dir.path(), &hash).expect("read"), b"good bytes");
        }
    }

    #[test]
    fn read_chunk_refuses_an_oversized_file_before_reading_it() {
        let dir = TempDir::new().expect("tempdir");
        let hash = put_chunk(dir.path(), b"small").expect("put");
        let path = chunk_path(dir.path(), &hash).expect("path");
        // Zstd skips this padding frame, so the content alone would still look intact.
        let padding = MAX_COMPRESSED_CHUNK_BYTES as u32;
        let mut bytes = fs::read(&path).expect("read");
        bytes.extend_from_slice(&0x184D_2A50_u32.to_le_bytes());
        bytes.extend_from_slice(&padding.to_le_bytes());
        fs::write(&path, &bytes).expect("write");
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(bytes.len() as u64 + u64::from(padding)))
            .expect("grow");
        assert!(matches!(
            read_chunk(dir.path(), &hash),
            Err(DocError::ChunkChecksumMismatch { .. })
        ));
    }

    #[test]
    fn put_chunk_checked_rejects_mismatched_expected_hash() {
        let dir = TempDir::new().expect("tempdir");
        let wrong_hash = sha256_hex(b"different");
        let err = put_chunk_checked(dir.path(), &wrong_hash, b"actual")
            .expect_err("mismatched hash must fail");
        assert!(matches!(err, DocError::ChunkChecksumMismatch { .. }));
    }

    #[test]
    fn put_chunk_checked_rejects_payload_over_64_mib_without_disk_write() {
        let dir = TempDir::new().expect("tempdir");
        let oversized = vec![0u8; MAX_DECOMPRESSED_CHUNK_BYTES + 1];
        // Even with a valid 64-hex hash string (or any hash), size check must fire first
        // without creating chunks/ or writing any file to disk.
        let dummy_hash = "0".repeat(64);
        let err = put_chunk_checked(dir.path(), &dummy_hash, &oversized)
            .expect_err("payload > 64 MiB must fail");
        match err {
            DocError::Io(io_err) => {
                assert_eq!(io_err.kind(), io::ErrorKind::InvalidInput);
                assert!(
                    io_err.to_string().contains("MAX_DECOMPRESSED_CHUNK_BYTES"),
                    "unexpected error message: {io_err}"
                );
            }
            other => panic!("expected DocError::Io(InvalidInput), got {other:?}"),
        }
        assert!(
            !dir.path().join("chunks").exists(),
            "chunks dir must not be created when size guard rejects write"
        );

        let err2 = put_chunk(dir.path(), &oversized).expect_err("put_chunk > 64 MiB must fail");
        match err2 {
            DocError::Io(io_err) => {
                assert_eq!(io_err.kind(), io::ErrorKind::InvalidInput);
            }
            other => panic!("expected DocError::Io(InvalidInput), got {other:?}"),
        }
        assert!(
            !dir.path().join("chunks").exists(),
            "chunks dir must not be created by put_chunk on oversized payload"
        );
    }

    #[test]
    fn read_chunk_rejects_invalid_hash_and_missing_file() {
        let dir = TempDir::new().expect("tempdir");
        let traversal = read_chunk(dir.path(), "../../etc/passwd");
        assert!(matches!(
            traversal,
            Err(DocError::ChunkChecksumMismatch { .. })
        ));

        let absent_hash = sha256_hex(b"not-written");
        let missing = read_chunk(dir.path(), &absent_hash);
        assert!(matches!(missing, Err(DocError::MissingChunk(_))));
    }

    #[test]
    fn pdf_comparison_stops_after_one_extra_byte() {
        let mut data = &b"abc-extra"[..];
        assert!(!pdf_matches(&mut data, 3, &sha256_hex(b"abc")));
        assert_eq!(data, b"extra");
        assert!(!pdf_matches(std::io::empty(), 3, &sha256_hex(b"abc")));
    }

    #[test]
    fn put_pdf_dedup_and_gc_unreferenced_blobs() {
        let dir = TempDir::new().expect("tempdir");
        let pdf_a = b"%PDF-1.7 sample document A";
        let pdf_b = b"%PDF-1.7 sample document B";

        let hash_a1 = put_pdf_dedup(dir.path(), pdf_a).expect("pdf a1");
        let target = pdf_path(dir.path(), &hash_a1).unwrap();
        fs::write(&target, vec![0; pdf_a.len()]).unwrap();
        let hash_a2 = put_pdf_dedup(dir.path(), pdf_a).expect("pdf a2");
        assert_eq!(hash_a1, hash_a2);
        assert_eq!(fs::read(target).unwrap(), pdf_a);
        let hash_b = put_pdf_dedup(dir.path(), pdf_b).expect("pdf b");

        let chunk_keep = put_chunk(dir.path(), b"keep-me").expect("chunk keep");
        let chunk_orphan = put_chunk(dir.path(), b"orphan-me").expect("chunk orphan");

        let mut ref_chunks = BTreeSet::new();
        ref_chunks.insert(chunk_keep.clone());
        let mut ref_pdfs = BTreeSet::new();
        ref_pdfs.insert(hash_a1.clone());

        let removed =
            gc_unreferenced_blobs(dir.path(), &ref_chunks, &ref_pdfs).expect("gc should succeed");
        assert_eq!(removed, 2);

        assert!(chunk_path(dir.path(), &chunk_keep).expect("p").exists());
        assert!(!chunk_path(dir.path(), &chunk_orphan).expect("p").exists());
        assert!(pdf_path(dir.path(), &hash_a1).expect("p").exists());
        assert!(!pdf_path(dir.path(), &hash_b).expect("p").exists());
    }
}
