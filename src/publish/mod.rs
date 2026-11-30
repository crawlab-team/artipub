//! Local publication handoffs. Adapters transform content for a founder to publish.
mod article;
mod bundle;
mod platforms;
mod video;

pub use article::{Article, ArticleRecord, Asset};
pub use bundle::Bundle;
pub use platforms::{PlatformInfo, is_valid_platform, platform_catalog};
pub(crate) use platforms::{is_article_platform, supports_supervised_draft};
pub use video::{VideoPackageInput, package_video};

use crate::{
    marketing,
    model::{
        Action, Attempt, BusinessError, Command, Experiment, Proposal, ProposalInput,
        SupervisedDraftState, Workspace, next_id, now,
    },
    storage::{
        BusinessStore, LOCAL_WORKSPACE_ID, StorageError, StoredArticle, StoredArticlePackage,
        put_content, sha256,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    ffi::OsStr,
    fs, io,
    net::Ipv6Addr,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Business(#[from] BusinessError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Could not resolve image {path}: {source}")]
    Image { path: String, source: io::Error },
}

pub type Result<T> = std::result::Result<T, PublishError>;

fn invalid(message: impl Into<String>) -> PublishError {
    BusinessError::Invalid(message.into()).into()
}

fn conflict(error: BusinessError) -> PublishError {
    match error {
        BusinessError::Conflict(message) => PublishError::Conflict(message),
        other => PublishError::Business(other),
    }
}

/// Target-specific metadata and Markdown transformations for a manual handoff.
pub trait PublisherAdapter {
    fn id(&self) -> &str;
    fn creator_url(&self) -> Option<&str>;
    fn normalize(&self, article: &Article) -> Result<PlatformArticle>;

    fn tags_are_topic_suggestions(&self) -> bool {
        false
    }

    fn checklist_steps(&self) -> &[&str] {
        &[]
    }
}

#[derive(Debug)]
pub struct PlatformArticle {
    pub title: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub category: Option<String>,
    pub markdown: String,
}

pub struct GenericAdapter;

impl PublisherAdapter for GenericAdapter {
    fn id(&self) -> &str {
        "generic"
    }

    fn creator_url(&self) -> Option<&str> {
        None
    }

    fn normalize(&self, article: &Article) -> Result<PlatformArticle> {
        let record = article.metadata();
        Ok(PlatformArticle {
            title: record.title.clone(),
            summary: record.summary.clone(),
            tags: record.tags.clone(),
            category: record.category.clone(),
            markdown: article.markdown().into(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackageReference {
    #[serde(flatten)]
    pub content: PackageContent,
    pub platform: String,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PackageContent {
    Article { article_id: String },
    Video { video_id: String },
}

pub struct PackageRequest<'a> {
    pub experiment_id: &'a str,
    pub version: u32,
    pub article: &'a OsStr,
    pub platform: &'a str,
    pub out: &'a Path,
}

pub struct Packaged {
    pub attempt_id: String,
    pub digest: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Serialize)]
pub struct ArticlePackaged {
    pub platform: String,
    pub attempt_id: String,
    pub package_digest: String,
    pub supervised_draft: bool,
    pub editor_url: Option<String>,
    pub files: Vec<String>,
}

pub async fn package_stored_article(
    store: &BusinessStore,
    article_id: &str,
    platforms: &[String],
) -> Result<(String, i64, Vec<ArticlePackaged>)> {
    if !(1..=32).contains(&platforms.len()) {
        return Err(invalid("Choose between 1 and 32 platforms"));
    }
    let mut selected: Vec<_> = platforms.iter().map(String::as_str).collect();
    selected.sort_unstable();
    selected.dedup();
    let adapters = selected
        .into_iter()
        .map(platforms::lookup)
        .collect::<Result<Vec<_>>>()?;

    let record = store
        .get_article(article_id)
        .await?
        .ok_or_else(|| BusinessError::NotFound("Article not found".into()))?;
    let article = parse_stored_article(&record)?;
    let mut workspace = store
        .read_workspace(LOCAL_WORKSPACE_ID)
        .await?
        .unwrap_or_else(|| Workspace::empty(LOCAL_WORKSPACE_ID));
    let expected = workspace.revision;
    let experiment_id = format!("exp-article-{}", record.id);
    if !workspace
        .experiments
        .iter()
        .any(|item| item.id == experiment_id)
    {
        let proposal = Proposal {
            version: 1,
            content: ProposalInput {
                audience: "Readers of the article".into(),
                action: "Publish the article manually on the selected platform".into(),
                expected_deliverables: "A manually reviewed draft".into(),
                observation_window: "Owner-selected".into(),
                success_criteria: "Article is prepared as a draft for manual review".into(),
                failure_criteria: "The package cannot be reviewed or saved as a draft".into(),
                inconclusive_criteria: "Draft persistence cannot be verified".into(),
                resource_limits: "No automated posting, credentials, retries, or scheduling".into(),
                authorization_scope:
                    "Draft-first only; public submission remains operator-controlled".into(),
            },
            created_at: now(),
        };
        workspace.experiments.push(Experiment {
            id: experiment_id.clone(),
            opportunity_id: None,
            proposals: vec![proposal],
            decisions: vec![],
            actions: vec![],
            observations: vec![],
            next_steps: vec![],
        });
        marketing::apply(
            &mut workspace,
            Command::DecideProposal {
                experiment_id: experiment_id.clone(),
                version: 1,
                approved: true,
                reason: "Local API requested package preparation only".into(),
            },
        )?;
    }
    let proposal_version = workspace
        .experiments
        .iter()
        .find(|item| item.id == experiment_id)
        .and_then(|item| item.proposals.last())
        .map(|proposal| proposal.version)
        .ok_or_else(|| {
            PublishError::Conflict("Article experiment has no current proposal".into())
        })?;
    let experiment = authorized_package(&workspace, &experiment_id, proposal_version)?;
    let proposal = experiment
        .proposals
        .last()
        .expect("approved proposal")
        .clone();
    let mut packages = Vec::new();
    let mut new_packages = Vec::new();
    for adapter in adapters {
        let platform = adapter.id();
        let bundle = Bundle::build_for_proposal(&article, adapter, Some(proposal_version))?;
        // Reuse the attempt a subsequent GET will serve. Reverting an edit
        // creates a new attempt so GET returns the requested content.
        let existing = latest_article_attempt(&workspace, &experiment_id, article_id, platform)
            .filter(|attempt| {
                attempt.proposal_version == Some(proposal_version)
                    && attempt
                        .publish_package
                        .as_ref()
                        .is_some_and(|item| item.digest == bundle.digest())
            });
        let stored = if let Some(attempt) = existing {
            store.get_article_package_by_attempt(&attempt.id).await?
        } else {
            None
        };
        let attempt_id = if let Some(stored) = stored {
            stored.attempt_id
        } else {
            let attempt_id = next_id("attempt", workspace.attempts.len());
            let created_at = now();
            let required = |name: &str| {
                bundle
                    .file_utf8(name)
                    .map(str::to_owned)
                    .ok_or_else(|| io::Error::other(format!("Missing package file {name}")))
            };
            new_packages.push(StoredArticlePackage {
                attempt_id: attempt_id.clone(),
                article_id: record.id.clone(),
                platform: platform.into(),
                proposal_version,
                package_digest: bundle.digest().into(),
                manifest_json: required("manifest.json")?,
                article_md: required("article.md")?,
                article_html: bundle.file_utf8("article.html").map(str::to_owned),
                checklist_md: required("checklist.md")?,
                supervised_draft_json: bundle.file_utf8("supervised-draft.json").map(str::to_owned),
                created_at: created_at.to_string(),
            });
            workspace.attempts.push(Attempt {
                id: attempt_id.clone(),
                kind: "publish_package".into(),
                experiment_id: Some(experiment_id.clone()),
                proposal_version: Some(proposal_version),
                snapshot: json!({
                    "experiment_id": experiment_id,
                    "proposal": proposal,
                    "package_path": format!("sqlite://article_packages/{attempt_id}"),
                }),
                brief_markdown: "Publication package prepared for the founder.\n".into(),
                execution_refs: vec![],
                returns: vec![],
                reviews: vec![],
                reconciliations: vec![],
                publish_package: Some(PackageReference {
                    content: PackageContent::Article {
                        article_id: record.id.clone(),
                    },
                    platform: platform.into(),
                    digest: bundle.digest().into(),
                }),
                supervised_draft_history: vec![],
                draft_reviews: vec![],
                created_at,
            });
            attempt_id
        };
        packages.push(ArticlePackaged {
            platform: platform.into(),
            attempt_id,
            package_digest: bundle.digest().into(),
            supervised_draft: bundle.file_utf8("supervised-draft.json").is_some(),
            editor_url: platforms::supervised_draft_editor_url(platform).map(str::to_owned),
            files: [
                "manifest.json",
                "article.md",
                "article.html",
                "checklist.md",
                "supervised-draft.json",
            ]
            .into_iter()
            .filter(|name| bundle.file_utf8(name).is_some())
            .map(str::to_owned)
            .collect(),
        });
    }
    if !new_packages.is_empty() {
        workspace.revision += 1;
        store
            .commit_workspace_with_article_packages(expected, &workspace, &new_packages)
            .await?;
    }
    Ok((experiment_id, workspace.revision, packages))
}

pub(crate) fn latest_article_attempt<'a>(
    workspace: &'a Workspace,
    experiment_id: &str,
    article_id: &str,
    platform: &str,
) -> Option<&'a Attempt> {
    latest_package_attempt(workspace, |attempt| {
        attempt.experiment_id.as_deref() == Some(experiment_id)
            && attempt.publish_package.as_ref().is_some_and(|package| {
                package.platform == platform
                    && matches!(&package.content, PackageContent::Article { article_id: id } if id == article_id)
            })
    })
}

fn parse_stored_article(record: &StoredArticle) -> Result<Article> {
    let title = serde_json::to_string(&record.title)?;
    let tags = serde_json::to_string(&record.tags)?;
    let mut source = format!("---\ntitle: {title}\ntags: {tags}\n");
    for (name, value) in [
        ("summary", record.summary.as_deref()),
        ("category", record.category.as_deref()),
        ("cover", record.cover.as_deref()),
    ] {
        if let Some(value) = value {
            let quoted = serde_json::to_string(value)?;
            source.push_str(&format!("{name}: {quoted}\n"));
        }
    }
    source.push_str("---\n");
    source.push_str(&record.body_markdown);
    Article::parse_inline(record.id.clone(), source)
}

fn authorized_package<'a>(
    workspace: &'a Workspace,
    experiment_id: &str,
    proposal_version: u32,
) -> Result<&'a Experiment> {
    let experiment = marketing::authorized_preparation(workspace, experiment_id, proposal_version)
        .map_err(conflict)?;
    for attempt in workspace
        .attempts
        .iter()
        .filter(|attempt| attempt.experiment_id.as_deref() == Some(experiment_id))
    {
        marketing::ensure_draft_outcome_resolved(attempt).map_err(conflict)?;
    }
    Ok(experiment)
}

#[derive(Debug, Serialize)]
pub struct PublishStatus {
    pub attempt_id: String,
    pub experiment_id: Option<String>,
    pub platform: Option<String>,
    pub article_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_id: Option<String>,
    pub proposal_version: Option<u32>,
    pub current_proposal_version: Option<u32>,
    pub stale: bool,
    pub package_digest: Option<String>,
    pub state: &'static str,
    pub unresolved_unknown: bool,
    pub event_count: usize,
    pub draft_id: Option<String>,
    pub draft_url: Option<String>,
    pub public_url: Option<String>,
}

/// Summarize publication handoffs without changing the workspace.
pub fn status(
    workspace: &Workspace,
    experiment_filter: Option<&str>,
    attempt_filter: Option<&str>,
) -> Vec<PublishStatus> {
    status_filtered(workspace, experiment_filter, attempt_filter, None)
}

pub fn status_filtered(
    workspace: &Workspace,
    experiment_filter: Option<&str>,
    attempt_filter: Option<&str>,
    platform_filter: Option<&str>,
) -> Vec<PublishStatus> {
    workspace
        .attempts
        .iter()
        .filter(|attempt| attempt.kind == "publish_package")
        .filter(|attempt| {
            experiment_filter.is_none_or(|id| attempt.experiment_id.as_deref() == Some(id))
        })
        .filter(|attempt| attempt_filter.is_none_or(|id| attempt.id == id))
        .filter(|attempt| {
            platform_filter.is_none_or(|platform| {
                attempt
                    .publish_package
                    .as_ref()
                    .is_some_and(|package| package.platform == platform)
            })
        })
        .map(|attempt| {
            let package = attempt.publish_package.as_ref();
            let (article_id, video_id) = match package.map(|item| &item.content) {
                Some(PackageContent::Article { article_id }) => (Some(article_id.clone()), None),
                Some(PackageContent::Video { video_id }) => (None, Some(video_id.clone())),
                None => (None, None),
            };
            let current_proposal_version = attempt
                .experiment_id
                .as_deref()
                .and_then(|id| workspace.experiments.iter().find(|item| item.id == id))
                .and_then(|experiment| experiment.proposals.last())
                .map(|proposal| proposal.version);
            let action = workspace
                .experiments
                .iter()
                .flat_map(|experiment| &experiment.actions)
                .find(|action| action.publish_attempt_id.as_deref() == Some(attempt.id.as_str()));
            let latest = attempt.supervised_draft_history.last();
            let unresolved_unknown = latest.is_some_and(|event| {
                event.state == SupervisedDraftState::Unknown && event.reconciliation_of.is_none()
            });
            let state = if action.is_some() {
                "confirmed_public"
            } else if latest.is_some_and(|event| {
                event.state == SupervisedDraftState::Unknown && event.reconciliation_of.is_some()
            }) {
                "reconciled"
            } else {
                match latest.map(|event| &event.state) {
                    Some(SupervisedDraftState::PreparedInEditor) => "prepared_in_editor",
                    Some(SupervisedDraftState::VerifiedDraft) => "verified_draft",
                    Some(SupervisedDraftState::Unknown) => "unknown",
                    None => "packaged",
                }
            };
            PublishStatus {
                attempt_id: attempt.id.clone(),
                experiment_id: attempt.experiment_id.clone(),
                platform: package.map(|item| item.platform.clone()),
                article_id,
                video_id,
                proposal_version: attempt.proposal_version,
                current_proposal_version,
                stale: attempt.proposal_version != current_proposal_version,
                package_digest: package.map(|item| item.digest.clone()),
                state,
                unresolved_unknown,
                event_count: attempt.supervised_draft_history.len(),
                draft_id: latest.and_then(|event| event.draft_id.clone()),
                draft_url: latest.and_then(|event| event.draft_url.clone()),
                public_url: action.map(|item| item.reference.clone()),
            }
        })
        .collect()
}

pub async fn import_article(
    store: &BusinessStore,
    data_dir: &Path,
    path: &Path,
) -> Result<ArticleRecord> {
    let article = Article::read(path)?;
    let mut workspace = store.load_workspace(LOCAL_WORKSPACE_ID).await?;
    if save_article(&mut workspace, data_dir, &article)? {
        commit(store, &mut workspace).await?;
    }
    Ok(article.record)
}

pub async fn package(
    store: &BusinessStore,
    data_dir: &Path,
    request: PackageRequest<'_>,
) -> Result<Packaged> {
    let adapter = platforms::lookup(request.platform)?;
    let mut workspace = store.load_workspace(LOCAL_WORKSPACE_ID).await?;
    let experiment = authorized_package(&workspace, request.experiment_id, request.version)?;
    let article = match workspace
        .articles
        .iter()
        .find(|a| request.article == OsStr::new(&a.id))
    {
        Some(record) => read_article(data_dir, record)?,
        None => Article::read(Path::new(request.article))?,
    };
    let bundle = Bundle::build_for_proposal(&article, adapter, Some(request.version))?;
    // Stage the export before CAS, then make it visible only after approval and
    // the matching attempt are durable. Repeating the command reuses that attempt.
    let export = bundle.stage(request.out)?;
    let existing = package_attempt(
        &workspace,
        request.experiment_id,
        request.version,
        bundle.digest(),
    );
    let attempt_id = if let Some(attempt) = existing {
        attempt.id.clone()
    } else {
        let attempt = new_package_attempt(
            &workspace,
            experiment,
            PackageReference {
                content: PackageContent::Article {
                    article_id: article.record.id.clone(),
                },
                platform: request.platform.into(),
                digest: bundle.digest().into(),
            },
        );
        let id = attempt.id.clone();
        save_article(&mut workspace, data_dir, &article)?;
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

fn new_package_attempt(
    workspace: &Workspace,
    experiment: &Experiment,
    package: PackageReference,
) -> Attempt {
    let proposal = experiment.proposals.last().expect("approved proposal");
    Attempt {
        id: next_id("attempt", workspace.attempts.len()),
        kind: "publish_package".into(),
        experiment_id: Some(experiment.id.clone()),
        proposal_version: Some(proposal.version),
        snapshot: json!({"experiment_id": experiment.id, "proposal": proposal}),
        brief_markdown: "Publication package prepared for the founder.\n".into(),
        execution_refs: vec![],
        returns: vec![],
        reviews: vec![],
        reconciliations: vec![],
        publish_package: Some(package),
        supervised_draft_history: vec![],
        draft_reviews: vec![],
        created_at: now(),
    }
}

pub async fn record(
    store: &BusinessStore,
    experiment_id: &str,
    version: u32,
    package_digest: &str,
    url: &str,
) -> Result<Action> {
    record_with_revision(store, experiment_id, version, package_digest, url)
        .await
        .map(|(action, _)| action)
}

pub async fn record_with_revision(
    store: &BusinessStore,
    experiment_id: &str,
    version: u32,
    package_digest: &str,
    url: &str,
) -> Result<(Action, i64)> {
    if !https_url(url) {
        return Err(invalid("Publication requires an absolute HTTPS URL"));
    }
    if !is_digest(package_digest) {
        return Err(invalid(
            "Package digest must be a lowercase SHA-256 hex string",
        ));
    }
    let mut workspace = store.load_workspace(LOCAL_WORKSPACE_ID).await?;
    let attempt = package_attempt(&workspace, experiment_id, version, package_digest)
        .ok_or_else(|| BusinessError::NotFound("No package for this proposal version".into()))?;
    marketing::ensure_draft_outcome_resolved(attempt).map_err(conflict)?;
    if attempt
        .publish_package
        .as_ref()
        .is_some_and(|package| package.platform == platforms::WECHAT_CHANNELS)
        && attempt
            .supervised_draft_history
            .last()
            .is_none_or(|event| event.state != SupervisedDraftState::VerifiedDraft)
    {
        return Err(PublishError::Conflict(
            "WeChat Channels publication requires a verified_draft for this package".into(),
        ));
    }
    let attempt_id = attempt.id.clone();
    let index = workspace
        .experiments
        .iter()
        .position(|experiment| experiment.id == experiment_id)
        .ok_or_else(|| BusinessError::NotFound("Experiment not found".into()))?;
    if let Some(action) = workspace.experiments[index]
        .actions
        .iter()
        .find(|action| action.publish_attempt_id.as_deref() == Some(attempt_id.as_str()))
    {
        if action.reference == url {
            return Ok((action.clone(), workspace.revision));
        }
        return Err(BusinessError::Conflict("Package already has a recorded URL".into()).into());
    }
    marketing::apply(
        &mut workspace,
        Command::RecordAction {
            experiment_id: experiment_id.into(),
            version,
            reference: url.into(),
            note: format!("Founder-supplied publication URL for package SHA-256 {package_digest}"),
            self_prepared: true,
        },
    )?;
    let action = workspace.experiments[index]
        .actions
        .last_mut()
        .expect("recorded action");
    action.publish_attempt_id = Some(attempt_id);
    let action = action.clone();
    commit(store, &mut workspace).await?;
    Ok((action, workspace.revision))
}

pub async fn transition_draft(store: &BusinessStore, command: Command) -> Result<()> {
    let mut workspace = store.load_workspace(LOCAL_WORKSPACE_ID).await?;
    let applied = marketing::apply(&mut workspace, command)?;
    if applied.changed {
        commit(store, &mut workspace).await?;
    }
    Ok(())
}

fn package_attempt<'a>(
    workspace: &'a Workspace,
    experiment_id: &str,
    version: u32,
    digest: &str,
) -> Option<&'a Attempt> {
    latest_package_attempt(workspace, |attempt| {
        attempt.experiment_id.as_deref() == Some(experiment_id)
            && attempt.proposal_version == Some(version)
            && attempt
                .publish_package
                .as_ref()
                .is_some_and(|package| package.digest == digest)
    })
}

fn latest_package_attempt(
    workspace: &Workspace,
    mut matches: impl FnMut(&Attempt) -> bool,
) -> Option<&Attempt> {
    workspace
        .attempts
        .iter()
        .rev()
        .find(|attempt| attempt.kind == "publish_package" && matches(attempt))
}

fn save_article(workspace: &mut Workspace, data_dir: &Path, article: &Article) -> Result<bool> {
    if workspace.articles.iter().any(|a| a.id == article.record.id) {
        return Ok(false);
    }
    put_content(data_dir, &article.source)?;
    for bytes in &article.asset_bytes {
        put_content(data_dir, bytes)?;
    }
    workspace.articles.push(article.record.clone());
    Ok(true)
}

fn read_article(data_dir: &Path, record: &ArticleRecord) -> Result<Article> {
    let source = read_content(data_dir, &record.source_sha256)?;
    let article = Article::parse(source, |_, index| {
        let asset = record
            .assets
            .get(index)
            .ok_or_else(|| invalid("Imported article image metadata is incomplete"))?;
        read_content(data_dir, &asset.sha256)
    })?;
    if article.metadata() != record {
        return Err(invalid(
            "Imported article content does not match its metadata",
        ));
    }
    Ok(article)
}

fn read_content(data_dir: &Path, digest: &str) -> Result<Vec<u8>> {
    if !is_digest(digest) {
        return Err(invalid("Invalid stored content digest"));
    }
    let bytes = fs::read(data_dir.join("files").join(digest))?;
    if sha256(&bytes) != digest {
        return Err(invalid("Stored file does not match its SHA-256 digest"));
    }
    Ok(bytes)
}

/// Read text from the exact archived CLI package, whose digest covers the
/// length-prefixed files. Never regenerate older evidence with current adapters.
pub(crate) fn read_package_text(
    data_dir: &Path,
    digest: &str,
) -> Result<std::collections::BTreeMap<String, String>> {
    fn take<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
        let (length, bytes) = rest.split_at_checked(8)?;
        let length = usize::try_from(u64::from_be_bytes(length.try_into().ok()?)).ok()?;
        let (part, remaining) = bytes.split_at_checked(length)?;
        *rest = remaining;
        Some(part)
    }

    let bytes = read_content(data_dir, digest)?;
    let mut rest = bytes.as_slice();
    let mut files = std::collections::BTreeMap::new();
    while !rest.is_empty() {
        let name = take(&mut rest)
            .and_then(|part| std::str::from_utf8(part).ok())
            .ok_or_else(|| invalid("Invalid archived package path"))?;
        let contents = take(&mut rest).ok_or_else(|| invalid("Invalid archived package file"))?;
        if matches!(
            name,
            "manifest.json" | "article.md" | "article.html" | "checklist.md"
        ) {
            let text = std::str::from_utf8(contents)
                .map_err(|_| invalid("Invalid archived package text"))?;
            files.insert(name.into(), text.into());
        }
    }
    Ok(files)
}

pub(crate) fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

async fn commit(store: &BusinessStore, workspace: &mut Workspace) -> Result<()> {
    let expected = workspace.revision;
    workspace.revision += 1;
    store.commit_workspace(expected, workspace).await?;
    Ok(())
}

pub(crate) fn https_url(url: &str) -> bool {
    if !url.starts_with("https://")
        || !url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b))
        || url.matches('#').count() > 1
        || url.split('%').skip(1).any(|rest| {
            !rest
                .as_bytes()
                .get(..2)
                .is_some_and(|escape| escape.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return false;
    }
    let (target, _) = url.split_once('#').unwrap_or((url, ""));
    let Ok(uri) = target.parse::<axum::http::Uri>() else {
        return false;
    };
    if uri.scheme_str() != Some("https") {
        return false;
    }
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host();
    let Some(port) = authority.as_str().strip_prefix(host) else {
        return false;
    };
    if !port.is_empty()
        && !port.strip_prefix(':').is_some_and(|port| {
            port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
        })
    {
        return false;
    }
    if let Some(address) = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
    {
        return address.parse::<Ipv6Addr>().is_ok();
    }
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::https_url;

    #[test]
    fn https_url_accepts_ipv6_and_percent_encoded_paths() {
        assert!(https_url("https://[2001:db8::1]:443/a?x=1#title"));
        assert!(https_url("https://example.com/%E4%B8%AD"));
        assert!(!https_url("https://[broken]/article"));
        assert!(!https_url("https://example.com:65536/article"));
    }
}
