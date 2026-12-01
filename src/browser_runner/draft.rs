use super::{Error, Result, editor_url};
use crate::{
    credentials::{Provider, crypto::valid_id},
    image,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const DRAFT_LIMIT: usize = 256 * 1024;
const IMAGE_COUNT_LIMIT: usize = 9;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub title: String,
    #[serde(alias = "caption")]
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub images: Vec<PathBuf>,
}

impl Draft {
    pub fn read(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(Error::InvalidDraft);
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|_| Error::InvalidDraft)?
            .take((DRAFT_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::InvalidDraft)?;
        if bytes.len() > DRAFT_LIMIT {
            return Err(Error::InvalidDraft);
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::InvalidDraft)
    }

    fn validate(&self) -> Result<()> {
        let line = |value: &str, limit: usize| {
            !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
        };
        if !line(&self.title, 1024)
            || self.body.trim().is_empty()
            || self.body.len() > 64 * 1024
            || self
                .body
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
            || self.tags.len() > 10
            || self.tags.iter().any(|tag| !line(tag, 128))
            || self.images.len() > IMAGE_COUNT_LIMIT
        {
            return Err(Error::InvalidDraft);
        }
        Ok(())
    }

    pub(super) fn inspect(&self, base: &Path) -> Result<Vec<image::Image>> {
        self.validate()?;
        self.images
            .iter()
            .map(|path| image::read(&base.join(path)).ok_or(Error::InvalidDraft))
            .collect()
    }
}

/// The hash binds the credential, platform, ordered draft fields and ordered image bytes.
pub fn approval_hash(
    provider: Provider,
    credential_id: &str,
    draft: &Draft,
    base: &Path,
) -> Result<String> {
    hash_inspected(provider, credential_id, draft, &draft.inspect(base)?)
}

pub(super) fn hash_inspected(
    provider: Provider,
    credential_id: &str,
    draft: &Draft,
    images: &[image::Image],
) -> Result<String> {
    editor_url(provider)?;
    if !valid_id(credential_id) {
        return Err(Error::InvalidDraft);
    }
    let image_hashes: Vec<_> = images
        .iter()
        .map(|image| format!("{:x}", Sha256::digest(&image.bytes)))
        .collect();
    let approved = (
        "kirzner.browser.prefill.v1",
        provider,
        credential_id,
        &draft.title,
        &draft.body,
        &draft.tags,
        image_hashes,
    );
    let bytes = serde_json::to_vec(&approved).map_err(|_| Error::InvalidDraft)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[derive(Serialize)]
pub(super) struct StagedDraft<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub tags: &'a [String],
    pub images: &'a [PathBuf],
}
