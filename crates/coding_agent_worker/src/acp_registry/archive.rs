//! Safe archive extraction for ACP Registry binary distributions.
//!
//! Validates every archive entry against path traversal (`..`, absolute paths,
//! Windows drive prefixes, backslash escapes), rejects symlinks/hardlinks and
//! special files, verifies CRC-32 on ZIP entries, and bounds entry counts and
//! total extracted bytes against archive bombs.

use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Maximum number of entries extracted from a single archive.
const MAX_ARCHIVE_ENTRIES: usize = 10_000;

/// Maximum total uncompressed bytes extracted from a single archive (512 MiB).
const MAX_EXTRACTED_BYTES: u64 = 512 * 1024 * 1024;

/// Why an archive could not be extracted safely.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("archive entry `{entry}` attempts path traversal")]
    PathTraversal { entry: String },
    #[error("archive entry `{entry}` has an unsupported or unsafe file type")]
    DisallowedEntryType { entry: String },
    #[error("unsupported archive format for `{name}`")]
    UnsupportedFormat { name: String },
    #[error("corrupt zip archive: {0}")]
    CorruptZip(&'static str),
    #[error("zip entry `{entry}` failed CRC-32 verification")]
    CrcMismatch { entry: String },
    #[error("archive exceeds safe extraction limits")]
    ExtractionLimitExceeded,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Resolve an archive entry path or relative command path strictly inside `root`.
///
/// Rejects NUL bytes, leading `/` or `\`, Windows drive prefixes (`C:...`), and
/// any `..` segment on either `/` or `\` separators. Returns `Ok(None)` when
/// the path collapses to `root` itself (for example `.` or `./`).
pub(super) fn resolve_safe_relative_path(
    root: &Path,
    raw: &str,
) -> Result<Option<PathBuf>, ArchiveError> {
    if raw.contains('\0')
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || has_windows_drive_prefix(raw)
    {
        return Err(ArchiveError::PathTraversal {
            entry: raw.to_owned(),
        });
    }

    let mut resolved = PathBuf::from(root);
    let mut has_segment = false;

    for segment in raw.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || has_windows_drive_prefix(segment) {
            return Err(ArchiveError::PathTraversal {
                entry: raw.to_owned(),
            });
        }
        resolved.push(segment);
        has_segment = true;
    }

    Ok(has_segment.then_some(resolved))
}

fn has_windows_drive_prefix(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Extract a `.tar.gz`/`.tgz` or `.zip` archive into `dest`, enforcing strict
/// path-traversal, file-type, and size limits.
pub(super) fn extract_archive(
    bytes: &[u8],
    archive_name: &str,
    dest: &Path,
) -> Result<(), ArchiveError> {
    std::fs::create_dir_all(dest)?;

    if is_gzip(bytes) || archive_name.ends_with(".tar.gz") || archive_name.ends_with(".tgz") {
        extract_tar_gz(bytes, dest, archive_name)
    } else if is_zip(bytes) || archive_name.ends_with(".zip") {
        extract_zip(bytes, dest)
    } else {
        Err(ArchiveError::UnsupportedFormat {
            name: archive_name.to_owned(),
        })
    }
}

fn is_gzip(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && bytes[0] == b'P'
        && bytes[1] == b'K'
        && matches!((bytes[2], bytes[3]), (0x03, 0x04) | (0x05, 0x06))
}

#[cfg(not(windows))]
fn extract_tar_gz(bytes: &[u8], dest: &Path, _archive_name: &str) -> Result<(), ArchiveError> {
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let mut entry_count = 0usize;
    let mut total_bytes = 0u64;

    for entry in archive.entries()? {
        entry_count += 1;
        if entry_count > MAX_ARCHIVE_ENTRIES {
            return Err(ArchiveError::ExtractionLimitExceeded);
        }

        let mut entry = entry?;
        let raw_path = entry.path_bytes().into_owned();
        let raw_str = std::str::from_utf8(&raw_path).map_err(|_| ArchiveError::PathTraversal {
            entry: String::from_utf8_lossy(&raw_path).into_owned(),
        })?;
        let entry_type = entry.header().entry_type();

        let Some(target) = resolve_safe_relative_path(dest, raw_str)? else {
            if entry_type.is_dir() {
                continue;
            }
            return Err(ArchiveError::PathTraversal {
                entry: raw_str.to_owned(),
            });
        };

        if entry_type.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }

        if !entry_type.is_file() {
            return Err(ArchiveError::DisallowedEntryType {
                entry: raw_str.to_owned(),
            });
        }

        let remaining = MAX_EXTRACTED_BYTES.saturating_sub(total_bytes);
        let mut contents = Vec::new();
        entry
            .by_ref()
            .take(remaining.saturating_add(1))
            .read_to_end(&mut contents)?;
        if contents.len() as u64 > remaining {
            return Err(ArchiveError::ExtractionLimitExceeded);
        }
        total_bytes = total_bytes.saturating_add(contents.len() as u64);

        let executable = entry
            .header()
            .mode()
            .ok()
            .is_some_and(|mode| (mode & 0o111) != 0);
        write_extracted_file(&target, &contents, executable)?;
    }

    Ok(())
}

#[cfg(windows)]
fn extract_tar_gz(_bytes: &[u8], _dest: &Path, archive_name: &str) -> Result<(), ArchiveError> {
    Err(ArchiveError::UnsupportedFormat {
        name: archive_name.to_owned(),
    })
}

#[cfg(windows)]
fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), ArchiveError> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| ArchiveError::CorruptZip("could not open zip archive"))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(ArchiveError::ExtractionLimitExceeded);
    }

    let mut total_bytes = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| ArchiveError::CorruptZip("could not read zip entry"))?;
        let raw_name = entry.name().to_owned();
        if entry.is_symlink() {
            return Err(ArchiveError::DisallowedEntryType { entry: raw_name });
        }

        let Some(target) = resolve_safe_relative_path(dest, &raw_name)? else {
            if entry.is_dir() {
                continue;
            }
            return Err(ArchiveError::PathTraversal { entry: raw_name });
        };

        if entry.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }

        let remaining = MAX_EXTRACTED_BYTES.saturating_sub(total_bytes);
        let mut contents = Vec::new();
        entry
            .by_ref()
            .take(remaining.saturating_add(1))
            .read_to_end(&mut contents)?;
        if contents.len() as u64 > remaining {
            return Err(ArchiveError::ExtractionLimitExceeded);
        }
        total_bytes = total_bytes.saturating_add(contents.len() as u64);
        write_extracted_file(&target, &contents, false)?;
    }

    Ok(())
}

/// Pure-Rust ZIP extractor for Unix using `flate2` (already in crate deps),
/// avoiding C codecs in musl static builds.
#[cfg(not(windows))]
fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), ArchiveError> {
    const EOCD_SIG: u32 = 0x0605_4b50;
    const CD_SIG: u32 = 0x0201_4b50;
    const LFH_SIG: u32 = 0x0403_4b50;
    const EOCD_MIN_LEN: usize = 22;
    const MAX_ZIP_COMMENT: usize = 65_535;
    const UNIX_HOST: u16 = 3;
    const S_IFMT: u32 = 0o170_000;
    const S_IFLNK: u32 = 0o120_000;

    if bytes.len() < EOCD_MIN_LEN {
        return Err(ArchiveError::CorruptZip("archive shorter than EOCD record"));
    }

    let search_start = bytes.len().saturating_sub(EOCD_MIN_LEN + MAX_ZIP_COMMENT);
    let mut eocd_offset = None;
    for pos in (search_start..=bytes.len() - EOCD_MIN_LEN).rev() {
        if read_u32_le(bytes, pos)? == EOCD_SIG {
            let comment_len = usize::from(read_u16_le(bytes, pos + 20)?);
            if pos + EOCD_MIN_LEN + comment_len == bytes.len() {
                eocd_offset = Some(pos);
                break;
            }
        }
    }
    let eocd_offset = eocd_offset.ok_or(ArchiveError::CorruptZip("missing EOCD record"))?;

    let entry_count = usize::from(read_u16_le(bytes, eocd_offset + 10)?);
    let cd_size = usize::try_from(read_u32_le(bytes, eocd_offset + 12)?)
        .map_err(|_| ArchiveError::CorruptZip("central directory size overflow"))?;
    let cd_offset = usize::try_from(read_u32_le(bytes, eocd_offset + 16)?)
        .map_err(|_| ArchiveError::CorruptZip("central directory offset overflow"))?;

    if entry_count > MAX_ARCHIVE_ENTRIES {
        return Err(ArchiveError::ExtractionLimitExceeded);
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|end| *end <= eocd_offset)
        .ok_or(ArchiveError::CorruptZip("central directory out of bounds"))?;

    let mut cursor = cd_offset;
    let mut total_bytes = 0u64;

    for _ in 0..entry_count {
        if cursor.saturating_add(46) > cd_end {
            return Err(ArchiveError::CorruptZip(
                "truncated central directory header",
            ));
        }
        if read_u32_le(bytes, cursor)? != CD_SIG {
            return Err(ArchiveError::CorruptZip(
                "invalid central directory signature",
            ));
        }

        let version_made_by = read_u16_le(bytes, cursor + 4)?;
        let method = read_u16_le(bytes, cursor + 10)?;
        let expected_crc = read_u32_le(bytes, cursor + 16)?;
        let compressed_size = usize::try_from(read_u32_le(bytes, cursor + 20)?)
            .map_err(|_| ArchiveError::CorruptZip("compressed size overflow"))?;
        let name_len = usize::from(read_u16_le(bytes, cursor + 28)?);
        let extra_len = usize::from(read_u16_le(bytes, cursor + 30)?);
        let comment_len = usize::from(read_u16_le(bytes, cursor + 32)?);
        let external_attrs = read_u32_le(bytes, cursor + 38)?;
        let lfh_offset = usize::try_from(read_u32_le(bytes, cursor + 42)?)
            .map_err(|_| ArchiveError::CorruptZip("local header offset overflow"))?;

        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .filter(|end| *end <= cd_end)
            .ok_or(ArchiveError::CorruptZip("entry name out of bounds"))?;
        let raw_name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| ArchiveError::CorruptZip("entry name is not valid UTF-8"))?;

        cursor = name_end
            .checked_add(extra_len)
            .and_then(|pos| pos.checked_add(comment_len))
            .filter(|pos| *pos <= cd_end)
            .ok_or(ArchiveError::CorruptZip(
                "central directory entry out of bounds",
            ))?;

        // Reject Unix symlinks encoded in external file attributes.
        let unix_host = (version_made_by >> 8) == UNIX_HOST;
        let unix_mode = external_attrs >> 16;
        if unix_host && (unix_mode & S_IFMT) == S_IFLNK {
            return Err(ArchiveError::DisallowedEntryType {
                entry: raw_name.to_owned(),
            });
        }

        let is_dir = raw_name.ends_with('/') || raw_name.ends_with('\\');
        let Some(target) = resolve_safe_relative_path(dest, raw_name)? else {
            if is_dir {
                continue;
            }
            return Err(ArchiveError::PathTraversal {
                entry: raw_name.to_owned(),
            });
        };

        if is_dir {
            std::fs::create_dir_all(&target)?;
            continue;
        }

        // Read the entry payload from its Local File Header.
        if lfh_offset.saturating_add(30) > cd_offset {
            return Err(ArchiveError::CorruptZip("local file header out of bounds"));
        }
        if read_u32_le(bytes, lfh_offset)? != LFH_SIG {
            return Err(ArchiveError::CorruptZip(
                "invalid local file header signature",
            ));
        }
        let lfh_name_len = usize::from(read_u16_le(bytes, lfh_offset + 26)?);
        let lfh_extra_len = usize::from(read_u16_le(bytes, lfh_offset + 28)?);
        let data_start = lfh_offset
            .checked_add(30)
            .and_then(|pos| pos.checked_add(lfh_name_len))
            .and_then(|pos| pos.checked_add(lfh_extra_len))
            .ok_or(ArchiveError::CorruptZip("local data offset overflow"))?;
        let data_end = data_start
            .checked_add(compressed_size)
            .filter(|end| *end <= cd_offset)
            .ok_or(ArchiveError::CorruptZip("compressed data out of bounds"))?;
        let compressed = &bytes[data_start..data_end];

        let remaining = MAX_EXTRACTED_BYTES.saturating_sub(total_bytes);
        let contents = match method {
            0 => {
                if compressed.len() as u64 > remaining {
                    return Err(ArchiveError::ExtractionLimitExceeded);
                }
                compressed.to_vec()
            }
            8 => {
                let mut decoder = flate2::read::DeflateDecoder::new(compressed);
                let mut out = Vec::new();
                decoder
                    .by_ref()
                    .take(remaining.saturating_add(1))
                    .read_to_end(&mut out)?;
                if out.len() as u64 > remaining {
                    return Err(ArchiveError::ExtractionLimitExceeded);
                }
                out
            }
            _ => {
                return Err(ArchiveError::CorruptZip(
                    "unsupported zip compression method",
                ));
            }
        };

        let mut crc = flate2::Crc::new();
        crc.update(&contents);
        if crc.sum() != expected_crc {
            return Err(ArchiveError::CrcMismatch {
                entry: raw_name.to_owned(),
            });
        }

        total_bytes = total_bytes.saturating_add(contents.len() as u64);
        let executable = unix_host && (unix_mode & 0o111) != 0;
        write_extracted_file(&target, &contents, executable)?;
    }

    Ok(())
}

#[cfg(not(windows))]
fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, ArchiveError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or(ArchiveError::CorruptZip("unexpected EOF reading u16"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[cfg(not(windows))]
fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, ArchiveError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or(ArchiveError::CorruptZip("unexpected EOF reading u32"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn write_extracted_file(path: &Path, contents: &[u8], executable: bool) -> std::io::Result<()> {
    use std::io::Write as _;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(if executable { 0o755 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = executable;

    let mut file = options.open(path)?;
    file.write_all(contents)?;
    Ok(())
}
