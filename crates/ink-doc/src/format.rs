//! On-disk format detection for `.lnote` directories, `ZIP` envelopes, and `.icloud` placeholders.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const ZIP_LOCAL_FILE_HEADER_MAGIC: [u8; 4] = *b"PK\x03\x04";
const ZIP_EMPTY_ARCHIVE_MAGIC: [u8; 4] = *b"PK\x05\x06";
const ICLOUD_SUFFIX: &str = ".icloud";

/// Detected on-disk representation of a `.lnote` path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDiskFormat {
    /// Directory package containing `manifest.lnm`.
    PackageV2,
    /// Single-file `ZIP` sharing envelope (`.lnotezip` / `.lnote`).
    ZipEnvelope,
    /// Evicted `iCloud` placeholder file (`.icloud`) that must be downloaded before opening.
    NotDownloaded,
    /// Path does not exist or does not match any recognized container format.
    MissingOrInvalid,
}

/// Inspects `path` to determine whether it is a `PackageV2` directory, a `ZipEnvelope` file,
/// an evicted `.icloud` placeholder, or missing/invalid.
#[must_use]
pub fn detect_format(path: &Path) -> OnDiskFormat {
    if path.is_dir() {
        if path.join("manifest.lnm").is_file() {
            return OnDiskFormat::PackageV2;
        }
        if path.join(".manifest.lnm.icloud").is_file() {
            return OnDiskFormat::NotDownloaded;
        }
        return OnDiskFormat::MissingOrInvalid;
    }

    if path.is_file() {
        if is_icloud_placeholder_name(path) {
            return OnDiskFormat::NotDownloaded;
        }
        if has_zip_magic(path) {
            return OnDiskFormat::ZipEnvelope;
        }
        return OnDiskFormat::MissingOrInvalid;
    }

    if has_icloud_sibling(path) {
        return OnDiskFormat::NotDownloaded;
    }

    OnDiskFormat::MissingOrInvalid
}

fn is_icloud_placeholder_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower.ends_with(ICLOUD_SUFFIX) && lower.len() > ICLOUD_SUFFIX.len()
}

fn has_icloud_sibling(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    if name.is_empty() || is_icloud_placeholder_name(path) {
        return false;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{name}{ICLOUD_SUFFIX}")).is_file()
        || parent.join(format!("{name}{ICLOUD_SUFFIX}")).is_file()
}

fn has_zip_magic(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }
    magic == ZIP_LOCAL_FILE_HEADER_MAGIC || magic == ZIP_EMPTY_ARCHIVE_MAGIC
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::{detect_format, OnDiskFormat};

    #[test]
    fn detects_package_v2_directory_with_manifest() {
        let tmp = tempdir().expect("tempdir");
        let pkg = tmp.path().join("Lecture.lnote");
        fs::create_dir_all(&pkg).expect("create package dir");
        fs::write(pkg.join("manifest.lnm"), b"{}").expect("write manifest");

        assert_eq!(detect_format(&pkg), OnDiskFormat::PackageV2);
    }

    #[test]
    fn directory_without_manifest_is_missing_or_invalid() {
        let tmp = tempdir().expect("tempdir");
        let pkg = tmp.path().join("Empty.lnote");
        fs::create_dir_all(&pkg).expect("create empty dir");

        assert_eq!(detect_format(&pkg), OnDiskFormat::MissingOrInvalid);
    }

    #[test]
    fn detects_zip_envelope_by_magic_bytes() {
        let tmp = tempdir().expect("tempdir");

        let zip_local = tmp.path().join("note.lnotezip");
        fs::write(&zip_local, b"PK\x03\x04rest-of-zip").expect("write zip");
        assert_eq!(detect_format(&zip_local), OnDiskFormat::ZipEnvelope);

        let zip_empty = tmp.path().join("empty.lnotezip");
        fs::write(&zip_empty, b"PK\x05\x06\x00\x00").expect("write empty zip");
        assert_eq!(detect_format(&zip_empty), OnDiskFormat::ZipEnvelope);
    }

    #[test]
    fn detects_icloud_placeholder_directly_and_via_sibling() {
        let tmp = tempdir().expect("tempdir");

        let dot_placeholder = tmp.path().join(".Biology.lnote.icloud");
        fs::write(&dot_placeholder, b"bplist00").expect("write placeholder");
        assert_eq!(detect_format(&dot_placeholder), OnDiskFormat::NotDownloaded);
        assert_eq!(
            detect_format(&tmp.path().join("Biology.lnote")),
            OnDiskFormat::NotDownloaded
        );

        let plain_placeholder = tmp.path().join("Chemistry.lnote.icloud");
        fs::write(&plain_placeholder, b"bplist00").expect("write plain placeholder");
        assert_eq!(
            detect_format(&plain_placeholder),
            OnDiskFormat::NotDownloaded
        );
        assert_eq!(
            detect_format(&tmp.path().join("Chemistry.lnote")),
            OnDiskFormat::NotDownloaded
        );
    }

    #[test]
    fn detects_evicted_manifest_inside_package_directory() {
        let tmp = tempdir().expect("tempdir");
        let pkg = tmp.path().join("CloudNote.lnote");
        fs::create_dir_all(&pkg).expect("create package dir");
        fs::write(pkg.join(".manifest.lnm.icloud"), b"bplist00").expect("write placeholder");

        assert_eq!(detect_format(&pkg), OnDiskFormat::NotDownloaded);
    }

    #[test]
    fn rejects_non_zip_regular_file_and_missing_path() {
        let tmp = tempdir().expect("tempdir");

        let random_file = tmp.path().join("not_a_zip.lnote");
        fs::write(&random_file, b"HELLO").expect("write plain file");
        assert_eq!(detect_format(&random_file), OnDiskFormat::MissingOrInvalid);

        let short_file = tmp.path().join("tiny.lnote");
        fs::write(&short_file, b"PK").expect("write short file");
        assert_eq!(detect_format(&short_file), OnDiskFormat::MissingOrInvalid);

        assert_eq!(
            detect_format(&tmp.path().join("does_not_exist.lnote")),
            OnDiskFormat::MissingOrInvalid
        );
    }
}
