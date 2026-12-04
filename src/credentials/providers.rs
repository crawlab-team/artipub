use super::{
    Actor, Error, ImportResult, Payload, Provider, Result, Store, TargetAction, target_segment,
};
use crate::campaign::{Bluesky, GitHubReleases, provider_client};
use crate::linkedin::LinkedIn;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use std::{future::Future, pin::Pin};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::Url;
use zeroize::Zeroizing;

mod wechat;

pub struct Verification {
    pub identity: VerifiedIdentity,
    pub expires_at: Option<OffsetDateTime>,
}

pub enum VerifiedIdentity {
    Bluesky {
        handle: String,
    },
    GitHub {
        login: String,
    },
    LinkedInApp,
    BrowserSession {
        account_id: String,
    },
    XApp,
    WechatApp,
    XMember {
        user_id: String,
    },
    LinkedInMember {
        sub: String,
    },
    Vercel {
        project_name: String,
        project_id: String,
    },
}

impl VerifiedIdentity {
    pub(super) fn import_account(&self) -> Option<&str> {
        match self {
            Self::Bluesky { handle } => Some(handle),
            Self::GitHub { login } => Some(login),
            Self::LinkedInApp => Some("oauth:app"),
            Self::BrowserSession { account_id } => Some(account_id),
            Self::LinkedInMember { sub, .. } => Some(sub),
            Self::XApp => Some("oauth:app"),
            Self::XMember { user_id } => Some(user_id),
            Self::Vercel { .. } | Self::WechatApp => None,
        }
    }

    pub(super) fn display_label(&self, payload: &Payload) -> Result<String> {
        const MAX: usize = 128;
        let secret = payload.secret();
        let safe = |text: &str| {
            !text.trim().is_empty()
                && !text
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
                && secret.is_none_or(|secret| !text.contains(secret))
        };
        match (self, payload) {
            (
                Self::BrowserSession { account_id },
                Payload::BrowserSession {
                    site,
                    account_id: expected,
                    ..
                },
            ) if account_id == expected => Ok(format!("{site}:{account_id}")),
            (Self::Bluesky { handle }, Payload::Bluesky { identifier, .. })
                if handle == identifier && safe(handle) =>
            {
                Ok(handle.chars().take(MAX).collect())
            }
            (Self::GitHub { login }, Payload::GitHub { .. })
                if safe(login) && login.chars().count() <= MAX =>
            {
                Ok(login.clone())
            }
            (Self::LinkedInApp, Payload::LinkedInApp { .. }) => Ok("LinkedIn OAuth app".into()),
            (
                Self::LinkedInMember { sub },
                Payload::LinkedInMember {
                    person_urn,
                    refresh_token,
                    ..
                },
            ) if person_urn.strip_prefix("urn:li:person:") == Some(sub.as_str())
                && super::valid_linkedin_subject(sub)
                && safe(sub)
                && refresh_token
                    .as_ref()
                    .is_none_or(|token| !sub.contains(token)) =>
            {
                Ok(person_urn.clone())
            }
            (Self::XApp, Payload::XApp { .. }) => Ok("X OAuth app".into()),
            (Self::WechatApp, Payload::WechatApp { app_id, .. }) => {
                let label = format!("WeChat OA ({})", app_id.trim());
                if !safe(&label) || label.chars().count() > MAX {
                    return Err(Error::Invalid);
                }
                Ok(label)
            }
            (
                Self::XMember { user_id },
                Payload::XMember {
                    user_id: expected,
                    refresh_token,
                    ..
                },
            ) if user_id == expected && crate::x::valid_id(user_id) => {
                let label = format!("x:{user_id}");
                if !safe(&label) || label.contains(refresh_token.as_str()) {
                    return Err(Error::ProviderUnavailable);
                }
                Ok(label)
            }
            (
                Self::Vercel {
                    project_name,
                    project_id,
                },
                Payload::Vercel {
                    project_id: approved_id,
                    ..
                },
            ) if project_id == approved_id && safe(project_name) && safe(project_id) => {
                let available = MAX
                    .checked_sub(project_id.chars().count() + 3)
                    .filter(|length| *length > 0)
                    .ok_or(Error::ProviderUnavailable)?;
                let name: String = project_name.trim().chars().take(available).collect();
                Ok(format!("{name} ({project_id})"))
            }
            _ => Err(Error::ProviderUnavailable),
        }
    }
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
            let identity = match payload {
                Payload::Bluesky {
                    identifier,
                    password,
                } => VerifiedIdentity::Bluesky {
                    handle: Bluesky::stored(identifier, password)?
                        .verify_credential()
                        .await?,
                },
                Payload::GitHub { token } => VerifiedIdentity::GitHub {
                    login: GitHubReleases::stored(token)?.verify_credential().await?,
                },
                Payload::Vercel {
                    project_id,
                    team_id,
                    token,
                } => {
                    let project = vercel_project(project_id, team_id.as_deref(), token).await?;
                    VerifiedIdentity::Vercel {
                        project_name: project.name,
                        project_id: project.id,
                    }
                }
                Payload::LinkedInApp { .. } => VerifiedIdentity::LinkedInApp,
                Payload::WechatApp { app_id, app_secret } => {
                    let identity = VerifiedIdentity::WechatApp;
                    identity.display_label(payload)?;
                    wechat::verify(app_id.trim(), app_secret).await?;
                    identity
                }
                Payload::XApp { .. } | Payload::XMember { .. } | Payload::BrowserSession { .. } => {
                    return Err(Error::Target);
                }
                Payload::LinkedInMember { .. } => return LinkedIn::live()?.verify(payload).await,
            };
            Ok(Verification {
                identity,
                expires_at: None,
            })
        })
    }
}

impl Verifier for LinkedIn {
    fn verify<'a>(
        &'a self,
        payload: &'a Payload,
    ) -> Pin<Box<dyn Future<Output = Result<Verification>> + Send + 'a>> {
        Box::pin(async move {
            payload.validate()?;
            match payload {
                Payload::LinkedInApp { .. } => Ok(Verification {
                    identity: VerifiedIdentity::LinkedInApp,
                    expires_at: None,
                }),
                Payload::LinkedInMember {
                    access_token,
                    expires_at,
                    ..
                } => {
                    let expires =
                        OffsetDateTime::parse(expires_at, &Rfc3339).map_err(|_| Error::Invalid)?;
                    if expires <= OffsetDateTime::now_utc() {
                        return Err(Error::ProviderExpired);
                    }
                    linkedin_member_check(payload, self.userinfo(access_token).await?)
                }
                _ => Err(Error::Target),
            }
        })
    }
}

pub(super) fn linkedin_member_check(payload: &Payload, sub: String) -> Result<Verification> {
    let Payload::LinkedInMember { expires_at, .. } = payload else {
        return Err(Error::Target);
    };
    let identity = VerifiedIdentity::LinkedInMember { sub };
    identity.display_label(payload)?;
    let expires = OffsetDateTime::parse(expires_at, &Rfc3339).map_err(|_| Error::Invalid)?;
    Ok(Verification {
        identity,
        expires_at: Some(expires),
    })
}

pub(crate) fn check_status(status: StatusCode) -> Result<()> {
    match status.as_u16() {
        200..=299 => Ok(()),
        401 | 403 => Err(Error::ProviderAuthentication),
        _ => Err(Error::ProviderUnavailable),
    }
}

impl Store {
    pub(crate) async fn publish_linkedin<T>(
        &self,
        actor: &Actor,
        id: &str,
        run: impl AsyncFnOnce(&str, &str) -> Result<T>,
    ) -> Result<T> {
        let admitted = self
            .admit(actor, id, TargetAction::PublishPost, |payload| {
                matches!(payload, Payload::LinkedInMember { .. })
            })
            .await?;
        let result = match &admitted.payload {
            Payload::LinkedInMember {
                person_urn,
                access_token,
                ..
            } => run(person_urn, access_token).await,
            _ => Err(Error::Target),
        };
        if let Err(error) = self
            .finish(
                &admitted,
                result.as_ref().map(|_| ()).map_err(|error| *error),
            )
            .await
        {
            return Err(
                if result.is_ok() || matches!(result, Err(Error::PublishUnknown)) {
                    Error::PublishUnknown
                } else {
                    error
                },
            );
        }
        result
    }

    pub(super) async fn use_linkedin_app<T>(
        &self,
        actor: &Actor,
        id: &str,
        version: i32,
        run: impl AsyncFnOnce(&str, &str, &str) -> Result<T>,
    ) -> Result<T> {
        let admitted = self
            .admit(actor, id, TargetAction::LinkedInOAuth, |payload| {
                matches!(payload, Payload::LinkedInApp { .. })
            })
            .await?;
        let result = match &admitted.payload {
            Payload::LinkedInApp {
                client_id,
                client_secret,
                redirect_uri,
            } if admitted.version == version => run(client_id, client_secret, redirect_uri).await,
            _ => Err(Error::Target),
        };
        self.finish(
            &admitted,
            result.as_ref().map(|_| ()).map_err(|error| *error),
        )
        .await?;
        result
    }

    pub(crate) async fn use_monitoring<T>(
        &self,
        id: &str,
        provider: Provider,
        run: impl AsyncFnOnce(&Payload) -> Result<T>,
    ) -> Result<T> {
        let admitted = self
            .admit(
                &Actor::system(),
                id,
                TargetAction::MonitoringFetch,
                |payload| {
                    payload.provider() == Ok(provider)
                        && matches!(provider, Provider::Bluesky | Provider::Vercel)
                },
            )
            .await?;
        let result = run(&admitted.payload).await;
        self.finish(
            &admitted,
            result.as_ref().map(|_| ()).map_err(|error| *error),
        )
        .await?;
        result
    }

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
            } => vercel_project(project_id, team_id.as_deref(), token)
                .await
                .map(|_| ()),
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
    name: String,
    account_id: String,
}

async fn vercel_project(project: &str, team: Option<&str>, token: &str) -> Result<Project> {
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
        Ok(found)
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
