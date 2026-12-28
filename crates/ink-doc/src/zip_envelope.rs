//! Pure-Rust stored-ZIP (method 0) + IEEE CRC-32 envelope for `.lnote` packages.
//!
//! Provides deterministic `PackageV2 <-> .lnotezip` archival with strict zip-slip,
//! zip-bomb, entry-count, CRC-32, and disk-space guards without extra crate dependencies.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::atomic_io::{ensure_disk_space, sync_dir, write_atomic};
use crate::error::DocError;
use crate::manifest::LnoteManifest;
use crate::packager::LnotePackager;

/// Required free disk space multiplier relative to archive byte size before unpacking.
pub const ZIP_UNPACK_SPACE_MULTIPLIER: f64 = 2.0;

/// Maximum allowed ratio of total uncompressed bytes to archive file size (zip-bomb guard).
pub const MAX_ZIP_EXPANSION_RATIO: u64 = 100;

/// Maximum allowed number of entries in a ZIP envelope.
pub const MAX_ZIP_ENTRIES: usize = 100_000;

const LOCAL_FILE_HEADER_SIG: u32 = 0x0403_4b50;
const CENTRAL_DIR_HEADER_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;

const METHOD_STORED: u16 = 0;
const VERSION_NEEDED_STORED: u16 = 20;
const VERSION_MADE_BY_UNIX: u16 = 0x0314;
const FLAG_UTF8: u16 = 0x0800;
const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
const DOS_DEFAULT_TIME: u16 = 0;
const DOS_DEFAULT_DATE: u16 = 0x0021; // 1980-01-01
const UNIX_REGULAR_FILE_ATTR: u32 = 0o100_644 << 16;

const LOCAL_FILE_HEADER_LEN: usize = 30;
const CENTRAL_DIR_HEADER_LEN: usize = 46;
const EOCD_MIN_LEN: usize = 22;
const MAX_EOCD_COMMENT_LEN: usize = 65_535;

const CRC32_POLY: u32 = 0xEDB8_8320;

const fn build_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ CRC32_POLY;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC32_TABLE: [u32; 256] = build_crc32_table();

/// Computes the standard IEEE 802.3 CRC-32 checksum (polynomial `0xEDB88320`).
#[must_use]
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        let idx = ((crc ^ u32::from(byte)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

/// Builds a raw stored-ZIP (method 0) byte buffer from `(entry_name, payload)` pairs.
///
/// Does not sanitize entry names, enabling unit and security tests to craft zip-slip or
/// malformed test archives cleanly.
#[must_use]
pub fn build_raw_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central_dir = Vec::new();
    let mut count: u16 = 0;

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let Ok(name_len) = u16::try_from(name_bytes.len()) else {
            continue;
        };
        let Ok(data_len) = u32::try_from(data.len()) else {
            continue;
        };
        let Ok(local_offset) = u32::try_from(out.len()) else {
            continue;
        };
        let Some(next_count) = count.checked_add(1) else {
            break;
        };
        count = next_count;

        let crc = crc32_ieee(data);
        append_local_header(&mut out, name_bytes, name_len, crc, data_len, data);
        append_central_dir_header(
            &mut central_dir,
            name_bytes,
            name_len,
            crc,
            data_len,
            local_offset,
        );
    }

    let cd_offset = u32::try_from(out.len()).unwrap_or(u32::MAX);
    let cd_size = u32::try_from(central_dir.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&central_dir);
    append_eocd(&mut out, count, cd_size, cd_offset);
    out
}

/// Exports a validated `.lnote` `packageV2` directory into a deterministic single-file stored-ZIP.
///
/// Verifies `manifest.lnm` (including the `minReader` gate) first, skips `.tmp.` staging files,
/// sorts relative POSIX paths deterministically, and writes `out_zip_path` atomically.
pub fn export_zip_envelope(package_dir: &Path, out_zip_path: &Path) -> Result<u64, DocError> {
    let manifest = LnotePackager::open_manifest(package_dir)?;

    let mut files = Vec::new();
    collect_package_files(package_dir, package_dir, &mut files)?;
    if manifest.encrypted_vault
        && files.iter().any(|(name, data)| {
            name != "manifest.lnm" && name != crate::packager::HEADER && !data.starts_with(b"INKE")
        })
    {
        return Err(DocError::CorruptPackage);
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let entry_refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    let zip_bytes = try_build_zip_bytes(&entry_refs)?;

    let total_size = u64::try_from(zip_bytes.len())
        .map_err(|_| DocError::ZipSecurityViolation("archive size exceeds u64".to_string()))?;

    let space_dir = existing_ancestor(out_zip_path);
    ensure_disk_space(space_dir, total_size)?;

    write_atomic(out_zip_path, &zip_bytes)?;
    Ok(total_size)
}

/// Imports a `.lnote` stored-ZIP envelope into `dest_package_dir` atomically.
///
/// Enforces disk-space guards, zip-slip protection, zip-bomb expansion limits, entry-count
/// limits, duplicate-path rejection, CRC-32 verification, and `manifest.lnm` (`minReader`)
/// validation inside a temporary staging directory before moving into place.
pub fn import_zip_envelope(
    zip_path: &Path,
    dest_package_dir: &Path,
) -> Result<LnoteManifest, DocError> {
    let meta = fs::metadata(zip_path)?;
    if !meta.is_file() {
        return Err(DocError::ZipSecurityViolation(
            "zip source path is not a regular file".to_string(),
        ));
    }

    let archive_size = meta.len();
    let dest_parent = dest_parent_dir(dest_package_dir)?;
    let space_dir = existing_ancestor(dest_parent);
    let required_space = required_unpack_space(archive_size);
    ensure_disk_space(space_dir, required_space)?;

    let zip_bytes = fs::read(zip_path)?;
    let actual_archive_size = u64::try_from(zip_bytes.len())
        .map_err(|_| DocError::ZipSecurityViolation("archive size exceeds u64".to_string()))?;

    let parsed_entries = parse_and_validate_zip(&zip_bytes, actual_archive_size, space_dir)?;

    // Check the source before staging any content, and never replace a vault without a key.
    let entry = parsed_entries
        .iter()
        .find(|e| e.components == ["manifest.lnm"])
        .ok_or(DocError::MissingManifest)?;
    let manifest =
        LnotePackager::parse_manifest(entry.payload, crate::MAX_READABLE_FORMAT_VERSION)?;
    let wrapped = parsed_entries
        .iter()
        .any(|e| e.components == [crate::packager::HEADER]);
    if manifest.encrypted_vault != wrapped {
        return Err(DocError::CorruptPackage);
    }
    if wrapped
        && parsed_entries.iter().any(|e| {
            !e.is_dir
                && e.components != ["manifest.lnm"]
                && e.components != [crate::packager::HEADER]
                && !e.payload.starts_with(b"INKE")
        })
    {
        return Err(DocError::CorruptPackage);
    }
    crate::packager::require_plain(dest_package_dir)?;
    fs::create_dir_all(dest_parent)?;
    let dest_name = dest_package_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            DocError::ZipSecurityViolation("destination package path has no valid name".to_string())
        })?;
    let staging_dir = dest_parent.join(format!(".{dest_name}.staging.{}", ulid::Ulid::new()));
    fs::create_dir_all(&staging_dir)?;
    let mut staging_guard = StagingDirGuard::new(staging_dir.clone());

    for entry in parsed_entries {
        let target_path = join_safe_relative(&staging_dir, &entry.components);
        if entry.is_dir {
            fs::create_dir_all(&target_path)?;
        } else {
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent)?;
            }
            write_atomic(&target_path, entry.payload)?;
        }
    }

    // Validate the extracted package (including the `minReader` forward-compat gate) BEFORE swap.
    let manifest = LnotePackager::open_manifest(&staging_dir)?;

    install_staging_dir(&staging_dir, dest_package_dir, dest_parent)?;
    staging_guard.defuse();
    sync_dir(dest_parent)?;

    Ok(manifest)
}

fn try_build_zip_bytes(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, DocError> {
    if entries.len() > MAX_ZIP_ENTRIES {
        return Err(DocError::ZipSecurityViolation(format!(
            "entry count {} exceeds limit {MAX_ZIP_ENTRIES}",
            entries.len()
        )));
    }
    let entry_count = u16::try_from(entries.len()).map_err(|_| {
        DocError::ZipSecurityViolation(format!(
            "entry count {} exceeds classic ZIP32 limit {}",
            entries.len(),
            u16::MAX
        ))
    })?;

    let mut out = Vec::new();
    let mut central_dir = Vec::new();

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| DocError::ZipSecurityViolation(format!("entry name too long: {name}")))?;
        let data_len = u32::try_from(data.len()).map_err(|_| {
            DocError::ZipSecurityViolation(format!(
                "entry '{name}' exceeds 4 GiB classic ZIP32 limit"
            ))
        })?;
        let local_offset = u32::try_from(out.len()).map_err(|_| {
            DocError::ZipSecurityViolation("archive exceeds 4 GiB classic ZIP32 limit".to_string())
        })?;

        let crc = crc32_ieee(data);
        append_local_header(&mut out, name_bytes, name_len, crc, data_len, data);
        append_central_dir_header(
            &mut central_dir,
            name_bytes,
            name_len,
            crc,
            data_len,
            local_offset,
        );
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| {
        DocError::ZipSecurityViolation(
            "central directory offset exceeds 4 GiB classic ZIP32 limit".to_string(),
        )
    })?;
    let cd_size = u32::try_from(central_dir.len()).map_err(|_| {
        DocError::ZipSecurityViolation(
            "central directory size exceeds 4 GiB classic ZIP32 limit".to_string(),
        )
    })?;

    out.extend_from_slice(&central_dir);
    append_eocd(&mut out, entry_count, cd_size, cd_offset);
    Ok(out)
}

fn append_local_header(
    out: &mut Vec<u8>,
    name_bytes: &[u8],
    name_len: u16,
    crc: u32,
    data_len: u32,
    data: &[u8],
) {
    out.extend_from_slice(&LOCAL_FILE_HEADER_SIG.to_le_bytes());
    out.extend_from_slice(&VERSION_NEEDED_STORED.to_le_bytes());
    out.extend_from_slice(&FLAG_UTF8.to_le_bytes());
    out.extend_from_slice(&METHOD_STORED.to_le_bytes());
    out.extend_from_slice(&DOS_DEFAULT_TIME.to_le_bytes());
    out.extend_from_slice(&DOS_DEFAULT_DATE.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra field length
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(data);
}

fn append_central_dir_header(
    cd: &mut Vec<u8>,
    name_bytes: &[u8],
    name_len: u16,
    crc: u32,
    data_len: u32,
    local_offset: u32,
) {
    cd.extend_from_slice(&CENTRAL_DIR_HEADER_SIG.to_le_bytes());
    cd.extend_from_slice(&VERSION_MADE_BY_UNIX.to_le_bytes());
    cd.extend_from_slice(&VERSION_NEEDED_STORED.to_le_bytes());
    cd.extend_from_slice(&FLAG_UTF8.to_le_bytes());
    cd.extend_from_slice(&METHOD_STORED.to_le_bytes());
    cd.extend_from_slice(&DOS_DEFAULT_TIME.to_le_bytes());
    cd.extend_from_slice(&DOS_DEFAULT_DATE.to_le_bytes());
    cd.extend_from_slice(&crc.to_le_bytes());
    cd.extend_from_slice(&data_len.to_le_bytes());
    cd.extend_from_slice(&data_len.to_le_bytes());
    cd.extend_from_slice(&name_len.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
    cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
    cd.extend_from_slice(&0u16.to_le_bytes()); // disk number start
    cd.extend_from_slice(&0u16.to_le_bytes()); // internal file attributes
    cd.extend_from_slice(&UNIX_REGULAR_FILE_ATTR.to_le_bytes());
    cd.extend_from_slice(&local_offset.to_le_bytes());
    cd.extend_from_slice(name_bytes);
}

fn append_eocd(out: &mut Vec<u8>, entry_count: u16, cd_size: u32, cd_offset: u32) {
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length
}

fn collect_package_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), DocError> {
    let mut dir_entries: Vec<fs::DirEntry> = Vec::new();
    for entry in fs::read_dir(dir)? {
        dir_entries.push(entry?);
    }
    dir_entries.sort_by_key(fs::DirEntry::file_name);

    for entry in dir_entries {
        let path = entry.path();
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            return Err(DocError::ZipSecurityViolation(
                "non-UTF-8 file name in package directory".to_string(),
            ));
        };

        if name_str.contains(".tmp.") || name_str.contains(".staging.") {
            continue;
        }

        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(DocError::ZipSecurityViolation(format!(
                "symlink not allowed in package: {name_str}"
            )));
        }

        if file_type.is_dir() {
            collect_package_files(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path.strip_prefix(root).map_err(|_| {
                DocError::ZipSecurityViolation("failed to compute relative path".to_string())
            })?;
            let posix = relative_to_posix(rel)?;
            let _ = validate_entry_path(&posix)?;
            let bytes = fs::read(&path)?;
            out.push((posix, bytes));
        }
    }
    Ok(())
}

fn relative_to_posix(rel: &Path) -> Result<String, DocError> {
    let mut parts = Vec::new();
    for comp in rel.components() {
        let std::path::Component::Normal(seg) = comp else {
            return Err(DocError::ZipSecurityViolation(
                "unexpected non-normal path component in package".to_string(),
            ));
        };
        let s = seg.to_str().ok_or_else(|| {
            DocError::ZipSecurityViolation("non-UTF-8 path component in package".to_string())
        })?;
        parts.push(s);
    }
    Ok(parts.join("/"))
}

struct ParsedZipEntry<'a> {
    components: Vec<String>,
    is_dir: bool,
    payload: &'a [u8],
}

fn parse_and_validate_zip<'a>(
    zip_bytes: &'a [u8],
    archive_size: u64,
    space_dir: &Path,
) -> Result<Vec<ParsedZipEntry<'a>>, DocError> {
    let eocd = find_eocd(zip_bytes)?;

    if eocd.disk_num != 0 || eocd.cd_start_disk != 0 || eocd.entries_on_disk != eocd.total_entries {
        return Err(DocError::ZipSecurityViolation(
            "multi-disk ZIP archives are not supported".to_string(),
        ));
    }

    let expected_entries = usize::from(eocd.total_entries);
    if expected_entries > MAX_ZIP_ENTRIES {
        return Err(DocError::ZipSecurityViolation(format!(
            "entry count {expected_entries} exceeds MAX_ZIP_ENTRIES ({MAX_ZIP_ENTRIES})"
        )));
    }

    let cd_offset = usize::try_from(eocd.cd_offset).map_err(|_| {
        DocError::ZipSecurityViolation("central directory offset overflow".to_string())
    })?;
    let cd_size = usize::try_from(eocd.cd_size).map_err(|_| {
        DocError::ZipSecurityViolation("central directory size overflow".to_string())
    })?;
    let cd_end = cd_offset.checked_add(cd_size).ok_or_else(|| {
        DocError::ZipSecurityViolation("central directory bounds overflow".to_string())
    })?;
    if cd_end > eocd.offset {
        return Err(DocError::ZipSecurityViolation(
            "central directory extends past EOCD record".to_string(),
        ));
    }

    let max_uncompressed = archive_size.saturating_mul(MAX_ZIP_EXPANSION_RATIO);
    let mut total_uncompressed: u64 = 0;
    let mut seen_paths = HashSet::new();
    let mut parsed = Vec::with_capacity(expected_entries.min(1024));
    let mut cursor = cd_offset;

    while cursor < cd_end {
        if parsed.len() >= MAX_ZIP_ENTRIES {
            return Err(DocError::ZipSecurityViolation(format!(
                "ZIP entry count exceeds MAX_ZIP_ENTRIES ({MAX_ZIP_ENTRIES})"
            )));
        }
        let (entry, next_cursor) = parse_central_dir_entry(
            zip_bytes,
            cursor,
            cd_offset,
            cd_end,
            max_uncompressed,
            &mut total_uncompressed,
            &mut seen_paths,
        )?;
        parsed.push(entry);
        cursor = next_cursor;
    }

    if parsed.len() != expected_entries {
        return Err(DocError::ZipSecurityViolation(format!(
            "central directory entry count mismatch: EOCD says {expected_entries}, found {}",
            parsed.len()
        )));
    }

    // Re-verify disk space against actual total uncompressed bytes.
    ensure_disk_space(space_dir, total_uncompressed)?;

    Ok(parsed)
}

struct CentralDirHeader<'a> {
    raw_name: &'a str,
    crc: u32,
    comp_size: u32,
    uncomp_size: u32,
    local_offset: usize,
    next_cursor: usize,
}

fn read_central_dir_header(
    zip_bytes: &[u8],
    cursor: usize,
    cd_end: usize,
) -> Result<CentralDirHeader<'_>, DocError> {
    let header_end = cursor.checked_add(CENTRAL_DIR_HEADER_LEN).ok_or_else(|| {
        DocError::ZipSecurityViolation("central directory header overflow".to_string())
    })?;
    if header_end > cd_end {
        return Err(DocError::ZipSecurityViolation(
            "truncated central directory header".to_string(),
        ));
    }

    let sig = read_u32_le(zip_bytes, cursor)?;
    if sig != CENTRAL_DIR_HEADER_SIG {
        return Err(DocError::ZipSecurityViolation(format!(
            "invalid central directory signature: {sig:#010x}"
        )));
    }

    let cd_flags = read_u16_le(zip_bytes, cursor + 8)?;
    if (cd_flags & FLAG_ENCRYPTED) != 0 || (cd_flags & FLAG_DATA_DESCRIPTOR) != 0 {
        return Err(DocError::ZipSecurityViolation(
            "encrypted or streaming-descriptor ZIP entries are not supported".to_string(),
        ));
    }

    let cd_method = read_u16_le(zip_bytes, cursor + 10)?;
    if cd_method != METHOD_STORED {
        return Err(DocError::ZipSecurityViolation(format!(
            "unsupported ZIP compression method {cd_method}; only stored (0) is allowed"
        )));
    }

    let crc = read_u32_le(zip_bytes, cursor + 16)?;
    let comp_size = read_u32_le(zip_bytes, cursor + 20)?;
    let uncomp_size = read_u32_le(zip_bytes, cursor + 24)?;
    let name_len = usize::from(read_u16_le(zip_bytes, cursor + 28)?);
    let extra_len = usize::from(read_u16_le(zip_bytes, cursor + 30)?);
    let comment_len = usize::from(read_u16_le(zip_bytes, cursor + 32)?);
    let local_offset = usize::try_from(read_u32_le(zip_bytes, cursor + 42)?)
        .map_err(|_| DocError::ZipSecurityViolation("local header offset overflow".to_string()))?;

    let name_start = header_end;
    let name_end = name_start.checked_add(name_len).ok_or_else(|| {
        DocError::ZipSecurityViolation("central directory filename length overflow".to_string())
    })?;
    let next_cursor = name_end
        .checked_add(extra_len)
        .and_then(|v| v.checked_add(comment_len))
        .ok_or_else(|| {
            DocError::ZipSecurityViolation("central directory entry bounds overflow".to_string())
        })?;
    if next_cursor > cd_end {
        return Err(DocError::ZipSecurityViolation(
            "central directory entry extends past central directory".to_string(),
        ));
    }

    let name_slice = slice_checked(zip_bytes, name_start, name_end)?;
    let raw_name = std::str::from_utf8(name_slice).map_err(|_| {
        DocError::ZipSecurityViolation("ZIP entry filename is not valid UTF-8".to_string())
    })?;

    Ok(CentralDirHeader {
        raw_name,
        crc,
        comp_size,
        uncomp_size,
        local_offset,
        next_cursor,
    })
}

fn parse_central_dir_entry<'a>(
    zip_bytes: &'a [u8],
    cursor: usize,
    cd_offset: usize,
    cd_end: usize,
    max_uncompressed: u64,
    total_uncompressed: &mut u64,
    seen_paths: &mut HashSet<String>,
) -> Result<(ParsedZipEntry<'a>, usize), DocError> {
    let cd = read_central_dir_header(zip_bytes, cursor, cd_end)?;
    let validated = validate_entry_path(cd.raw_name)?;
    let dedup_key = format!(
        "{}:{}",
        if validated.is_dir { "d" } else { "f" },
        validated.normalized.to_ascii_lowercase()
    );
    if !seen_paths.insert(dedup_key) {
        return Err(DocError::ZipSecurityViolation(format!(
            "duplicate ZIP entry path: '{}'",
            validated.normalized
        )));
    }

    // Zip-bomb expansion check BEFORE touching local payload.
    *total_uncompressed = total_uncompressed
        .checked_add(u64::from(cd.uncomp_size))
        .ok_or_else(|| {
            DocError::ZipSecurityViolation("total uncompressed byte count overflow".to_string())
        })?;
    if *total_uncompressed > max_uncompressed {
        return Err(DocError::ZipSecurityViolation(format!(
            "zip-bomb expansion ratio exceeded: {} B > {max_uncompressed} B",
            *total_uncompressed
        )));
    }

    if cd.comp_size != cd.uncomp_size {
        return Err(DocError::ZipSecurityViolation(format!(
            "stored entry '{}' size mismatch: compressed={} uncompressed={}",
            validated.normalized, cd.comp_size, cd.uncomp_size
        )));
    }

    if validated.is_dir && cd.uncomp_size != 0 {
        return Err(DocError::ZipSecurityViolation(format!(
            "directory entry '{}' has non-zero payload size",
            validated.normalized
        )));
    }

    let payload = parse_and_verify_local_entry(
        zip_bytes,
        cd.local_offset,
        cd_offset,
        cd.raw_name,
        cd.crc,
        cd.comp_size,
        cd.uncomp_size,
    )?;

    Ok((
        ParsedZipEntry {
            components: validated.components,
            is_dir: validated.is_dir,
            payload,
        },
        cd.next_cursor,
    ))
}

fn parse_and_verify_local_entry<'a>(
    zip_bytes: &'a [u8],
    local_offset: usize,
    cd_offset: usize,
    expected_name: &str,
    expected_crc: u32,
    expected_comp_size: u32,
    expected_uncomp_size: u32,
) -> Result<&'a [u8], DocError> {
    let header_end = local_offset
        .checked_add(LOCAL_FILE_HEADER_LEN)
        .ok_or_else(|| {
            DocError::ZipSecurityViolation("local file header offset overflow".to_string())
        })?;
    if header_end > cd_offset {
        return Err(DocError::ZipSecurityViolation(
            "local file header extends past central directory".to_string(),
        ));
    }

    let sig = read_u32_le(zip_bytes, local_offset)?;
    if sig != LOCAL_FILE_HEADER_SIG {
        return Err(DocError::ZipSecurityViolation(format!(
            "invalid local file header signature: {sig:#010x}"
        )));
    }

    let lfh_flags = read_u16_le(zip_bytes, local_offset + 6)?;
    if (lfh_flags & FLAG_ENCRYPTED) != 0 || (lfh_flags & FLAG_DATA_DESCRIPTOR) != 0 {
        return Err(DocError::ZipSecurityViolation(
            "unsupported local header flags".to_string(),
        ));
    }

    let lfh_method = read_u16_le(zip_bytes, local_offset + 8)?;
    if lfh_method != METHOD_STORED {
        return Err(DocError::ZipSecurityViolation(format!(
            "local header compression method {lfh_method} is not stored (0)"
        )));
    }

    let lfh_crc = read_u32_le(zip_bytes, local_offset + 14)?;
    let lfh_comp_size = read_u32_le(zip_bytes, local_offset + 18)?;
    let lfh_uncomp_size = read_u32_le(zip_bytes, local_offset + 22)?;
    let lfh_name_len = usize::from(read_u16_le(zip_bytes, local_offset + 26)?);
    let lfh_extra_len = usize::from(read_u16_le(zip_bytes, local_offset + 28)?);

    if lfh_crc != expected_crc
        || lfh_comp_size != expected_comp_size
        || lfh_uncomp_size != expected_uncomp_size
    {
        return Err(DocError::ZipSecurityViolation(format!(
            "local/central header metadata mismatch for '{expected_name}'"
        )));
    }

    let name_start = header_end;
    let name_end = name_start.checked_add(lfh_name_len).ok_or_else(|| {
        DocError::ZipSecurityViolation("local header filename length overflow".to_string())
    })?;
    let data_start = name_end.checked_add(lfh_extra_len).ok_or_else(|| {
        DocError::ZipSecurityViolation("local header extra length overflow".to_string())
    })?;
    let payload_len = usize::try_from(expected_comp_size)
        .map_err(|_| DocError::ZipSecurityViolation("entry payload length overflow".to_string()))?;
    let data_end = data_start.checked_add(payload_len).ok_or_else(|| {
        DocError::ZipSecurityViolation("entry payload bounds overflow".to_string())
    })?;

    if data_end > cd_offset {
        return Err(DocError::ZipSecurityViolation(format!(
            "entry '{expected_name}' payload extends past central directory"
        )));
    }

    let lfh_name = slice_checked(zip_bytes, name_start, name_end)?;
    if lfh_name != expected_name.as_bytes() {
        return Err(DocError::ZipSecurityViolation(format!(
            "local/central header filename mismatch for '{expected_name}'"
        )));
    }

    let payload = slice_checked(zip_bytes, data_start, data_end)?;
    let actual_crc = crc32_ieee(payload);
    if actual_crc != expected_crc {
        return Err(DocError::ZipSecurityViolation(format!(
            "CRC-32 mismatch for '{expected_name}': expected {expected_crc:#010x}, got {actual_crc:#010x}"
        )));
    }

    Ok(payload)
}

struct EocdRecord {
    offset: usize,
    disk_num: u16,
    cd_start_disk: u16,
    entries_on_disk: u16,
    total_entries: u16,
    cd_size: u32,
    cd_offset: u32,
}

fn find_eocd(zip_bytes: &[u8]) -> Result<EocdRecord, DocError> {
    if zip_bytes.len() < EOCD_MIN_LEN {
        return Err(DocError::ZipSecurityViolation(
            "archive truncated: smaller than ZIP EOCD record".to_string(),
        ));
    }

    let max_start = zip_bytes.len() - EOCD_MIN_LEN;
    let min_start = zip_bytes
        .len()
        .saturating_sub(EOCD_MIN_LEN + MAX_EOCD_COMMENT_LEN);

    for offset in (min_start..=max_start).rev() {
        if read_u32_le(zip_bytes, offset)? == EOCD_SIG {
            let comment_len = usize::from(read_u16_le(zip_bytes, offset + 20)?);
            if offset + EOCD_MIN_LEN + comment_len == zip_bytes.len() {
                return Ok(EocdRecord {
                    offset,
                    disk_num: read_u16_le(zip_bytes, offset + 4)?,
                    cd_start_disk: read_u16_le(zip_bytes, offset + 6)?,
                    entries_on_disk: read_u16_le(zip_bytes, offset + 8)?,
                    total_entries: read_u16_le(zip_bytes, offset + 10)?,
                    cd_size: read_u32_le(zip_bytes, offset + 12)?,
                    cd_offset: read_u32_le(zip_bytes, offset + 16)?,
                });
            }
        }
    }

    Err(DocError::ZipSecurityViolation(
        "missing or malformed ZIP End-of-Central-Directory record".to_string(),
    ))
}

#[derive(Debug)]
struct ValidatedPath {
    normalized: String,
    components: Vec<String>,
    is_dir: bool,
}

fn validate_entry_path(raw: &str) -> Result<ValidatedPath, DocError> {
    if raw.is_empty() {
        return Err(DocError::ZipSecurityViolation(
            "empty ZIP entry path".to_string(),
        ));
    }

    if raw.bytes().any(|b| b == 0) || raw.chars().any(char::is_control) {
        return Err(DocError::ZipSecurityViolation(
            "ZIP entry path contains NUL or control character".to_string(),
        ));
    }

    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(DocError::ZipSecurityViolation(format!(
            "absolute ZIP entry path rejected: '{raw}'"
        )));
    }

    if raw.contains('\\') {
        return Err(DocError::ZipSecurityViolation(format!(
            "backslash in ZIP entry path rejected: '{raw}'"
        )));
    }

    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(DocError::ZipSecurityViolation(format!(
            "Windows drive prefix in ZIP entry path rejected: '{raw}'"
        )));
    }

    let is_dir = raw.ends_with('/');
    let trimmed = if is_dir {
        raw.strip_suffix('/').unwrap_or(raw)
    } else {
        raw
    };
    if trimmed.is_empty() {
        return Err(DocError::ZipSecurityViolation(format!(
            "root-only ZIP entry path rejected: '{raw}'"
        )));
    }

    let mut components = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(DocError::ZipSecurityViolation(format!(
                "path traversal or non-canonical component in ZIP entry: '{raw}'"
            )));
        }
        if segment.contains(':') {
            return Err(DocError::ZipSecurityViolation(format!(
                "colon in ZIP entry path component rejected: '{raw}'"
            )));
        }
        components.push(segment.to_string());
    }

    Ok(ValidatedPath {
        normalized: components.join("/"),
        components,
        is_dir,
    })
}

fn join_safe_relative(root: &Path, components: &[String]) -> PathBuf {
    let mut path = root.to_path_buf();
    for comp in components {
        path.push(comp);
    }
    path
}

fn read_u16_le(buf: &[u8], offset: usize) -> Result<u16, DocError> {
    let slice = slice_checked(buf, offset, offset.saturating_add(2))?;
    let bytes: [u8; 2] = slice.try_into().map_err(|_| {
        DocError::ZipSecurityViolation("truncated u16 field in ZIP header".to_string())
    })?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32, DocError> {
    let slice = slice_checked(buf, offset, offset.saturating_add(4))?;
    let bytes: [u8; 4] = slice.try_into().map_err(|_| {
        DocError::ZipSecurityViolation("truncated u32 field in ZIP header".to_string())
    })?;
    Ok(u32::from_le_bytes(bytes))
}

fn slice_checked(buf: &[u8], start: usize, end: usize) -> Result<&[u8], DocError> {
    buf.get(start..end).ok_or_else(|| {
        DocError::ZipSecurityViolation("unexpected end of ZIP archive data".to_string())
    })
}

fn required_unpack_space(archive_size: u64) -> u64 {
    let scaled = (archive_size as f64) * ZIP_UNPACK_SPACE_MULTIPLIER;
    let float_est = if scaled.is_finite() && scaled >= 0.0 {
        scaled.ceil() as u64
    } else {
        u64::MAX
    };
    float_est.max(archive_size.saturating_mul(2))
}

fn dest_parent_dir(dest_package_dir: &Path) -> Result<&Path, DocError> {
    let parent = dest_package_dir.parent().ok_or_else(|| {
        DocError::ZipSecurityViolation(
            "destination package path has no parent directory".to_string(),
        )
    })?;
    if parent.as_os_str().is_empty() {
        Ok(Path::new("."))
    } else {
        Ok(parent)
    }
}

fn existing_ancestor(path: &Path) -> &Path {
    let mut current = Some(path);
    while let Some(dir) = current {
        if !dir.as_os_str().is_empty() && dir.exists() {
            return dir;
        }
        current = dir.parent();
    }
    Path::new(".")
}

fn install_staging_dir(
    staging_dir: &Path,
    dest_package_dir: &Path,
    dest_parent: &Path,
) -> Result<(), DocError> {
    if !dest_package_dir.exists() {
        fs::rename(staging_dir, dest_package_dir)?;
        return Ok(());
    }

    let dest_name = dest_package_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("package");
    let backup_dir = dest_parent.join(format!(".{dest_name}.backup.{}", ulid::Ulid::new()));

    fs::rename(dest_package_dir, &backup_dir)?;
    if let Err(err) = fs::rename(staging_dir, dest_package_dir) {
        let _ = fs::rename(&backup_dir, dest_package_dir);
        return Err(DocError::Io(err));
    }
    let _ = fs::remove_dir_all(&backup_dir);
    Ok(())
}

struct StagingDirGuard {
    path: PathBuf,
    armed: bool,
}

impl StagingDirGuard {
    const fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn defuse(&mut self) {
        self.armed = false;
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_ieee_matches_standard_check_value() {
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn validate_entry_path_blocks_all_traversal_and_unsafe_variants() {
        for bad in [
            "",
            "/",
            "/etc/passwd",
            "\\windows\\system32",
            "../../evil.txt",
            "pages/../../evil.txt",
            "pages/../manifest.lnm",
            "./manifest.lnm",
            "pages//a.lpage",
            "C:evil.txt",
            "C:/evil.txt",
            "pages/foo:stream",
            "pages/a\0b.lpage",
            "pages/a\nb.lpage",
            "pages\\a.lpage",
        ] {
            let res = validate_entry_path(bad);
            assert!(
                matches!(res, Err(DocError::ZipSecurityViolation(_))),
                "expected ZipSecurityViolation for '{bad}', got {res:?}"
            );
        }

        let ok = validate_entry_path("pages/p01J.v1.lpage").expect("valid relative path");
        assert_eq!(ok.normalized, "pages/p01J.v1.lpage");
        assert!(!ok.is_dir);
        assert_eq!(ok.components, vec!["pages", "p01J.v1.lpage"]);
    }

    #[test]
    fn raw_zip_roundtrip_and_crc_tamper_detection() {
        let mut bytes =
            build_raw_zip_bytes(&[("manifest.lnm", b"{}"), ("pages/a.lpage", b"hello")]);
        let temp = tempfile::tempdir().expect("tempdir");
        let parsed = parse_and_validate_zip(&bytes, bytes.len() as u64, temp.path())
            .expect("valid zip should parse");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].payload, b"hello");

        // Flip 1 bit in "hello" payload inside the archive.
        let pos = bytes
            .windows(5)
            .position(|w| w == b"hello")
            .expect("payload should be present in stored zip");
        bytes[pos] ^= 0x01;
        let err = parse_and_validate_zip(&bytes, bytes.len() as u64, temp.path());
        assert!(matches!(err, Err(DocError::ZipSecurityViolation(_))));
    }

    #[test]
    fn duplicate_paths_are_rejected_case_insensitively() {
        let bytes = build_raw_zip_bytes(&[("manifest.lnm", b"{}"), ("Manifest.lnm", b"{}")]);
        let temp = tempfile::tempdir().expect("tempdir");
        let err = parse_and_validate_zip(&bytes, bytes.len() as u64, temp.path());
        assert!(matches!(err, Err(DocError::ZipSecurityViolation(_))));
    }
}
