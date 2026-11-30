use super::{Actor, Database, Error, Result, TargetAction, crypto, timestamp, valid_actor_id};
use axum::http::{HeaderMap, header};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use time::OffsetDateTime;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Owner,
    Agent,
    Monitoring,
}

impl Scope {
    pub fn parse(scope: &str) -> Result<Self> {
        match scope {
            "owner" => Ok(Self::Owner),
            "agent" => Ok(Self::Agent),
            "monitoring" => Ok(Self::Monitoring),
            _ => Err(Error::Invalid),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Agent => "agent",
            Self::Monitoring => "monitoring",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Owner => "kz_owner_",
            Self::Agent => "kz_agent_",
            Self::Monitoring => "kz_mon_",
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Capability {
    #[serde(rename = "publish.draft")]
    PublishDraft,
    #[serde(rename = "monitoring.fetch")]
    MonitoringFetch,
}

impl Capability {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "publish.draft" => Ok(Self::PublishDraft),
            "monitoring.fetch" => Ok(Self::MonitoringFetch),
            _ => Err(Error::Invalid),
        }
    }

    fn target(self) -> TargetAction {
        match self {
            Self::PublishDraft => TargetAction::PublishDraft,
            Self::MonitoringFetch => TargetAction::MonitoringFetch,
        }
    }
}

pub struct Principal {
    scope: Scope,
    actor_id: String,
    capabilities: Vec<Capability>,
}

impl Principal {
    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn owner_actor(&self) -> Option<Actor> {
        (self.scope == Scope::Owner).then(|| Actor::owner(&self.actor_id).expect("validated actor"))
    }

    pub fn permits_monitoring_summary(&self) -> bool {
        self.scope == Scope::Monitoring
    }

    pub fn agent_actor(&self, action: TargetAction) -> Option<Actor> {
        (self.scope == Scope::Agent && self.capabilities.iter().any(|cap| cap.target() == action))
            .then(|| Actor::agent(&self.actor_id).expect("validated actor"))
    }
}

impl Database {
    pub async fn issue_token(
        &self,
        scope: Scope,
        actor: &str,
        capabilities: &[Capability],
    ) -> Result<Zeroizing<String>> {
        if !valid_actor_id(actor) || (scope != Scope::Agent && !capabilities.is_empty()) {
            return Err(Error::Invalid);
        }
        let mut token = Zeroizing::new(scope.prefix().to_owned());
        let random = Zeroizing::new(crypto::random::<32>()?);
        URL_SAFE_NO_PAD.encode_string(&random[..], &mut token);
        let digest = Sha256::digest(token.as_bytes());
        let capabilities = serde_json::to_string(capabilities).map_err(|_| Error::Invalid)?;
        sqlx::query(
            "INSERT INTO api_tokens (id, scope, actor_id, token_prefix, token_sha256,
            capabilities_json, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(crypto::uuid()?)
        .bind(scope.as_str())
        .bind(actor)
        .bind(scope.prefix())
        .bind(&digest[..])
        .bind(capabilities)
        .bind(timestamp(OffsetDateTime::now_utc()))
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    pub async fn authenticate(&self, headers: &HeaderMap) -> Result<Option<Principal>> {
        let mut values = headers.get_all(header::AUTHORIZATION).iter();
        let Some(value) = values.next().and_then(|value| value.to_str().ok()) else {
            return Ok(None);
        };
        let Some((scheme, token)) = value.split_once(' ') else {
            return Ok(None);
        };
        if values.next().is_some() || !scheme.eq_ignore_ascii_case("bearer") {
            return Ok(None);
        }
        let Some(scope) = [Scope::Owner, Scope::Agent, Scope::Monitoring]
            .into_iter()
            .find(|scope| {
                token.strip_prefix(scope.prefix()).is_some_and(|suffix| {
                    suffix.len() >= 43
                        && URL_SAFE_NO_PAD
                            .decode(suffix)
                            .map(Zeroizing::new)
                            .is_ok_and(|bytes| bytes.len() >= 32)
                })
            })
        else {
            return Ok(None);
        };

        let digest = Sha256::digest(token.as_bytes());
        let row: Option<(String, String, String, String, Vec<u8>, String)> = sqlx::query_as(
            "SELECT id, scope, actor_id, token_prefix, token_sha256, capabilities_json FROM api_tokens
             WHERE token_sha256 = ? AND revoked_at IS NULL",
        ).bind(&digest[..]).fetch_optional(&self.pool).await?;
        let Some((id, stored_scope, actor_id, prefix, stored_hash, capabilities)) = row else {
            return Ok(None);
        };
        if !bool::from(stored_hash.as_slice().ct_eq(&digest[..]))
            || scope.as_str() != stored_scope
            || scope.prefix() != prefix
            || !valid_actor_id(&actor_id)
        {
            return Ok(None);
        }
        let capabilities = serde_json::from_str(&capabilities).map_err(|_| Error::Database)?;
        let updated = sqlx::query(
            "UPDATE api_tokens SET last_used_at = ? WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(timestamp(OffsetDateTime::now_utc()))
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok((updated.rows_affected() == 1).then_some(Principal {
            scope,
            actor_id,
            capabilities,
        }))
    }
}
