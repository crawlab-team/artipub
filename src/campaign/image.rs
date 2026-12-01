use super::format::{AspectRatio, BlueskyImage, ImageIdentity, valid_digest};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

const IMAGE_LIMIT: usize = 976_560;

#[derive(Debug, Clone, serde::Serialize)]
pub struct ApprovedImage {
    pub path: String,
    #[serde(flatten)]
    pub identity: ImageIdentity,
}

pub(super) fn valid_alt(alt: &str) -> bool {
    !alt.trim().is_empty() && !alt.contains('\0') && alt.chars().take(1001).count() <= 1000
}

impl ApprovedImage {
    pub(super) fn inspect(directory: &Path, image: &BlueskyImage) -> Result<Self, String> {
        let bytes = read_image(directory, &image.path)?;
        let (mime, dimensions) = image_header(&bytes)
            .ok_or_else(|| format!("Invalid PNG, JPEG or WebP header: {}", image.path))?;
        Ok(Self {
            path: image.path.clone(),
            identity: ImageIdentity {
                sha256: digest(&bytes),
                mime_type: mime.into(),
                size: bytes.len(),
                alt: image.alt.clone(),
                aspect_ratio: image.aspect_ratio.unwrap_or(dimensions),
            },
        })
    }

    pub(super) fn approved_bytes(&self, directory: &Path) -> Result<Vec<u8>, String> {
        let bytes = read_image(directory, &self.path)?;
        if digest(&bytes) != self.identity.sha256 {
            return Err(format!(
                "Bluesky image changed during execution: {}",
                self.path
            ));
        }
        Ok(bytes)
    }
}

impl ImageIdentity {
    pub(super) fn is_valid(&self) -> bool {
        valid_digest(&self.sha256)
            && matches!(
                self.mime_type.as_str(),
                "image/png" | "image/jpeg" | "image/webp"
            )
            && (1..=IMAGE_LIMIT).contains(&self.size)
            && valid_alt(&self.alt)
            && self.aspect_ratio.is_positive()
    }

    pub(super) fn matches_blob(&self, blob: &Value) -> bool {
        raw_cid(&self.sha256).is_some_and(|cid| {
            blob == &json!({
                "$type": "blob",
                "ref": {"$link": cid},
                "mimeType": self.mime_type,
                "size": self.size,
            })
        })
    }
}

fn read_image(directory: &Path, name: &str) -> Result<Vec<u8>, String> {
    let path = directory.join(name);
    let open_error = |error| format!("Could not read Bluesky image {name}: {error}");
    if !fs::metadata(&path).map_err(open_error)?.is_file() {
        return Err(format!("Bluesky image must be a regular file: {name}"));
    }
    let file = fs::File::open(path).map_err(open_error)?;
    let mut bytes = Vec::new();
    file.take((IMAGE_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(open_error)?;
    if bytes.len() > IMAGE_LIMIT {
        return Err(format!("Bluesky image exceeds {IMAGE_LIMIT} bytes: {name}"));
    }
    Ok(bytes)
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

// AT Protocol blob references use CIDv1 with the raw codec and a SHA-256 multihash.
fn raw_cid(sha256: &str) -> Option<String> {
    const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let hex = sha256
        .strip_prefix("sha256:")
        .filter(|hex| hex.len() == 64)?;
    let mut bytes = [0; 36];
    bytes[..4].copy_from_slice(&[1, 0x55, 0x12, 32]);
    for (index, byte) in bytes[4..].iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    let mut cid = String::from("b");
    let mut buffer = 0u16;
    let mut bits = 0;
    for byte in bytes {
        buffer = (buffer << 8) | u16::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            cid.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        cid.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    Some(cid)
}

fn image_header(bytes: &[u8]) -> Option<(&'static str, AspectRatio)> {
    let (mime, (width, height)) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.len() < 33 || bytes.get(8..16)? != b"\0\0\0\rIHDR" {
            return None;
        }
        (
            "image/png",
            (
                u32::from_be_bytes(bytes[16..20].try_into().ok()?),
                u32::from_be_bytes(bytes[20..24].try_into().ok()?),
            ),
        )
    } else if let Some(segments) = bytes.strip_prefix(b"\xff\xd8") {
        ("image/jpeg", jpeg_dimensions(segments)?)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
        ("image/webp", webp_dimensions(bytes)?)
    } else {
        return None;
    };
    let dimensions = AspectRatio { width, height };
    dimensions.is_positive().then_some((mime, dimensions))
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
    let chunk = bytes.get(20..20usize.checked_add(len)?)?;
    match (bytes.get(12..16)?, chunk) {
        (b"VP8X", [_, 0, 0, 0, w0, w1, w2, h0, h1, h2]) => Some((
            u32::from_le_bytes([*w0, *w1, *w2, 0]) + 1,
            u32::from_le_bytes([*h0, *h1, *h2, 0]) + 1,
        )),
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
    fn reads_jpeg_and_webp_dimensions_from_headers() {
        let jpeg = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc2\0\x0b\x08\0\x20\0\x40\x01\x01\x11\0";
        let extended = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x3f\0\0\x1f\0\0";
        let lossless = b"RIFF\x12\0\0\0WEBPVP8L\x05\0\0\0\x2f\x3f\xc0\x07\0\0";
        let lossy = b"RIFF\x16\0\0\0WEBPVP8 \x0a\0\0\0\0\0\0\x9d\x01\x2a\x40\0\x20\0";
        let ratio = AspectRatio {
            width: 64,
            height: 32,
        };
        assert_eq!(image_header(jpeg), Some(("image/jpeg", ratio)));
        for image in [extended.as_slice(), lossless.as_slice(), lossy.as_slice()] {
            assert_eq!(image_header(image), Some(("image/webp", ratio)));
            assert_eq!(image_header(&image[..image.len() - 1]), None);
        }
        assert_eq!(image_header(&jpeg[..jpeg.len() - 1]), None);
        assert_eq!(image_header(b"\x89PNG\r\n\x1a\n"), None);
    }
}
