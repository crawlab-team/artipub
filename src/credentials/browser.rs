use super::{Error, Provider, Result};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::Url;

pub const STORAGE_STATE_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionPayload<T> {
    pub account_id: T,
    pub captured_at: T,
    pub site: T,
    pub storage_state_json: T,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StorageState<'a> {
    #[serde(borrow)]
    cookies: Vec<Cookie<'a>>,
    #[serde(borrow, default)]
    origins: Vec<Origin<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cookie<'a> {
    name: String,
    #[serde(borrow)]
    value: &'a RawValue,
    domain: String,
    path: String,
    expires: f64,
    #[serde(rename = "httpOnly")]
    _http_only: bool,
    #[serde(rename = "secure")]
    _secure: bool,
    #[serde(rename = "sameSite")]
    _same_site: SameSite,
    #[serde(default, rename = "partitionKey")]
    _partition_key: Option<String>,
}

#[derive(Deserialize)]
enum SameSite {
    Strict,
    Lax,
    None,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Origin<'a> {
    origin: String,
    #[serde(borrow)]
    local_storage: Vec<StorageEntry<'a>>,
    #[serde(rename = "indexedDB", borrow, default)]
    indexed_db: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StorageEntry<'a> {
    #[serde(rename = "name")]
    _name: String,
    #[serde(borrow)]
    value: &'a RawValue,
}

pub(super) fn session_provider(site: &str) -> Result<Provider> {
    let provider = Provider::parse(site)?;
    provider
        .is_browser_session()
        .then_some(provider)
        .ok_or(Error::Invalid)
}

pub(super) fn validate_session(
    site: &str,
    account: &str,
    state: &str,
    captured_at: &str,
) -> Result<()> {
    session_provider(site)?;
    if state.len() > STORAGE_STATE_LIMIT
        || account.len() > 64
        || !account
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !account
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || OffsetDateTime::parse(captured_at, &Rfc3339).is_err()
    {
        return Err(Error::Invalid);
    }
    let state: StorageState<'_> = serde_json::from_str(state).map_err(|_| Error::Invalid)?;
    let label = format!("{site}:{account}");
    for cookie in state.cookies {
        if cookie.name.is_empty()
            || cookie.domain.is_empty()
            || !cookie.path.starts_with('/')
            || !cookie.expires.is_finite()
        {
            return Err(Error::Invalid);
        }
        check_value(cookie.value, account, &label)?;
    }
    for origin in state.origins {
        let url = Url::parse(&origin.origin).map_err(|_| Error::Invalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.origin().ascii_serialization() != origin.origin
        {
            return Err(Error::Invalid);
        }
        for entry in origin.local_storage {
            check_value(entry.value, account, &label)?;
        }
        for database in origin.indexed_db {
            let values: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(database.get()).map_err(|_| Error::Invalid)?;
            if values
                .values()
                .any(|value| reflects_value(value, account, &label))
            {
                return Err(Error::Invalid);
            }
        }
    }
    Ok(())
}

fn check_value(value: &RawValue, account: &str, label: &str) -> Result<()> {
    let decoded = zeroize::Zeroizing::new(
        serde_json::from_str::<String>(value.get()).map_err(|_| Error::Invalid)?,
    );
    if reflected(&decoded, account, label) {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn reflected(value: &str, account: &str, label: &str) -> bool {
    value.len() >= 8 && (account.contains(value) || label == value)
}

fn reflects_value(value: &serde_json::Value, account: &str, label: &str) -> bool {
    match value {
        serde_json::Value::String(value) => reflected(value, account, label),
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| reflects_value(value, account, label)),
        serde_json::Value::Object(values) => values
            .values()
            .any(|value| reflects_value(value, account, label)),
        _ => false,
    }
}
