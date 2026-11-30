use super::{Actor, Error, ImportResult, Payload, Result, Store, TargetAction, target_segment};
use crate::campaign::{Bluesky, GitHubReleases, provider_client};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use std::{future::Future, pin::Pin};
use time::OffsetDateTime;
use url::Url;
use zeroize::Zeroizing;

pub struct Verification {
    pub account: Option<String>,
    pub expires_at: Option<OffsetDateTime>,
}

pub trait Verifier: Send + Sync {
    fn verify<'a>(
        &'a self,
        payload: &'a Payload,
    ) -> Pin<Box<dyn Future<Output = Result<Verification>> + Send + 'a>>;
}

pub struct LiveVerifier;

impl Verifier for LiveVerifier {
    fn verify<'a>(
        &'a self,
        payload: &'a Payload,
    ) -> Pin<Box<dyn Future<Output = Result<Verification>> + Send + 'a>> {
        Box::pin(async move {
            payload.validate()?;
            let account = match payload {
                Payload::Bluesky {
                    identifier,
                    password,
                } => {
                    Bluesky::stored(identifier, password)?
                        .verify_credential()
                        .await?;
                    Some(identifier.clone())
                }
                Payload::GitHub { token } => {
                    Some(GitHubReleases::stored(token)?.verify_credential().await?)
                }
                Payload::Vercel {
                    project_id,
                    team_id,
                    token,
                } => {
                    vercel_project(project_id, team_id.as_deref(), token).await?;
                    None
                }
            };
            Ok(Verification {
                account,
                expires_at: None,
            })
        })
    }
}

pub(crate) fn check_status(status: StatusCode) -> Result<()> {
    match status.as_u16() {
        200..=299 => Ok(()),
        401 | 403 => Err(Error::ProviderAuthentication),
        _ => Err(Error::ProviderUnavailable),
    }
}

impl Store {
    /// Import the selected environment values with injectable, read-only verification.
    pub async fn import_environment(
        &self,
        handle: Option<&str>,
        password: Option<&str>,
        github: Option<&str>,
        verifier: &dyn Verifier,
    ) -> Result<Vec<ImportResult>> {
        let mut inputs = Vec::new();
        match (handle, password) {
            (Some(handle), Some(password)) => inputs.push(Payload::Bluesky {
                identifier: handle
                    .strip_prefix('@')
                    .unwrap_or(handle)
                    .to_ascii_lowercase(),
                password: password.to_owned(),
            }),
            (None, None) => {}
            _ => return Err(Error::PartialBluesky),
        }
        if let Some(token) = github {
            inputs.push(Payload::GitHub {
                token: token.to_owned(),
            });
        }
        let mut verified = Vec::new();
        let mut skipped = Vec::new();
        for input in inputs {
            input.validate()?;
            if let Payload::Bluesky { identifier, .. } = &input
                && let Some(existing) = self
                    .existing_env_import(Provider::Bluesky, identifier)
                    .await?
            {
                skipped.push(existing);
                continue;
            }
            let checked = verifier.verify(&input).await?;
            verified.push((input, checked));
        }
        skipped.extend(self.import_verified(&verified).await?);
        Ok(skipped)
    }

    pub async fn import_env(&self, verifier: &dyn Verifier) -> Result<Vec<ImportResult>> {
        let handle = read_env("BLUESKY_HANDLE")?;
        let password = read_env("BLUESKY_APP_PASSWORD")?;
        let github = read_env("GITHUB_TOKEN")?;
        self.import_environment(
            handle.as_deref().map(String::as_str),
            password.as_deref().map(String::as_str),
            github.as_deref().map(String::as_str),
            verifier,
        )
        .await
    }

    /// Run a trusted server operation against the approved Bluesky account.
    pub async fn use_bluesky<T>(
        &self,
        actor: &Actor,
        id: &str,
        handle: &str,
        run: impl AsyncFnOnce(Bluesky) -> Result<T>,
    ) -> Result<T> {
        let admitted = self.admit(actor, id, TargetAction::PublishPost, |payload| {
            matches!(payload, Payload::Bluesky { identifier, .. } if identifier == handle)
        }).await?;
        let result = match &admitted.payload {
            Payload::Bluesky {
                identifier,
                password,
            } => match Bluesky::stored(identifier, password) {
                Ok(client) => run(client).await,
                Err(error) => Err(error),
            },
            _ => Err(Error::Target),
        };
        self.finish(
            &admitted,
            result.as_ref().map(|_| ()).map_err(|error| *error),
        )
        .await?;
        result
    }

    pub(crate) async fn use_github<T>(
        &self,
        actor: &Actor,
        id: &str,
        account: &str,
        run: impl AsyncFnOnce(GitHubReleases) -> Result<T>,
    ) -> Result<T> {
        let admitted = self
            .admit(actor, id, TargetAction::PublishRelease, |payload| {
                matches!(payload, Payload::GitHub { .. })
            })
            .await?;
        let result = async {
            let Payload::GitHub { token } = &admitted.payload else {
                return Err(Error::Target);
            };
            let client = GitHubReleases::stored(token)?;
            if !client
                .verify_credential()
                .await?
                .eq_ignore_ascii_case(account)
            {
                return Err(Error::Target);
            }
            run(client).await
        }
        .await;
        self.finish(
            &admitted,
            result.as_ref().map(|_| ()).map_err(|error| *error),
        )
        .await?;
        result
    }

    /// Read the project bound to an approved server target. The result contains no provider body.
    pub async fn use_vercel(
        &self,
        actor: &Actor,
        id: &str,
        approved_project: &str,
        approved_team: Option<&str>,
    ) -> Result<()> {
        let admitted = self
            .admit(actor, id, TargetAction::ReadProject, |payload| {
                matches!(payload, Payload::Vercel { project_id, team_id, .. }
                if project_id == approved_project && team_id.as_deref() == approved_team)
            })
            .await?;
        let result = match &admitted.payload {
            Payload::Vercel {
                project_id,
                team_id,
                token,
            } => vercel_project(project_id, team_id.as_deref(), token).await,
            _ => Err(Error::Target),
        };
        self.finish(&admitted, result).await?;
        result
    }
}

fn read_env(name: &str) -> Result<Option<Zeroizing<String>>> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(Zeroizing::new(value))),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(Error::Invalid),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    id: String,
    account_id: String,
}

async fn vercel_project(project: &str, team: Option<&str>, token: &str) -> Result<()> {
    if !target_segment(project) || !team.is_none_or(target_segment) {
        return Err(Error::Invalid);
    }
    let client = provider_client(Client::builder())
        .build()
        .map_err(|_| Error::ProviderUnavailable)?;
    let mut url = Url::parse("https://api.vercel.com/v9/projects/").expect("fixed provider URL");
    url.path_segments_mut()
        .expect("HTTPS URL")
        .pop_if_empty()
        .push(project);
    if let Some(team) = team {
        url.query_pairs_mut().append_pair("teamId", team);
    }
    let found: Project = vercel_read(&client, url, token).await?;
    let expected_account = match team {
        Some(team) => team.to_owned(),
        None => {
            #[derive(Deserialize)]
            struct User {
                id: String,
            }
            #[derive(Deserialize)]
            struct Account {
                user: User,
            }
            let account: Account = vercel_read(
                &client,
                Url::parse("https://api.vercel.com/v2/user").expect("fixed provider URL"),
                token,
            )
            .await?;
            account.user.id
        }
    };
    if found.id == project && found.account_id == expected_account && !expected_account.is_empty() {
        Ok(())
    } else {
        Err(Error::Target)
    }
}

async fn vercel_read<T: serde::de::DeserializeOwned>(
    client: &Client,
    url: Url,
    token: &str,
) -> Result<T> {
    let response = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| Error::ProviderUnavailable)?;
    check_status(response.status())?;
    let bytes = Zeroizing::new(
        crate::campaign::bounded_body(response, 1024 * 1024)
            .await
            .map_err(|_| Error::ProviderUnavailable)?,
    );
    serde_json::from_slice(&bytes).map_err(|_| Error::ProviderUnavailable)
}
