use super::{
    Bundle, PackageContent, PackageReference, Packaged, Result, authorized_package, commit,
    invalid, new_package_attempt, package_attempt, platforms::WECHAT_CHANNELS,
};
use crate::storage::{BusinessStore, LOCAL_WORKSPACE_ID, put_content};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
};

const MAX_VIDEO_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_COVER_BYTES: u64 = 10 * 1024 * 1024;

pub struct VideoPackageInput<'a> {
    pub experiment_id: &'a str,
    pub version: u32,
    pub platform: &'a str,
    pub video: &'a Path,
    pub cover: Option<&'a Path>,
    pub title: &'a str,
    pub description: Option<&'a str>,
    pub tags: Vec<&'a str>,
    pub out: &'a Path,
}

#[derive(Serialize)]
struct Manifest<'a> {
    content_kind: &'static str,
    platform: &'static str,
    video_id: &'a str,
    title: &'a str,
    description: Option<&'a str>,
    tags: Vec<&'a str>,
    video: VideoFile<'a>,
    cover: Option<&'a str>,
    proposal_version: u32,
}

#[derive(Serialize)]
struct VideoFile<'a> {
    file_name: &'a str,
    size_bytes: u64,
    sha256: String,
    extension: String,
}

pub async fn package_video(
    store: &BusinessStore,
    data_dir: &Path,
    input: VideoPackageInput<'_>,
) -> Result<Packaged> {
    if input.platform != WECHAT_CHANNELS {
        return Err(invalid(
            "Video packaging requires --platform wechat_channels",
        ));
    }
    let mut workspace = store.load_workspace(LOCAL_WORKSPACE_ID).await?;
    let experiment = authorized_package(&workspace, input.experiment_id, input.version)?;
    let title = input.title.trim();
    if title.is_empty() || title.chars().count() > 100 {
        return Err(invalid("Video title must have 1 to 100 Unicode characters"));
    }
    if input
        .description
        .is_some_and(|description| description.chars().count() > 2000)
    {
        return Err(invalid(
            "Video description may have at most 2000 Unicode characters",
        ));
    }
    let tags: Vec<_> = input.tags.into_iter().map(str::trim).collect();
    if tags.len() > 10 || tags.contains(&"") {
        return Err(invalid("Video packaging allows at most 10 non-empty tags"));
    }
    let video = video_metadata(input.video)?;
    let video_id = format!("video-{}", video.sha256);
    let (cover_path, cover_bytes) = input.cover.map(read_cover).transpose()?.unzip();
    let manifest = Manifest {
        content_kind: "video",
        platform: WECHAT_CHANNELS,
        video_id: &video_id,
        title,
        description: input.description,
        tags,
        video,
        cover: cover_path.as_deref(),
        proposal_version: input.version,
    };
    let mut manifest_json = serde_json::to_vec_pretty(&manifest)?;
    manifest_json.push(b'\n');
    let mut files = BTreeMap::from([
        ("manifest.json", manifest_json),
        ("checklist.md", CHECKLIST.as_bytes().to_vec()),
    ]);
    if let Some((path, bytes)) = cover_path.as_deref().zip(cover_bytes) {
        files.insert(path, bytes);
    }
    let mut bundle = Bundle::from_files(&video_id, WECHAT_CHANNELS, files);
    bundle.add_supervised_draft(
        input.version,
        title,
        &[
            "Use the editor's explicit Save Draft action.",
            "Read back the saved draft ID and check the title, description and tags against the manifest.",
            "Verify the video upload is complete and playable and the supplied cover upload is visible.",
            "Live draft persistence is unverified until an owner-approved live check.",
            "Publish remains an operator-only action.",
        ],
    )?;
    // Match the article export order: stage, commit the attempt, then expose the files.
    let export = bundle.stage(input.out)?;
    let attempt_id = if let Some(attempt) = package_attempt(
        &workspace,
        input.experiment_id,
        input.version,
        bundle.digest(),
    ) {
        attempt.id.clone()
    } else {
        let attempt = new_package_attempt(
            &workspace,
            experiment,
            PackageReference {
                content: PackageContent::Video {
                    video_id: video_id.clone(),
                },
                platform: WECHAT_CHANNELS.into(),
                digest: bundle.digest().into(),
            },
        );
        let id = attempt.id.clone();
        put_content(data_dir, &bundle.canonical)?;
        workspace.attempts.push(attempt);
        commit(store, &mut workspace).await?;
        id
    };
    Ok(Packaged {
        attempt_id,
        digest: bundle.digest().into(),
        path: export.finish()?,
    })
}

fn open_media(path: &Path, extensions: &[&str]) -> Result<(File, u64, String)> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid(format!(
            "Expected a regular file without a symlink: {}",
            path.display()
        )));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| extensions.contains(&extension.as_str()))
        .ok_or_else(|| {
            invalid(format!(
                "Unsupported file extension for {}; expected {}",
                path.display(),
                extensions.join(", ")
            ))
        })?;
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(invalid(format!(
            "Expected a non-empty regular file: {}",
            path.display()
        )));
    }
    Ok((file, metadata.len(), extension))
}

fn video_metadata(path: &Path) -> Result<VideoFile<'_>> {
    let (file, size_bytes, extension) = open_media(path, &["mp4", "mov"])?;
    if size_bytes > MAX_VIDEO_BYTES {
        return Err(invalid("Video may be at most 2 GiB"));
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("Video file name must be UTF-8"))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file).take(size_bytes + 1);
    let mut digest = Sha256::new();
    let mut bytes_read = hash_video_header(&mut reader, size_bytes, &mut digest)?;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        let len = bytes.len();
        digest.update(bytes);
        reader.consume(len);
        bytes_read += len as u64;
    }
    if bytes_read != size_bytes {
        return Err(invalid("Video size changed while hashing"));
    }
    Ok(VideoFile {
        file_name,
        size_bytes,
        sha256: format!("{:x}", digest.finalize()),
        extension,
    })
}

fn hash_video_header(reader: &mut impl Read, file_size: u64, digest: &mut Sha256) -> Result<u64> {
    let invalid_header = || invalid("Video must begin with a valid MP4 or MOV ftyp box");
    if file_size < 16 {
        return Err(invalid_header());
    }
    let mut header = [0; 24];
    reader.read_exact(&mut header[..16])?;
    if &header[4..8] != b"ftyp" {
        return Err(invalid_header());
    }
    // Check the file-type box only. The WeChat Channels editor validates codec,
    // bitrate and duration on upload.
    let size = u32::from_be_bytes(header[..4].try_into().expect("four size bytes"));
    let (box_size, header_len) = if size == 1 {
        if file_size < 24 {
            return Err(invalid_header());
        }
        reader.read_exact(&mut header[16..])?;
        (
            u64::from_be_bytes(header[8..16].try_into().expect("eight size bytes")),
            24,
        )
    } else {
        (u64::from(size), 16)
    };
    // The box must contain a major brand and minor version. Any compatible
    // brands after those fields occupy four bytes each.
    if box_size < header_len as u64 || box_size > file_size || !box_size.is_multiple_of(4) {
        return Err(invalid_header());
    }
    digest.update(&header[..header_len]);
    Ok(header_len as u64)
}

fn read_cover(path: &Path) -> Result<(String, Vec<u8>)> {
    let (file, size, extension) = open_media(path, &["jpg", "jpeg", "png", "webp"])?;
    if size > MAX_COVER_BYTES {
        return Err(invalid("Cover image may be at most 10 MiB"));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_COVER_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(invalid("Cover image size changed while reading"));
    }
    let valid = match extension.as_str() {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "webp" => matches!(
            bytes.as_slice(),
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
                ..
            ]
        ),
        _ => false,
    };
    if !valid {
        return Err(invalid(format!(
            "Cover image signature does not match .{extension}"
        )));
    }
    Ok((format!("assets/001-cover.{extension}"), bytes))
}

const CHECKLIST: &str = "# WeChat Channels video draft checklist

1. Open the editor URL in `supervised-draft.json` in your visible, logged-in browser.
   Inspect the editor before changing it. If populated content differs from the
   package, stop and report `populated_conflict` to `kirzner publish prepare`.
2. Match the local video to the name, size and SHA-256 in `manifest.json`.
   The local size limit is 2 GiB. The WeChat Channels editor validates codec,
   bitrate and duration during upload.
   Select that file in the editor, enter the title, description and tags, and
   select the bundled cover if supplied. Confirm that the video upload is complete
   and playable and the supplied cover is visible. Run `kirzner publish prepare`
   with the attempt ID, approved version, package digest and overwrite check to
   record `prepared_in_editor`.
3. Use the editor's explicit **Save Draft** action, then reopen the draft.
   Check the draft ID, video, supplied cover, title, description and tags.
   Live persistence is unverified until an owner-approved live check. If the draft
   ID and contents match, run `kirzner publish verify-draft` with the draft ID
   and matching read-back digest. If the result is ambiguous, run
   `kirzner publish unknown` and stop for operator reconciliation.
4. Publish is operator-only. Once the package is `verified_draft` and you have
   manually published, run `kirzner publish record` with the approved version,
   package digest and public HTTPS URL to record `confirmed_public`.
";
