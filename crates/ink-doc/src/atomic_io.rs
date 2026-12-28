//! Atomic file persistence, parent-directory durability (`fsync`), and free-disk-space guards.
//!
//! Implements the `temp -> write -> sync_all -> rename -> sync_dir` protocol from
//! `docs/specs/05_document_format_storage_and_undo.md` (`T-024` §4) so target files
//! are never left partially written after a power loss or crash.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::error::DocError;

/// Minimum free disk-space headroom (50 MiB) required beyond the payload size
/// before committing any `.lnote` container write or ZIP unpack.
pub const MIN_FREE_SPACE_FLOOR_BYTES: u64 = 50 * 1024 * 1024;

/// Returns `true` if `file_name` matches the hidden atomic-write temporary naming pattern
/// (`.<filename>.tmp.<ulid>`).
#[must_use]
pub(crate) fn is_temp_file_name(file_name: &str) -> bool {
    file_name.starts_with('.') && file_name.contains(".tmp.")
}

/// Writes `bytes` atomically to `target`.
///
/// Protocol:
/// 1. Ensures `target`'s parent directory exists.
/// 2. Creates a unique temporary file `.<filename>.tmp.<ulid>` in the **same** parent directory
///    so the rename stays on the same filesystem mount.
/// 3. Writes all bytes and calls `File::sync_all()` (`fsync` / `FlushFileBuffers`).
/// 4. Closes the temporary file handle before renaming (required on Windows).
/// 5. Atomically replaces `target` via `std::fs::rename`.
/// 6. Synchronizes the parent directory via [`sync_dir`].
/// 7. On any failure, removes the temporary file so `target` is never half-written.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), DocError> {
    publish(target, bytes, true)
}

/// Publish a fully synced file without replacing an existing one. Where the system offers hard
/// links, this holds even against another process that creates the file at the same time.
pub fn create_atomic(target: &Path, bytes: &[u8]) -> Result<(), DocError> {
    publish(target, bytes, false)
}

fn publish(target: &Path, bytes: &[u8], replace: bool) -> Result<(), DocError> {
    let parent_dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            DocError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "atomic write target must have a valid UTF-8 file name",
            ))
        })?;

    fs::create_dir_all(parent_dir)?;

    let tmp_name = format!(".{file_name}.tmp.{}", ulid::Ulid::new());
    let tmp_path = parent_dir.join(tmp_name);

    let write_res: Result<(), io::Error> = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(DocError::Io(err));
    }

    if !replace {
        let linked = fs::hard_link(&tmp_path, target);
        let exists = fs::symlink_metadata(target).is_ok();
        // Android and some file systems refuse hard links.
        let result = if linked.is_err() && !exists {
            rename_atomic_replace(&tmp_path, target)
        } else {
            linked
        };
        let _ = fs::remove_file(&tmp_path);
        result?;
    } else if let Err(err) = rename_atomic_replace(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(DocError::Io(err));
    }

    sync_dir(parent_dir)?;
    Ok(())
}

/// Renames `tmp_path` over `target`, retrying briefly on transient Windows sharing locks.
fn rename_atomic_replace(tmp_path: &Path, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        const MAX_ATTEMPTS: usize = 3;
        for attempt in 0..MAX_ATTEMPTS {
            match fs::rename(tmp_path, target) {
                Ok(()) => return Ok(()),
                Err(err)
                    if err.kind() == io::ErrorKind::PermissionDenied
                        && attempt + 1 < MAX_ATTEMPTS =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(err) => return Err(err),
            }
        }
        fs::rename(tmp_path, target)
    }

    #[cfg(not(windows))]
    {
        fs::rename(tmp_path, target)
    }
}

/// Flushes directory metadata to stable storage on POSIX platforms (`macOS`, `iOS`, `Linux`,
/// `Android`). On non-Unix platforms (e.g. Windows), directory handles cannot be `fsync`-ed
/// portably through `std::fs::File`, so this is a successful no-op.
pub fn sync_dir(dir: &Path) -> Result<(), DocError> {
    #[cfg(unix)]
    {
        let dir_handle = fs::File::open(dir)?;
        dir_handle.sync_all()?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Returns the number of free bytes available to the current user on the volume containing `path`.
///
/// If `path` does not yet exist on disk, climbs to the nearest existing ancestor directory.
pub fn available_disk_space(path: &Path) -> Result<u64, DocError> {
    let existing_dir = nearest_existing_ancestor(path)?;
    available_disk_space_platform(&existing_dir)
}

/// Verifies that the volume containing `path` has at least
/// `required_bytes + MIN_FREE_SPACE_FLOOR_BYTES` bytes free.
pub fn ensure_disk_space(path: &Path, required_bytes: u64) -> Result<(), DocError> {
    let free_bytes = available_disk_space(path)?;
    ensure_disk_space_with_free(free_bytes, required_bytes)
}

/// Pure, deterministic disk-space guard check against an explicit `free_bytes` value.
///
/// Fails with [`DocError::InsufficientDiskSpace`] when
/// `free_bytes < required_bytes.saturating_add(MIN_FREE_SPACE_FLOOR_BYTES)`.
pub const fn ensure_disk_space_with_free(
    free_bytes: u64,
    required_bytes: u64,
) -> Result<(), DocError> {
    let total_required = required_bytes.saturating_add(MIN_FREE_SPACE_FLOOR_BYTES);
    if free_bytes < total_required {
        return Err(DocError::InsufficientDiskSpace {
            free_bytes,
            required_bytes: total_required,
        });
    }
    Ok(())
}

fn nearest_existing_ancestor(path: &Path) -> Result<PathBuf, DocError> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        if !candidate.as_os_str().is_empty() && candidate.exists() {
            return if candidate.is_dir() {
                Ok(candidate.to_path_buf())
            } else {
                Ok(candidate
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf())
            };
        }
        current = candidate.parent();
    }
    Ok(std::env::current_dir()?)
}

#[cfg(windows)]
fn available_disk_space_platform(existing_dir: &Path) -> Result<u64, DocError> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let wide: Vec<u16> = existing_dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_bytes_available: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut total_free_bytes: u64 = 0;

    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string and all three output pointers
    // point to valid, aligned stack variables for the duration of the Win32 call.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &raw mut free_bytes_available,
            &raw mut total_bytes,
            &raw mut total_free_bytes,
        )
    };
    if ok == 0 {
        return Err(DocError::Io(io::Error::last_os_error()));
    }
    Ok(free_bytes_available)
}

#[cfg(all(target_vendor = "apple", target_pointer_width = "64"))]
fn available_disk_space_platform(existing_dir: &Path) -> Result<u64, DocError> {
    use std::ffi::{c_char, c_int, CString};
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;

    #[repr(C)]
    struct StatVfs {
        f_bsize: usize,
        f_frsize: usize,
        _f_blocks: u32,
        _f_bfree: u32,
        f_bavail: u32,
        _rest: [u64; 16],
    }

    extern "C" {
        fn statvfs(path: *const c_char, buf: *mut StatVfs) -> c_int;
    }

    let c_path = CString::new(existing_dir.as_os_str().as_bytes()).map_err(|_| {
        DocError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains interior NUL byte",
        ))
    })?;
    let mut buf = MaybeUninit::<StatVfs>::zeroed();

    // SAFETY: `c_path` is a valid NUL-terminated C string and `buf` points to writable,
    // zero-initialized storage larger than Apple's 64-bit `struct statvfs`.
    let ret = unsafe { statvfs(c_path.as_ptr(), buf.as_mut_ptr()) };
    if ret != 0 {
        return Err(DocError::Io(io::Error::last_os_error()));
    }

    // SAFETY: `statvfs` returned 0, so the kernel populated the `StatVfs` prefix fields.
    let buf = unsafe { buf.assume_init() };
    let block_size = if buf.f_frsize != 0 {
        buf.f_frsize as u64
    } else {
        buf.f_bsize as u64
    };
    Ok(block_size.saturating_mul(u64::from(buf.f_bavail)))
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    target_pointer_width = "64"
))]
fn available_disk_space_platform(existing_dir: &Path) -> Result<u64, DocError> {
    use std::ffi::{c_char, c_int, CString};
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;

    #[repr(C)]
    struct StatVfs {
        f_bsize: u64,
        f_frsize: u64,
        _f_blocks: u64,
        _f_bfree: u64,
        f_bavail: u64,
        _rest: [u64; 16],
    }

    extern "C" {
        fn statvfs(path: *const c_char, buf: *mut StatVfs) -> c_int;
    }

    let c_path = CString::new(existing_dir.as_os_str().as_bytes()).map_err(|_| {
        DocError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains interior NUL byte",
        ))
    })?;
    let mut buf = MaybeUninit::<StatVfs>::zeroed();

    // SAFETY: `c_path` is a valid NUL-terminated C string and `buf` points to writable,
    // zero-initialized storage larger than 64-bit Linux/Android `struct statvfs`.
    let ret = unsafe { statvfs(c_path.as_ptr(), buf.as_mut_ptr()) };
    if ret != 0 {
        return Err(DocError::Io(io::Error::last_os_error()));
    }

    // SAFETY: `statvfs` returned 0, so the kernel populated the `StatVfs` prefix fields.
    let buf = unsafe { buf.assume_init() };
    let block_size = if buf.f_frsize != 0 {
        buf.f_frsize
    } else {
        buf.f_bsize
    };
    Ok(block_size.saturating_mul(buf.f_bavail))
}

#[cfg(all(
    unix,
    not(all(target_vendor = "apple", target_pointer_width = "64")),
    not(all(
        any(target_os = "linux", target_os = "android"),
        target_pointer_width = "64"
    ))
))]
fn available_disk_space_platform(existing_dir: &Path) -> Result<u64, DocError> {
    let output = std::process::Command::new("df")
        .arg("-kP")
        .arg(existing_dir)
        .output()?;
    if !output.status.success() {
        return Err(DocError::Io(io::Error::other(format!(
            "df -kP failed with status {}",
            output.status
        ))));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_df_kp_available_bytes(&stdout).ok_or_else(|| {
        DocError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "failed to parse available disk space from df -kP output",
        ))
    })
}

#[cfg(not(any(windows, unix)))]
fn available_disk_space_platform(_existing_dir: &Path) -> Result<u64, DocError> {
    Ok(u64::MAX)
}

#[cfg(any(
    test,
    all(
        unix,
        not(all(target_vendor = "apple", target_pointer_width = "64")),
        not(all(
            any(target_os = "linux", target_os = "android"),
            target_pointer_width = "64"
        ))
    )
))]
fn parse_df_kp_available_bytes(stdout: &str) -> Option<u64> {
    let data_line = stdout
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())?;
    let tokens: Vec<&str> = data_line.split_whitespace().collect();
    for (idx, token) in tokens.iter().enumerate() {
        if let Some(pct) = token.strip_suffix('%') {
            if !pct.is_empty() && pct.bytes().all(|b| b.is_ascii_digit()) {
                if let Some(avail_tok) = idx.checked_sub(1).and_then(|i| tokens.get(i)) {
                    if let Ok(avail_kib) = avail_tok.parse::<u64>() {
                        return Some(avail_kib.saturating_mul(1024));
                    }
                }
            }
        }
    }
    // Fallback for synthetic filesystems whose capacity column is `-`.
    tokens
        .get(3)
        .and_then(|tok| tok.parse::<u64>().ok())
        .map(|kib| kib.saturating_mul(1024))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn write_atomic_creates_and_replaces_existing_file_without_leaving_tmps() {
        let dir = TempDir::new().expect("tempdir should create");
        let target = dir.path().join("nested").join("manifest.lnm");

        write_atomic(&target, b"first version").expect("initial atomic write should succeed");
        assert_eq!(fs::read(&target).expect("read v1"), b"first version");

        write_atomic(&target, b"second version payload")
            .expect("replacement atomic write should succeed");
        assert_eq!(
            fs::read(&target).expect("read v2"),
            b"second version payload"
        );

        let leftovers: Vec<_> = fs::read_dir(dir.path().join("nested"))
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_str().is_some_and(is_temp_file_name))
            .collect();
        assert!(leftovers.is_empty(), "no .tmp.* leftovers should remain");
    }

    #[test]
    fn available_disk_space_returns_nonzero_for_tempdir_and_nonexistent_child() {
        let dir = TempDir::new().expect("tempdir should create");
        let free_existing = available_disk_space(dir.path()).expect("disk space query");
        assert!(free_existing > 0);

        let nonexistent_child = dir.path().join("future_pkg.lnote").join("manifest.lnm");
        let free_child = available_disk_space(&nonexistent_child).expect("ancestor query");
        assert!(free_child > 0);
    }

    #[test]
    fn ensure_disk_space_with_free_enforces_50_mib_floor() {
        let exact_floor = MIN_FREE_SPACE_FLOOR_BYTES;
        assert!(ensure_disk_space_with_free(exact_floor, 0).is_ok());

        let err = ensure_disk_space_with_free(exact_floor - 1, 0)
            .expect_err("below 50 MiB floor must fail");
        match err {
            DocError::InsufficientDiskSpace {
                free_bytes,
                required_bytes,
            } => {
                assert_eq!(free_bytes, exact_floor - 1);
                assert_eq!(required_bytes, exact_floor);
            }
            other => panic!("unexpected error variant: {other:?}"),
        }

        let err_with_payload = ensure_disk_space_with_free(exact_floor + 512, 1024)
            .expect_err("payload + 50 MiB floor must be enforced");
        match err_with_payload {
            DocError::InsufficientDiskSpace {
                free_bytes,
                required_bytes,
            } => {
                assert_eq!(free_bytes, exact_floor + 512);
                assert_eq!(required_bytes, exact_floor + 1024);
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn parse_df_kp_handles_linux_and_macos_mountpoints_with_spaces() {
        let macos_sample = "\
Filesystem     1024-blocks      Used Available Capacity Mounted on
/dev/disk3s1s1   971350180  11000000 500000000       3% /Volumes/My External Disk
";
        assert_eq!(
            parse_df_kp_available_bytes(macos_sample),
            Some(500_000_000_u64 * 1024)
        );

        let linux_sample = "\
Filesystem     1024-blocks      Used Available Capacity Mounted on
overlay           80000000  20000000  60000000      25% /
";
        assert_eq!(
            parse_df_kp_available_bytes(linux_sample),
            Some(60_000_000_u64 * 1024)
        );
    }
}
