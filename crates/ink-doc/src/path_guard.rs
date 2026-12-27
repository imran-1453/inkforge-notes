//! Keeps package I/O inside the package: links and reparse points are never followed.
//!
//! A `.lnote` directory can come from another machine. If `pages/` were a junction to some other
//! folder, reading would leak that folder and cleaning up old generations would delete files in it.

use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::path::Path;

use crate::error::DocError;

/// Subdirectories of a package that the packager reads, writes or cleans.
const PACKAGE_DIRS: [&str; 4] = ["chunks", "pages", "pdfs", "audio"];

/// Looks at `path` itself without following it. Returns `None` if nothing is there and
/// [`DocError::UnsafePath`] if it is a symlink, a junction or any other reparse point.
pub fn metadata_without_links(path: &Path) -> Result<Option<Metadata>, DocError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(DocError::Io(err)),
    };
    if is_link(&meta) {
        return Err(DocError::UnsafePath(format!(
            "link or reparse point at '{}'",
            path.display()
        )));
    }
    Ok(Some(meta))
}

/// `true` for symlinks and, on Windows, for junctions and every other reparse point.
pub(crate) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Rejects a package whose own directory or one of its subdirectories is a link.
pub(crate) fn check_package_dirs(package_dir: &Path) -> Result<(), DocError> {
    metadata_without_links(package_dir)?;
    for name in PACKAGE_DIRS {
        metadata_without_links(&package_dir.join(name))?;
    }
    Ok(())
}

/// Rejects links at `package_dir` and `package_dir/<name>`.
pub(crate) fn check_package_dir(package_dir: &Path, name: &str) -> Result<(), DocError> {
    metadata_without_links(package_dir)?;
    metadata_without_links(&package_dir.join(name))?;
    Ok(())
}

/// Opens a regular file and returns it with its length, or `None` if there is none.
pub(crate) fn open_file(path: &Path) -> Result<Option<(fs::File, u64)>, DocError> {
    let Some(meta) = metadata_without_links(path)? else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Err(DocError::UnsafePath(format!(
            "'{}' is not a regular file",
            path.display()
        )));
    }
    Ok(Some((fs::File::open(path)?, meta.len())))
}

/// Reads a regular file, or returns `None` if there is none.
pub(crate) fn read_file(path: &Path) -> Result<Option<Vec<u8>>, DocError> {
    let Some((mut file, _)) = open_file(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// `true` if a directory entry is a regular file that cleanup may delete.
pub(crate) fn is_plain_file(entry: &fs::DirEntry) -> io::Result<bool> {
    let meta = entry.metadata()?;
    Ok(meta.is_file() && !is_link(&meta))
}
