pub mod auth;
pub mod crypto;
pub mod http;
pub mod providers;
mod store;

pub use store::{AuditFilter, AuditPage, Credential, Database, ImportResult, Store};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use zeroize::{Zeroize, Zeroizing};

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Invalid credential input")]
    Invalid,
    #[error("Credential not found")]
    NotFound,
    #[error("Credential version changed")]
    Conflict,
    #[error("Credential is unavailable for use")]
    Unavailable,
    #[error("Credential target does not match")]
    Target,
    #[error("Credential master key is missing, malformed, or inactive")]
    Key,
    #[error("Credential master key needs rotation")]
    KeyLimit,
    #[error("Credential envelope could not be authenticated")]
    Envelope,
    #[error("Credential database operation failed")]
    Database,
    #[error("Secure randomness is unavailable")]
    Random,
    #[error("Provider did not authenticate the credential")]
    ProviderAuthentication,
    #[error("Provider credential has expired")]
    ProviderExpired,
    #[error("Provider verification failed temporarily")]
    ProviderUnavailable,
    #[error("LinkedIn approval hash does not match the post")]
    ApprovalMismatch,
    #[error("LinkedIn publication outcome is unknown. Check LinkedIn before trying again")]
    PublishUnknown,
    #[error("Set both BLUESKY_HANDLE and BLUESKY_APP_PASSWORD")]
    PartialBluesky,
}

impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::Database
    }
}

impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid_input",
            Self::NotFound => "not_found",
            Self::Conflict => "version_conflict",
            Self::Unavailable => "credential_unavailable",
            Self::Target => "target_mismatch",
            Self::Key => "master_key_unavailable",
            Self::KeyLimit => "master_key_limit",
            Self::Envelope => "invalid_envelope",
            Self::Database => "database_error",
            Self::Random => "randomness_unavailable",
            Self::ProviderAuthentication => "provider_authentication",
            Self::ProviderExpired => "provider_expired",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::ApprovalMismatch => "approval_mismatch",
            Self::PublishUnknown => "publish_unknown",
            Self::PartialBluesky => "partial_bluesky_environment",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Bluesky,
    #[serde(rename = "github")]
    GitHub,
    #[serde(rename = "linkedin")]
    LinkedIn,
    Vercel,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bluesky => "bluesky",
            Self::GitHub => "github",
            Self::LinkedIn => "linkedin",
            Self::Vercel => "vercel",
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::Bluesky => "app_password",
            Self::GitHub | Self::Vercel => "api_token",
            Self::LinkedIn => "oauth_token",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "bluesky" => Ok(Self::Bluesky),
            "github" => Ok(Self::GitHub),
            "linkedin" => Ok(Self::LinkedIn),
            "vercel" => Ok(Self::Vercel),
            _ => Err(Error::Invalid),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Create,
    Rotate,
    Revoke,
    UseStarted,
    Use,
    HealthCheck,
    KekRotate,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Rotate => "rotate",
            Self::Revoke => "revoke",
            Self::UseStarted => "use_started",
            Self::Use => "use",
            Self::HealthCheck => "health_check",
            Self::KekRotate => "kek_rotate",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetAction {
    PublishPost,
    PublishRelease,
    ReadProject,
    PublishDraft,
    MonitoringFetch,
    LinkedInOAuth,
    LinkedInVerify,
}

impl TargetAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::PublishPost => "publish.post",
            Self::PublishRelease => "publish.release",
            Self::ReadProject => "vercel.read_project",
            Self::PublishDraft => "publish.draft",
            Self::MonitoringFetch => "monitoring.fetch",
            Self::LinkedInOAuth => "linkedin.oauth",
            Self::LinkedInVerify => "linkedin.verify",
        }
    }
}

#[derive(Clone)]
pub struct Actor {
    kind: &'static str,
    id: String,
}

pub fn valid_actor_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id.len() <= 128
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._:/-".contains(&b))
        && !["kz_owner_", "kz_agent_", "kz_mon_"]
            .iter()
            .any(|prefix| id.contains(prefix))
        && !(id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl Actor {
    pub fn owner(id: &str) -> Result<Self> {
        Self::new("user", id)
    }
    pub fn agent(id: &str) -> Result<Self> {
        Self::new("agent", id)
    }
    pub fn system() -> Self {
        Self {
            kind: "system",
            id: "kirzner-cli".into(),
        }
    }

    fn new(kind: &'static str, id: &str) -> Result<Self> {
        if !valid_actor_id(id) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            kind,
            id: id.into(),
        })
    }
}

pub enum Payload {
    Bluesky {
        identifier: String,
        password: String,
    },
    GitHub {
        token: String,
    },
    Vercel {
        project_id: String,
        team_id: Option<String>,
        token: String,
    },
    LinkedInApp {
        client_id: String,
        client_secret: String,
        redirect_uri: String,
    },
    LinkedInMember {
        access_token: String,
        expires_at: String,
        person_urn: String,
        refresh_token: Option<String>,
    },
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payload")
            .field("provider", &self.provider())
            .finish_non_exhaustive()
    }
}

impl Drop for Payload {
    fn drop(&mut self) {
        match self {
            Self::Bluesky { password, .. } => password.zeroize(),
            Self::GitHub { token } | Self::Vercel { token, .. } => token.zeroize(),
            Self::LinkedInApp { client_secret, .. } => client_secret.zeroize(),
            Self::LinkedInMember {
                access_token,
                refresh_token,
                ..
            } => {
                access_token.zeroize();
                refresh_token.zeroize();
            }
        }
    }
}

// These fixed, ASCII field names are already in RFC 8785 sort order.
// All payload values are strings, so no number normalization is necessary.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BlueskyPayload<T> {
    identifier: T,
    password: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct GitHubPayload<T> {
    token: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct VercelPayload<T> {
    project_id: T,
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "present_string"
    )]
    team_id: Option<T>,
    token: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LinkedInAppPayload<T> {
    client_id: T,
    client_secret: T,
    redirect_uri: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LinkedInMemberPayload<T> {
    access_token: T,
    expires_at: T,
    person_urn: T,
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "present_string"
    )]
    refresh_token: Option<T>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LinkedInPayload {
    App(LinkedInAppPayload<String>),
    Member(LinkedInMemberPayload<String>),
}

fn present_string<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Payload {
    pub fn provider(&self) -> Provider {
        match self {
            Self::Bluesky { .. } => Provider::Bluesky,
            Self::GitHub { .. } => Provider::GitHub,
            Self::Vercel { .. } => Provider::Vercel,
            Self::LinkedInApp { .. } | Self::LinkedInMember { .. } => Provider::LinkedIn,
        }
    }

    pub fn parse(provider: Provider, bytes: &[u8]) -> Result<Self> {
        let payload = match provider {
            Provider::Bluesky => {
                let input: BlueskyPayload<String> =
                    serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
                Self::Bluesky {
                    identifier: input.identifier,
                    password: input.password,
                }
            }
            Provider::GitHub => {
                let input: GitHubPayload<String> =
                    serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
                Self::GitHub { token: input.token }
            }
            Provider::Vercel => {
                let input: VercelPayload<String> =
                    serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
                Self::Vercel {
                    project_id: input.project_id,
                    team_id: input.team_id,
                    token: input.token,
                }
            }
            Provider::LinkedIn => {
                match serde_json::from_slice(bytes).map_err(|_| Error::Invalid)? {
                    LinkedInPayload::App(input) => Self::LinkedInApp {
                        client_id: input.client_id,
                        client_secret: input.client_secret,
                        redirect_uri: input.redirect_uri,
                    },
                    LinkedInPayload::Member(input) => Self::LinkedInMember {
                        access_token: input.access_token,
                        expires_at: input.expires_at,
                        person_urn: input.person_urn,
                        refresh_token: input.refresh_token,
                    },
                }
            }
        };
        payload.validate()?;
        Ok(payload)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let valid = match self {
            Self::Bluesky {
                identifier,
                password,
            } => crate::campaign::valid_bluesky_handle(identifier) && !password.is_empty(),
            Self::GitHub { token } => !token.is_empty(),
            Self::Vercel {
                project_id,
                team_id,
                token,
            } => {
                target_segment(project_id)
                    && team_id.as_deref().is_none_or(target_segment)
                    && !token.is_empty()
            }
            Self::LinkedInApp {
                client_id,
                client_secret,
                redirect_uri,
            } => {
                target_segment(client_id)
                    && !client_secret.trim().is_empty()
                    && redirect_uri == crate::linkedin::REDIRECT_URI
            }
            Self::LinkedInMember {
                access_token,
                expires_at,
                person_urn,
                refresh_token,
            } => {
                !access_token.trim().is_empty()
                    && OffsetDateTime::parse(
                        expires_at,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .is_ok()
                    && person_urn
                        .strip_prefix("urn:li:person:")
                        .is_some_and(valid_linkedin_subject)
                    && refresh_token
                        .as_ref()
                        .is_none_or(|token| !token.trim().is_empty())
            }
        };
        valid.then_some(()).ok_or(Error::Invalid)
    }

    fn canonical(&self) -> Result<Zeroizing<Vec<u8>>> {
        self.validate()?;
        let bytes = match self {
            Self::Bluesky {
                identifier,
                password,
            } => serde_json::to_vec(&BlueskyPayload {
                identifier,
                password,
            }),
            Self::GitHub { token } => serde_json::to_vec(&GitHubPayload { token }),
            Self::Vercel {
                project_id,
                team_id,
                token,
            } => serde_json::to_vec(&VercelPayload {
                project_id,
                team_id: team_id.as_ref(),
                token,
            }),
            Self::LinkedInApp {
                client_id,
                client_secret,
                redirect_uri,
            } => serde_json::to_vec(&LinkedInAppPayload {
                client_id,
                client_secret,
                redirect_uri,
            }),
            Self::LinkedInMember {
                access_token,
                expires_at,
                person_urn,
                refresh_token,
            } => serde_json::to_vec(&LinkedInMemberPayload {
                access_token,
                expires_at,
                person_urn,
                refresh_token: refresh_token.as_ref(),
            }),
        };
        bytes.map(Zeroizing::new).map_err(|_| Error::Invalid)
    }

    fn secret(&self) -> &str {
        match self {
            Self::Bluesky { password, .. } => password,
            Self::GitHub { token } | Self::Vercel { token, .. } => token,
            Self::LinkedInApp { client_secret, .. } => client_secret,
            Self::LinkedInMember { access_token, .. } => access_token,
        }
    }
}

pub(crate) fn valid_linkedin_subject(value: &str) -> bool {
    value.len() <= 128 && target_segment(value)
}

fn target_segment(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

pub(crate) fn timestamp(at: OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.millisecond()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_provider_wire_names_round_trip() {
        for provider in [
            Provider::Bluesky,
            Provider::GitHub,
            Provider::LinkedIn,
            Provider::Vercel,
        ] {
            let wire = serde_json::to_value(provider).unwrap();
            assert_eq!(wire, provider.as_str());
            assert_eq!(serde_json::from_value::<Provider>(wire).unwrap(), provider);
        }
    }
}
