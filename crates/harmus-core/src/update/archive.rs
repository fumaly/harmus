//! Reading release archives: `tar.gz` on Unix, `zip` on Windows, and either
//! one anywhere a release ships it.
//!
//! The archive is untrusted input. Extraction refuses absolute paths, `..`
//! components, links, and device nodes, and bounds the total bytes written, so
//! a malicious archive cannot escape the staging directory.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Upper bound on the extracted size of one archive.
pub const MAX_EXTRACTED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Upper bound on the number of entries in one archive.
pub const MAX_ENTRIES: usize = 20_000;

#[derive(Debug)]
pub struct ExtractError(pub String);

impl std::fmt::Display for ExtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExtractError {}

fn fail<T>(message: impl Into<String>) -> Result<T, ExtractError> {
    Err(ExtractError(message.into()))
}

/// A relative, traversal-free path taken from an archive entry.
fn safe_relative_path(name: &str) -> Result<Option<PathBuf>, ExtractError> {
    let name = name.trim_start_matches("./").trim_end_matches('/');
    if name.is_empty() || name == "." {
        // The archive root itself (`./`), which needs no work.
        return Ok(None);
    }
    let path = Path::new(name);
    if path.is_absolute() {
        return fail(format!("archive entry is absolute: {name}"));
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return fail(format!("archive entry escapes the target: {name}"))
            }
        }
    }
    if out.as_os_str().is_empty() {
        return fail(format!("archive entry has no path: {name}"));
    }
    Ok(Some(out))
}

fn create_file(
    dest: &Path,
    relative: &Path,
    mode: u32,
    bytes: &[u8],
) -> Result<PathBuf, ExtractError> {
    let target = dest.join(relative);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| ExtractError(format!("{}: {e}", parent.display())))?;
    }
    fs::write(&target, bytes).map_err(|e| ExtractError(format!("{}: {e}", target.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(target)
}

/// Extract `archive` into `dest`, returning the files written.
pub fn extract(archive: &Path, dest: &Path) -> Result<Vec<PathBuf>, ExtractError> {
    fs::create_dir_all(dest).map_err(|e| ExtractError(format!("{}: {e}", dest.display())))?;
    let name = archive.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".zip") {
        extract_zip(archive, dest)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_tar_gz(archive, dest)
    } else if name.ends_with(".tar") {
        let file = fs::File::open(archive)
            .map_err(|e| ExtractError(format!("{}: {e}", archive.display())))?;
        extract_tar(Box::new(file), dest)
    } else {
        fail(format!("unsupported archive type: {}", archive.display()))
    }
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<Vec<PathBuf>, ExtractError> {
    let file =
        fs::File::open(archive).map_err(|e| ExtractError(format!("{}: {e}", archive.display())))?;
    extract_tar(Box::new(flate2::read::GzDecoder::new(file)), dest)
}

fn octal(field: &[u8]) -> u64 {
    let text: String = field
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as char)
        .collect();
    let text = text.trim();
    u64::from_str_radix(text, 8).unwrap_or(0)
}

fn c_string(field: &[u8]) -> String {
    let end = field
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).to_string()
}

/// Parse pax extended headers into `path`/`size` overrides.
fn parse_pax(data: &[u8], out: &mut HashMap<String, String>) {
    let mut rest = data;
    while !rest.is_empty() {
        let Some(space) = rest.iter().position(|byte| *byte == b' ') else {
            break;
        };
        let Ok(length) = std::str::from_utf8(&rest[..space])
            .unwrap_or_default()
            .parse::<usize>()
        else {
            break;
        };
        if length == 0 || length > rest.len() {
            break;
        }
        let record = &rest[space + 1..length];
        if let Ok(text) = std::str::from_utf8(record) {
            if let Some((key, value)) = text.trim_end_matches('\n').split_once('=') {
                out.insert(key.to_string(), value.to_string());
            }
        }
        rest = &rest[length..];
    }
}

fn extract_tar(mut reader: Box<dyn Read>, dest: &Path) -> Result<Vec<PathBuf>, ExtractError> {
    let mut written = Vec::new();
    let mut header = [0u8; 512];
    let mut total: u64 = 0;
    let mut long_name: Option<String> = None;
    let mut pax: HashMap<String, String> = HashMap::new();
    loop {
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return fail(format!("short tar header: {error}")),
        }
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let mut name = c_string(&header[0..100]);
        let prefix = c_string(&header[345..500]);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        if let Some(override_name) = pax.get("path") {
            name = override_name.clone();
        }
        if let Some(override_name) = long_name.take() {
            name = override_name;
        }
        let mut size = octal(&header[124..136]);
        if let Some(override_size) = pax.get("size") {
            size = override_size.parse().unwrap_or(size);
        }
        let mode = octal(&header[100..108]) as u32;
        let kind = header[156];
        let data_len = size as usize;
        let padded = data_len.div_ceil(512) * 512;

        match kind {
            b'0' | 0 | b'7' => {
                let mut data = vec![0u8; data_len];
                reader
                    .read_exact(&mut data)
                    .map_err(|e| ExtractError(format!("truncated tar entry {name}: {e}")))?;
                let mut skip = vec![0u8; padded - data_len];
                let _ = reader.read_exact(&mut skip);
                total += data.len() as u64;
                if total > MAX_EXTRACTED_BYTES {
                    return fail("archive expands beyond the allowed size");
                }
                if written.len() >= MAX_ENTRIES {
                    return fail("archive has too many entries");
                }
                if let Some(relative) = safe_relative_path(&name)? {
                    written.push(create_file(dest, &relative, mode, &data)?);
                }
            }
            b'5' => {
                if let Some(relative) = safe_relative_path(&name)? {
                    let dir = dest.join(relative);
                    fs::create_dir_all(&dir)
                        .map_err(|e| ExtractError(format!("{}: {e}", dir.display())))?;
                }
            }
            b'L' => {
                let mut data = vec![0u8; data_len];
                reader
                    .read_exact(&mut data)
                    .map_err(|e| ExtractError(format!("truncated tar long name: {e}")))?;
                let mut skip = vec![0u8; padded - data_len];
                let _ = reader.read_exact(&mut skip);
                long_name = Some(c_string(&data));
            }
            b'x' => {
                let mut data = vec![0u8; data_len];
                reader
                    .read_exact(&mut data)
                    .map_err(|e| ExtractError(format!("truncated tar pax header: {e}")))?;
                let mut skip = vec![0u8; padded - data_len];
                let _ = reader.read_exact(&mut skip);
                parse_pax(&data, &mut pax);
            }
            b'g' => {
                let mut skip = vec![0u8; padded];
                let _ = reader.read_exact(&mut skip);
            }
            _ => {
                // Links and devices are never part of a Harmus release; skipping
                // them keeps extraction safe without failing a valid archive.
                let mut skip = vec![0u8; padded];
                let _ = reader.read_exact(&mut skip);
            }
        }
        if kind != b'x' {
            pax.clear();
        }
    }
    Ok(written)
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<Vec<PathBuf>, ExtractError> {
    let data =
        fs::read(archive).map_err(|e| ExtractError(format!("{}: {e}", archive.display())))?;
    let eocd = (0..data.len().saturating_sub(22))
        .rev()
        .find(|offset| u32_at(&data, *offset) == 0x0605_4b50)
        .ok_or_else(|| ExtractError("zip: no end-of-central-directory record".into()))?;
    let entries = u16_at(&data, eocd + 10) as usize;
    let mut cursor = u32_at(&data, eocd + 16) as usize;
    let mut written = Vec::new();
    let mut total: u64 = 0;
    for _ in 0..entries {
        if cursor + 46 > data.len() || u32_at(&data, cursor) != 0x0201_4b50 {
            return fail("zip: malformed central directory");
        }
        let method = u16_at(&data, cursor + 10);
        let compressed_size = u32_at(&data, cursor + 20) as usize;
        let uncompressed_size = u32_at(&data, cursor + 24) as usize;
        let name_len = u16_at(&data, cursor + 28) as usize;
        let extra_len = u16_at(&data, cursor + 30) as usize;
        let comment_len = u16_at(&data, cursor + 32) as usize;
        let external_attrs = u32_at(&data, cursor + 38);
        let local_offset = u32_at(&data, cursor + 42) as usize;
        let name = String::from_utf8_lossy(&data[cursor + 46..cursor + 46 + name_len]).to_string();
        cursor += 46 + name_len + extra_len + comment_len;

        if name.ends_with('/') {
            if let Some(relative) = safe_relative_path(&name)? {
                let dir = dest.join(relative);
                fs::create_dir_all(&dir)
                    .map_err(|e| ExtractError(format!("{}: {e}", dir.display())))?;
            }
            continue;
        }
        if local_offset + 30 > data.len() || u32_at(&data, local_offset) != 0x0403_4b50 {
            return fail("zip: malformed local header");
        }
        let local_name_len = u16_at(&data, local_offset + 26) as usize;
        let local_extra_len = u16_at(&data, local_offset + 28) as usize;
        let start = local_offset + 30 + local_name_len + local_extra_len;
        if start + compressed_size > data.len() {
            return fail("zip: truncated entry data");
        }
        let raw = &data[start..start + compressed_size];
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                let mut out = Vec::with_capacity(uncompressed_size);
                flate2::read::DeflateDecoder::new(raw)
                    .read_to_end(&mut out)
                    .map_err(|e| ExtractError(format!("zip: {name}: {e}")))?;
                out
            }
            other => return fail(format!("zip: unsupported compression method {other}")),
        };
        total += bytes.len() as u64;
        if total > MAX_EXTRACTED_BYTES {
            return fail("archive expands beyond the allowed size");
        }
        if written.len() >= MAX_ENTRIES {
            return fail("archive has too many entries");
        }
        let mode = external_attrs >> 16;
        if let Some(relative) = safe_relative_path(&name)? {
            written.push(create_file(dest, &relative, mode, &bytes)?);
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("harmus-archive-{name}-{}", crate::util::short_id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tar_header(name: &str, size: usize, kind: u8, mode: u32) -> [u8; 512] {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(format!("{mode:07o}\0").as_bytes());
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|byte| *byte as u32).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        header
    }

    fn write_tar_gz(path: &Path, entries: &[(&str, &[u8], u32)]) {
        let file = fs::File::create(path).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        for (name, data, mode) in entries {
            encoder
                .write_all(&tar_header(name, data.len(), b'0', *mode))
                .unwrap();
            encoder.write_all(data).unwrap();
            let padding = data.len().div_ceil(512) * 512 - data.len();
            encoder.write_all(&vec![0u8; padding]).unwrap();
        }
        encoder.write_all(&[0u8; 1024]).unwrap();
        encoder.finish().unwrap();
    }

    #[test]
    fn extracts_a_tar_gz_with_modes() {
        let root = scratch("tar");
        let archive = root.join("a.tar.gz");
        write_tar_gz(
            &archive,
            &[
                ("bin/harmus-core", b"#!/bin/sh\n", 0o755),
                ("VERSION", b"1.0.0\n", 0o644),
            ],
        );
        let dest = root.join("out");
        let files = extract(&archive, &dest).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(fs::read(dest.join("VERSION")).unwrap(), b"1.0.0\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dest.join("bin/harmus-core"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn refuses_path_traversal() {
        assert!(safe_relative_path("../escape").is_err());
        assert!(safe_relative_path("/etc/passwd").is_err());
        assert!(safe_relative_path("a/../../b").is_err());
        assert_eq!(
            safe_relative_path("./bin/harmus").unwrap(),
            Some(PathBuf::from("bin/harmus"))
        );
        assert_eq!(safe_relative_path("./").unwrap(), None);
    }

    #[test]
    fn refuses_unknown_containers() {
        let root = scratch("unknown");
        let archive = root.join("a.rar");
        fs::write(&archive, b"x").unwrap();
        assert!(extract(&archive, &root.join("out")).is_err());
        fs::remove_dir_all(&root).ok();
    }
}
