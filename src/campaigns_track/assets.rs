use super::{Error, Result};
use crate::storage::{put_content, sha256};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssetInput {
    path: String,
    #[serde(default)]
    alt_text: String,
    sha256: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Asset {
    pub id: String,
    pub filename: String,
    pub relative_path: String,
    pub stored_path: String,
    pub sha256: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub size: i64,
    pub alt_text: String,
}

#[derive(Debug, Serialize)]
pub(super) struct PublicAsset {
    id: String,
    download_url: String,
    mime_type: String,
    sha256: String,
    width: u32,
    height: u32,
    byte_len: i64,
    alt_text: String,
    filename: String,
}

#[derive(sqlx::FromRow)]
pub(crate) struct StoredAsset {
    pub filename: String,
    pub stored_path: String,
    pub mime_type: String,
    pub size: i64,
}

impl Asset {
    pub(super) fn checked_content_path(&self, directory: &Path) -> Result<PathBuf> {
        if !valid_digest(&self.id)
            || self.sha256 != self.id
            || self.stored_path != format!("files/{}", self.id)
        {
            return Err(Error::invalid(format!(
                "Invalid campaign asset metadata: {}",
                self.relative_path
            )));
        }
        let path = directory.join(&self.id);
        if !fs::symlink_metadata(directory).is_ok_and(|metadata| metadata.is_dir())
            || !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
        {
            return Err(Error::invalid(format!(
                "Campaign asset is missing or not a regular file: {}",
                path.display()
            )));
        }
        Ok(path)
    }

    pub(super) fn into_public(self, campaign_id: &str) -> PublicAsset {
        PublicAsset {
            download_url: format!("/api/campaigns/{campaign_id}/assets/{}?download=1", self.id),
            id: self.id,
            mime_type: self.mime_type,
            sha256: self.sha256,
            width: self.width,
            height: self.height,
            byte_len: self.size,
            alt_text: self.alt_text,
            filename: self.filename,
        }
    }

    pub(super) fn import(input: &AssetInput, directory: &Path, data_dir: &Path) -> Result<Self> {
        let relative = Path::new(&input.path);
        if input.path.is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(Error::invalid(format!(
                "Asset path must be relative: {}",
                input.path
            )));
        }
        let source = directory.join(relative).canonicalize()?;
        if !source.starts_with(directory) {
            return Err(Error::invalid(format!(
                "Asset is outside the manifest directory: {}",
                input.path
            )));
        }
        let bytes = read_image(&source)?;
        let (mime, width, height) = image_header(&bytes)
            .ok_or_else(|| Error::invalid(format!("Invalid PNG, JPEG or WebP: {}", input.path)))?;
        let digest = sha256(&bytes);
        if input
            .sha256
            .as_ref()
            .is_some_and(|expected| expected != &digest)
        {
            return Err(Error::invalid(format!(
                "Asset SHA-256 does not match: {}",
                input.path
            )));
        }
        let stored = put_content(data_dir, &bytes)?;
        let filename = format!(
            "{}.{}",
            &digest[..16],
            match mime {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                _ => "webp",
            }
        );
        Ok(Self {
            id: digest.clone(),
            filename,
            relative_path: input.path.clone(),
            stored_path: format!("files/{stored}"),
            sha256: digest,
            mime_type: mime.into(),
            width,
            height,
            size: bytes.len() as i64,
            alt_text: input.alt_text.clone(),
        })
    }
}

impl StoredAsset {
    pub(crate) fn read(&self, data_dir: &Path, digest: &str) -> Result<Vec<u8>> {
        if self.stored_path != format!("files/{digest}") || !valid_digest(digest) {
            return Err(Error::NotFound);
        }
        let directory = data_dir.join("files");
        let path = data_dir.join(&self.stored_path);
        // The store contains ordinary files. Never follow links planted in it.
        if !fs::symlink_metadata(directory)?.is_dir() || !fs::symlink_metadata(&path)?.is_file() {
            return Err(Error::NotFound);
        }
        let bytes = read_image(&path)?;
        let mime = image_header(&bytes).map(|(mime, _, _)| mime);
        if bytes.len() as i64 != self.size
            || sha256(&bytes) != digest
            || mime != Some(self.mime_type.as_str())
        {
            return Err(Error::NotFound);
        }
        Ok(bytes)
    }
}

pub(super) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn read_image(path: &Path) -> io::Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Asset must be a regular file",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Asset exceeds 10 MiB",
        ));
    }
    Ok(bytes)
}

// Read dimensions from the container headers without decoding image pixels.
fn image_header(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    let (mime, (width, height)) = if let Some(chunks) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        ("image/png", png_dimensions(chunks)?)
    } else if let Some(segments) = bytes.strip_prefix(b"\xff\xd8")
        && bytes.ends_with(b"\xff\xd9")
    {
        ("image/jpeg", jpeg_dimensions(segments)?)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
        ("image/webp", webp_dimensions(bytes)?)
    } else {
        return None;
    };
    (width > 0 && height > 0).then_some((mime, width, height))
}

fn png_dimensions(mut chunks: &[u8]) -> Option<(u32, u32)> {
    if !chunks.starts_with(b"\0\0\0\rIHDR") {
        return None;
    }
    let width = u32::from_be_bytes(chunks.get(8..12)?.try_into().ok()?);
    let height = u32::from_be_bytes(chunks.get(12..16)?.try_into().ok()?);
    loop {
        let (length, remaining) = chunks.split_at_checked(4)?;
        let length = u32::from_be_bytes(length.try_into().ok()?) as usize;
        let (chunk, remaining) = remaining.split_at_checked(length.checked_add(4)?)?;
        let (checksum, tail) = remaining.split_at_checked(4)?;
        if png_crc32(chunk) != u32::from_be_bytes(checksum.try_into().ok()?) {
            return None;
        }
        if chunk.starts_with(b"IEND") {
            return (length == 0 && tail.is_empty()).then_some((width, height));
        }
        chunks = tail;
    }
}

fn png_crc32(bytes: &[u8]) -> u32 {
    const POLYNOMIAL: u32 = 0xedb8_8320;
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (POLYNOMIAL & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn jpeg_dimensions(mut segments: &[u8]) -> Option<(u32, u32)> {
    while let Some(rest) = segments.strip_prefix(b"\xff") {
        let marker = rest.iter().position(|&byte| byte != 0xff)?;
        let (&code, tail) = rest[marker..].split_first()?;
        if matches!(code, 0 | 0xd0..=0xda) {
            return None;
        }
        if code == 1 {
            segments = tail;
            continue;
        }
        let len = usize::from(u16::from_be_bytes(tail.get(..2)?.try_into().ok()?));
        if len < 2 {
            return None;
        }
        let data = tail.get(2..len)?;
        if matches!(code, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let components = usize::from(*data.get(5)?);
            if components == 0 || data.len() != 6 + 3 * components {
                return None;
            }
            return Some((
                u32::from(u16::from_be_bytes(data[3..5].try_into().ok()?)),
                u32::from(u16::from_be_bytes(data[1..3].try_into().ok()?)),
            ));
        }
        segments = &tail[len..];
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let le32 = |bytes: &[u8]| Some(u32::from_le_bytes(bytes.try_into().ok()?));
    if le32(bytes.get(4..8)?)? as usize != bytes.len() - 8 {
        return None;
    }
    let len = le32(bytes.get(16..20)?)? as usize;
    let end = 20usize.checked_add(len)?;
    let chunk = bytes.get(20..end)?;
    match (bytes.get(12..16)?, chunk) {
        (b"VP8X", [_, 0, 0, 0, w0, w1, w2, h0, h1, h2]) => {
            let mut chunks = &bytes[end..];
            let mut has_image = false;
            while !chunks.is_empty() {
                let kind = chunks.get(..4)?;
                let size = le32(chunks.get(4..8)?)? as usize;
                // RIFF chunks carry one padding byte after odd-sized payloads.
                let padded = size.checked_add(size % 2)?;
                chunks = chunks.get(8usize.checked_add(padded)?..)?;
                has_image |= size > 0 && matches!(kind, b"VP8 " | b"VP8L" | b"ANMF");
            }
            has_image.then_some((
                u32::from_le_bytes([*w0, *w1, *w2, 0]) + 1,
                u32::from_le_bytes([*h0, *h1, *h2, 0]) + 1,
            ))
        }
        (b"VP8L", [0x2f, a, b, c, d, ..]) if d & 0xe0 == 0 => {
            let bits = u32::from_le_bytes([*a, *b, *c, *d]);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        (b"VP8 ", [frame, _, _, 0x9d, 0x01, 0x2a, w0, w1, h0, h1, ..]) if frame & 1 == 0 => Some((
            u32::from(u16::from_le_bytes([*w0, *w1]) & 0x3fff),
            u32::from(u16::from_le_bytes([*h0, *h1]) & 0x3fff),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_webp_requires_a_nonempty_image_chunk() {
        fn extended_webp(chunks: &[u8]) -> Vec<u8> {
            let mut bytes = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x3f\0\0\x1f\0\0".to_vec();
            bytes.extend_from_slice(chunks);
            let riff_len = (bytes.len() - 8) as u32;
            bytes[4..8].copy_from_slice(&riff_len.to_le_bytes());
            bytes
        }

        for chunks in [
            b"".as_slice(),
            b"EXIF\x02\0\0\0xx",
            b"VP8L\0\0\0\0",
            b"VP8L\x02\0\0\0x",
        ] {
            assert_eq!(image_header(&extended_webp(chunks)), None);
        }
        let chunks = b"EXIF\x01\0\0\0x\0VP8L\x05\0\0\0\x2f\x3f\xc0\x07\0\0";
        assert_eq!(
            image_header(&extended_webp(chunks)),
            Some(("image/webp", 64, 32))
        );
    }
}
