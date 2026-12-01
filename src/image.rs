use std::{fs::File, io::Read, path::Path};

const IMAGE_LIMIT: usize = 5 * 1024 * 1024;

pub(crate) struct Image {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

pub(crate) fn read(path: &Path) -> Option<Image> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take((IMAGE_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let mime = match bytes.as_slice() {
        _ if bytes.len() > IMAGE_LIMIT => return None,
        bytes if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        bytes if bytes.starts_with(b"\xff\xd8\xff") => "image/jpeg",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] if bytes.len() >= 16 => "image/webp",
        _ => return None,
    };
    Some(Image { bytes, mime })
}
