mod browser;
pub(crate) use browser::BrowserUse;
mod x;
use x::record_x_health;

use super::{
    Action, Actor, Error, Payload, Provider, Result, TargetAction, crypto,
    providers::{Verification, VerifiedIdentity, Verifier},
    timestamp, valid_actor_id,
};
use crypto::{ALGORITHM, Keys, MasterKey, PRODUCT, aad, uuid, valid_id};
use serde::{Deserialize, Serialize};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};
use std::sync::Arc;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use zeroize::Zeroizing;

const WRAP_LIMIT: i64 = (1 << 28) - 1;

#[derive(Clone)]
pub struct Database {
    pub(super) pool: SqlitePool,
}

impl Database {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn bluesky_app_passwords(&self) -> Result<Vec<Credential>> {
        Ok(sqlx::query_as(
            "SELECT * FROM credentials WHERE provider = 'bluesky' AND kind = 'app_password'",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub(super) async fn write(&self) -> Result<Transaction<'static, Sqlite>> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    pub async fn open(&self, keys: Keys) -> Result<Store> {
        let mut tx = self.write().await?;
        let state = key_state(&mut tx).await?;
        if let Some(id) = state {
            keys.select(&id)?;
        } else {
            sqlx::query("INSERT INTO credential_key_state VALUES (1, ?, ?)")
                .bind(PRODUCT)
                .bind(keys.current().id())
                .execute(&mut *tx)
                .await?;
            register_key(&mut tx, keys.current().id()).await?;
        }
        tx.commit().await?;
        Ok(Store {
            database: self.clone(),
            keys: Arc::new(keys),
        })
    }

    // Unlike a mutation, a startup check must never initialize an absent key.
    pub(crate) async fn validate_product(&self) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        key_state(&mut conn).await?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Store {
    database: Database,
    keys: Arc<Keys>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Credential {
    pub id: String,
    pub provider: String,
    pub kind: String,
    pub account_label: String,
    pub status: String,
    pub current_version: Option<i32>,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_summary: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub revoked_at: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct AuditEvent {
    pub id: String,
    pub credential_id: Option<String>,
    pub operation_id: Option<String>,
    pub actor_type: String,
    pub actor_id: String,
    pub action: String,
    pub target_action: Option<String>,
    pub outcome: String,
    pub detail_code: Option<String>,
    pub created_at: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditFilter {
    pub credential_id: Option<String>,
    pub actor_id: Option<String>,
    pub action: Option<Action>,
    pub cursor: Option<String>,
    pub limit: Option<u16>,
}

#[derive(Serialize)]
pub struct AuditPage {
    pub events: Vec<AuditEvent>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize)]
pub struct ImportResult {
    pub id: String,
    pub provider: String,
    pub status: String,
    pub imported: bool,
    pub env_vars: &'static [&'static str],
}

#[derive(sqlx::FromRow)]
struct Envelope {
    credential_id: String,
    version: i32,
    provider: String,
    kind: String,
    kek_id: String,
    payload_kek_id: String,
    cipher_alg: String,
    dek_nonce: Vec<u8>,
    wrapped_dek: Vec<u8>,
    payload_nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

impl Envelope {
    fn aad(&self, id: &str, purpose: &str) -> Result<String> {
        aad(
            &self.credential_id,
            self.version,
            id,
            purpose,
            &self.provider,
            &self.kind,
        )
    }

    fn dek(&self, key: &MasterKey) -> Result<Zeroizing<Vec<u8>>> {
        if self.cipher_alg != ALGORITHM {
            return Err(Error::Envelope);
        }
        crypto::unwrap(
            key,
            &self.dek_nonce,
            &self.aad(&self.kek_id, "wrap")?,
            &self.wrapped_dek,
        )
    }

    fn open(&self, keys: &Keys) -> Result<Payload> {
        let dek = self.dek(keys.select(&self.kek_id)?)?;
        self.open_with_dek(&dek)
    }

    fn open_with_dek(&self, dek: &[u8]) -> Result<Payload> {
        let payload_aad = self.aad(&self.payload_kek_id, "payload")?;
        let provider = Provider::parse(&self.provider).map_err(|_| Error::Envelope)?;
        if provider.kind() != self.kind {
            return Err(Error::Envelope);
        }
        let bytes = crypto::open_payload(dek, &self.payload_nonce, &payload_aad, &self.ciphertext)?;
        Payload::parse(provider, &bytes).map_err(|_| Error::Envelope)
    }
}

struct Event<'a> {
    credential_id: Option<&'a str>,
    operation: Option<&'a str>,
    action: Action,
    target: Option<TargetAction>,
    outcome: &'static str,
    code: Option<&'static str>,
}

impl<'a> Event<'a> {
    fn ok(action: Action, credential_id: Option<&'a str>) -> Self {
        Self {
            credential_id,
            action,
            operation: None,
            target: None,
            outcome: "ok",
            code: None,
        }
    }

    async fn insert(&self, conn: &mut SqliteConnection, actor: &Actor) -> Result<String> {
        let id = uuid()?;
        sqlx::query("INSERT INTO credential_audit_log
            (id, credential_id, operation_id, actor_type, actor_id, action, target_action, outcome, detail_code, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(&id).bind(self.credential_id).bind(self.operation).bind(actor.kind).bind(&actor.id)
            .bind(self.action.as_str()).bind(self.target.map(TargetAction::as_str)).bind(self.outcome)
            .bind(self.code).bind(timestamp(OffsetDateTime::now_utc())).execute(conn).await?;
        Ok(id)
    }
}

async fn key_state(conn: &mut SqliteConnection) -> Result<Option<String>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT product, active_kek_id FROM credential_key_state WHERE singleton = 1",
    )
    .fetch_optional(conn)
    .await?;
    match row {
        Some((product, id)) if product == PRODUCT => Ok(Some(id)),
        Some(_) => Err(Error::Key),
        None => Ok(None),
    }
}

async fn register_key(conn: &mut SqliteConnection, id: &str) -> Result<()> {
    sqlx::query("INSERT INTO credential_kek_usage VALUES (?, ?, 0) ON CONFLICT(kek_id) DO NOTHING")
        .bind(id)
        .bind(timestamp(OffsetDateTime::now_utc()))
        .execute(conn)
        .await?;
    Ok(())
}

async fn charge(conn: &mut SqliteConnection, id: &str, count: i64) -> Result<()> {
    let (created, used): (String, i64) = sqlx::query_as(
        "SELECT created_at, reserved_wraps FROM credential_kek_usage WHERE kek_id = ?",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let created = OffsetDateTime::parse(&created, &Rfc3339).map_err(|_| Error::Database)?;
    let next_year = created
        .date()
        .replace_year(created.year() + 1)
        .or_else(|_| {
            // A leap-day key expires on February 28 of the following year.
            created
                .date()
                .replace_day(28)?
                .replace_year(created.year() + 1)
        })
        .map_err(|_| Error::Database)?;
    if OffsetDateTime::now_utc() >= created.replace_date(next_year) || count > WRAP_LIMIT - used {
        return Err(Error::KeyLimit);
    }
    sqlx::query(
        "UPDATE credential_kek_usage SET reserved_wraps = reserved_wraps + ? WHERE kek_id = ?",
    )
    .bind(count)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

impl Store {
    async fn active(&self, conn: &mut SqliteConnection) -> Result<&MasterKey> {
        let id = key_state(conn).await?.ok_or(Error::Key)?;
        self.keys.select(&id)
    }

    // Charge in a committed transaction so an aborted mutation cannot refund a seal.
    async fn reserve(&self, count: i64) -> Result<&MasterKey> {
        let mut tx = self.database.write().await?;
        let key = self.active(&mut tx).await?;
        charge(&mut tx, key.id(), count).await?;
        tx.commit().await?;
        Ok(key)
    }

    async fn confirm_reservation(&self, tx: &mut SqliteConnection, key: &MasterKey) -> Result<()> {
        if self.active(tx).await?.id() != key.id() {
            return Err(Error::Key);
        }
        charge(tx, key.id(), 0).await
    }

    pub async fn list(&self) -> Result<Vec<Credential>> {
        let mut conn = self.database.pool.acquire().await?;
        self.active(&mut conn).await?;
        Ok(
            sqlx::query_as("SELECT * FROM credentials ORDER BY created_at DESC, id DESC")
                .fetch_all(&mut *conn)
                .await?,
        )
    }

    pub async fn get(&self, id: &str) -> Result<Credential> {
        let mut conn = self.database.pool.acquire().await?;
        self.active(&mut conn).await?;
        metadata(&mut conn, id).await
    }

    pub async fn create(
        &self,
        actor: &Actor,
        payload: &Payload,
        verified: &Verification,
    ) -> Result<Credential> {
        let provider = payload.provider()?;
        if matches!(provider, Provider::LinkedIn | Provider::X) || provider.is_browser_session() {
            return Err(Error::Invalid);
        }
        payload.validate()?;
        if expired(verified.expires_at) {
            return Err(Error::ProviderExpired);
        }
        let key = self.reserve(1).await?;
        let mut tx = self.database.write().await?;
        self.confirm_reservation(&mut tx, key).await?;
        let credential = insert_credential(&mut tx, key, actor, payload, verified).await?;
        tx.commit().await?;
        Ok(credential)
    }

    pub async fn replace(
        &self,
        actor: &Actor,
        id: &str,
        expected: i32,
        payload: &Payload,
        verified: &Verification,
    ) -> Result<Credential> {
        let provider = payload.provider()?;
        if matches!(provider, Provider::LinkedIn | Provider::X) || provider.is_browser_session() {
            return Err(Error::Invalid);
        }
        payload.validate()?;
        if expired(verified.expires_at) {
            return Err(Error::ProviderExpired);
        }
        check_replace(&self.get(id).await?, expected, payload)?;
        let key = self.reserve(1).await?;
        let mut tx = self.database.write().await?;
        self.confirm_reservation(&mut tx, key).await?;
        check_replace(&metadata(&mut tx, id).await?, expected, payload)?;
        let updated =
            replace_credential(&mut tx, key, actor, id, expected, payload, verified).await?;
        tx.commit().await?;
        Ok(updated)
    }

    /// Import a JSON document supplied by the operator from stdin or a secret file.
    pub async fn import_linkedin_app(&self, actor: &Actor, bytes: &[u8]) -> Result<Credential> {
        let payload = Payload::parse(Provider::LinkedIn, bytes)?;
        if !matches!(payload, Payload::LinkedInApp { .. }) {
            return Err(Error::Invalid);
        }
        let checked = Verification {
            identity: VerifiedIdentity::LinkedInApp,
            expires_at: None,
        };
        self.save_linkedin(actor, &payload, &checked).await
    }

    pub(super) async fn linkedin_app(&self) -> Result<Credential> {
        let mut conn = self.database.pool.acquire().await?;
        self.active(&mut conn).await?;
        let id = active_binding(&mut conn, Provider::LinkedIn, "oauth:app")
            .await?
            .ok_or(Error::NotFound)?;
        metadata(&mut conn, &id).await
    }

    pub(super) async fn save_linkedin(
        &self,
        actor: &Actor,
        payload: &Payload,
        checked: &Verification,
    ) -> Result<Credential> {
        if payload.provider()? != Provider::LinkedIn {
            return Err(Error::Invalid);
        }
        self.save_bound_credential(actor, payload, checked, None)
            .await
    }

    async fn save_bound_credential(
        &self,
        actor: &Actor,
        payload: &Payload,
        checked: &Verification,
        expected_app: Option<(&str, i32)>,
    ) -> Result<Credential> {
        payload.validate()?;
        if expired(checked.expires_at) {
            return Err(Error::ProviderExpired);
        }
        let account = checked.identity.import_account().ok_or(Error::Invalid)?;
        let key = self.reserve(1).await?;
        let mut tx = self.database.write().await?;
        self.confirm_reservation(&mut tx, key).await?;
        let provider = payload.provider()?;
        if let Some((id, version)) = expected_app {
            let app = metadata(&mut tx, id).await?;
            if app.current_version != Some(version) || app.provider != provider.as_str() {
                return Err(Error::Conflict);
            }
        }
        let credential = if let Some(id) = active_binding(&mut tx, provider, account).await? {
            let version = metadata(&mut tx, &id)
                .await?
                .current_version
                .ok_or(Error::Conflict)?;
            replace_credential(&mut tx, key, actor, &id, version, payload, checked).await?
        } else {
            insert_credential(&mut tx, key, actor, payload, checked).await?
        };
        tx.commit().await?;
        Ok(credential)
    }

    pub async fn revoke(&self, actor: &Actor, id: &str) -> Result<Credential> {
        let mut tx = self.database.write().await?;
        self.active(&mut tx).await?;
        let mut credential = metadata(&mut tx, id).await?;
        if let Some(version) = credential.current_version {
            let now = timestamp(OffsetDateTime::now_utc());
            retire(&mut tx, id, version, &now).await?;
            sqlx::query(
                "UPDATE credentials SET status = 'revoked', current_version = NULL,
                revoked_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&now)
            .bind(&now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            invariant(&mut tx, id).await?;
            Event::ok(Action::Revoke, Some(id))
                .insert(&mut tx, actor)
                .await?;
            credential = metadata(&mut tx, id).await?;
        }
        tx.commit().await?;
        Ok(credential)
    }

    pub async fn rotate_kek(&self, actor: &Actor) -> Result<()> {
        let old = self.keys.previous().ok_or(Error::Key)?;
        let new = self.keys.current();
        loop {
            let mut tx = self.database.write().await?;
            let active = self.active(&mut tx).await?;
            if active.id() == new.id() {
                tx.commit().await?;
                break;
            }
            if active.id() != old.id() {
                return Err(Error::Key);
            }
            let reserved: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM credential_versions WHERE rotated_at IS NULL",
            )
            .fetch_one(&mut *tx)
            .await?;
            register_key(&mut tx, new.id()).await?;
            charge(&mut tx, new.id(), reserved).await?;
            tx.commit().await?;

            let mut tx = self.database.write().await?;
            let active = self.active(&mut tx).await?;
            if active.id() == new.id() {
                tx.commit().await?;
                break;
            }
            if active.id() != old.id() {
                return Err(Error::Key);
            }
            charge(&mut tx, new.id(), 0).await?;
            let rows = envelopes(&mut tx).await?;
            if rows.len() as i64 > reserved {
                tx.rollback().await?;
                continue;
            }
            for row in rows {
                if row.kek_id != old.id() {
                    return Err(Error::Envelope);
                }
                let dek = row.dek(old)?;
                // Check the unchanged payload before committing, including its immutable AAD.
                row.open_with_dek(&dek)?;
                let (nonce, wrapped) = crypto::rewrap(new, &row.aad(new.id(), "wrap")?, &dek)?;
                sqlx::query(
                    "UPDATE credential_versions SET kek_id = ?, dek_nonce = ?, wrapped_dek = ?
                    WHERE credential_id = ? AND version = ?",
                )
                .bind(new.id())
                .bind(nonce.as_slice())
                .bind(wrapped)
                .bind(&row.credential_id)
                .bind(row.version)
                .execute(&mut *tx)
                .await?;
                invariant(&mut tx, &row.credential_id).await?;
            }
            confirm_wrap_ids(&mut tx, new.id(), old.id()).await?;
            sqlx::query("UPDATE credential_key_state SET active_kek_id = ? WHERE singleton = 1")
                .bind(new.id())
                .execute(&mut *tx)
                .await?;
            Event::ok(Action::KekRotate, None)
                .insert(&mut tx, actor)
                .await?;
            tx.commit().await?;
            break;
        }

        // Validate a fresh snapshot after the rotation commits.
        let mut tx = self.database.pool.begin().await?;
        if self.active(&mut tx).await?.id() != new.id() {
            return Err(Error::Key);
        }
        confirm_wrap_ids(&mut tx, new.id(), old.id()).await?;
        for row in envelopes(&mut tx).await? {
            row.open(&self.keys)?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn audit(&self, filter: AuditFilter) -> Result<AuditPage> {
        let mut conn = self.database.pool.acquire().await?;
        self.active(&mut conn).await?;
        if filter
            .actor_id
            .as_deref()
            .is_some_and(|id| !valid_actor_id(id))
            || filter
                .credential_id
                .as_deref()
                .is_some_and(|id| !valid_id(id))
        {
            return Err(Error::Invalid);
        }
        let cursor = filter.cursor.as_deref().map(cursor_parts).transpose()?;
        let limit = filter.limit.unwrap_or(50);
        if !(1..=100).contains(&limit) {
            return Err(Error::Invalid);
        }
        let mut events: Vec<AuditEvent> = sqlx::query_as(
            "SELECT * FROM credential_audit_log
            WHERE (?1 IS NULL OR credential_id = ?1) AND (?2 IS NULL OR actor_id = ?2)
              AND (?3 IS NULL OR action = ?3) AND (?4 IS NULL OR (created_at, id) < (?4, ?5))
            ORDER BY created_at DESC, id DESC LIMIT ?6",
        )
        .bind(filter.credential_id)
        .bind(filter.actor_id)
        .bind(filter.action.map(Action::as_str))
        .bind(cursor.map(|(stamp, _)| stamp))
        .bind(cursor.map(|(_, id)| id))
        .bind(i64::from(limit) + 1)
        .fetch_all(&mut *conn)
        .await?;
        let next_cursor = if events.len() > usize::from(limit) {
            events.pop();
            events
                .last()
                .map(|row| format!("{}~{}", row.created_at, row.id))
        } else {
            None
        };
        Ok(AuditPage {
            events,
            next_cursor,
        })
    }

    pub async fn verify(
        &self,
        actor: &Actor,
        id: &str,
        verifier: &dyn Verifier,
    ) -> Result<Credential> {
        self.verify_with_x(actor, id, verifier, None).await
    }

    pub(super) async fn verify_with_x(
        &self,
        actor: &Actor,
        id: &str,
        verifier: &dyn Verifier,
        x: Option<Result<&crate::x::X>>,
    ) -> Result<Credential> {
        let mut tx = self.database.write().await?;
        self.active(&mut tx).await?;
        let row = metadata(&mut tx, id).await?;
        if row.kind == "browser_session" {
            return Err(Error::Target);
        }
        if row.provider == Provider::X.as_str() {
            tx.commit().await?;
            let is_app = row.account_label == "X OAuth app";
            return match x {
                Some(x) => self.verify_x(x?, actor, id, is_app).await,
                None => {
                    self.verify_x(&crate::x::X::live()?, actor, id, is_app)
                        .await
                }
            };
        }
        let version = row.current_version.ok_or(Error::Unavailable)?;
        let payload = load_envelope(&mut tx, id).await?.open(&self.keys)?;
        let operation = if matches!(payload, Payload::LinkedInMember { .. }) {
            Some(
                Event {
                    target: Some(TargetAction::LinkedInVerify),
                    ..Event::ok(Action::UseStarted, Some(id))
                }
                .insert(&mut tx, actor)
                .await?,
            )
        } else {
            None
        };
        tx.commit().await?;
        let result = verifier.verify(&payload).await.and_then(|check| {
            let label = if operation.is_some() {
                Some(check.identity.display_label(&payload)?)
            } else {
                None
            };
            Ok((check.expires_at, label))
        });
        let mut tx = self.database.write().await?;
        if operation.is_none() {
            self.active(&mut tx).await?;
        }
        let credential = metadata(&mut tx, id).await?;
        let (expires, label, state, error) = match result {
            Ok((expires, _)) if expired(expires) => (
                expires.map(timestamp),
                None,
                "failed",
                Some(Error::ProviderExpired),
            ),
            Ok((expires, label)) => (expires.map(timestamp), label, status(expires), None),
            Err(error) => (
                credential.expires_at.clone(),
                None,
                "failed",
                Some(check_error(error)),
            ),
        };
        if let Some(operation) = operation.as_deref() {
            Event {
                operation: Some(operation),
                target: Some(TargetAction::LinkedInVerify),
                outcome: if error.is_some() { "error" } else { "ok" },
                code: error.map(Error::code),
                ..Event::ok(Action::Use, Some(id))
            }
            .insert(&mut tx, actor)
            .await?;
        }
        if credential.current_version != Some(version) {
            tx.commit().await?;
            return Ok(credential);
        }
        let now = timestamp(OffsetDateTime::now_utc());
        sqlx::query("UPDATE credentials SET status = ?, expires_at = ?, last_checked_at = ?, updated_at = ?,
            account_label = COALESCE(?, account_label), last_used_at = COALESCE(?, last_used_at),
            last_error_code = ?, last_error_summary = ? WHERE id = ?")
            .bind(state).bind(expires).bind(&now).bind(&now).bind(label)
            .bind((operation.is_some() && error.is_none()).then_some(&now))
            .bind(error.map(|error| error.code())).bind(error.map(|error| error.to_string()))
            .bind(id).execute(&mut *tx).await?;
        let mut event = Event::ok(Action::HealthCheck, Some(id));
        if let Some(error) = error {
            event.outcome = "error";
            event.code = Some(error.code());
        }
        event.insert(&mut tx, actor).await?;
        let checked = metadata(&mut tx, id).await?;
        tx.commit().await?;
        Ok(checked)
    }

    pub(super) async fn admit(
        &self,
        actor: &Actor,
        id: &str,
        target: TargetAction,
        binding: impl FnOnce(&Payload) -> bool,
    ) -> Result<Admission> {
        let mut tx = self.database.write().await?;
        let active = self.active(&mut tx).await.map(|_| ());
        if let Err(error) = active
            && error != Error::Key
        {
            return Err(error);
        }
        let credential = match metadata(&mut tx, id).await {
            Ok(row) => Some(row),
            Err(Error::NotFound | Error::Invalid) => None,
            Err(error) => return Err(error),
        };
        let result = match active {
            Ok(()) => {
                self.match_payload(&mut tx, credential.as_ref(), target, binding)
                    .await
            }
            Err(error) => Err(error),
        };
        let credential_id = credential.as_ref().map(|row| row.id.as_str());
        match result {
            Ok((version, payload)) => {
                let operation = Event {
                    target: Some(target),
                    ..Event::ok(Action::UseStarted, credential_id)
                }
                .insert(&mut tx, actor)
                .await?;
                tx.commit().await?;
                Ok(Admission {
                    id: id.into(),
                    version,
                    operation,
                    target,
                    actor: actor.clone(),
                    payload,
                })
            }
            Err(error) => {
                let outcome = match error {
                    Error::NotFound | Error::Unavailable | Error::Target => "denied",
                    _ => "error",
                };
                Event {
                    target: Some(target),
                    outcome,
                    code: Some(if error == Error::Key {
                        "kek_unavailable"
                    } else {
                        error.code()
                    }),
                    ..Event::ok(Action::Use, credential_id)
                }
                .insert(&mut tx, actor)
                .await?;
                tx.commit().await?;
                Err(error)
            }
        }
    }

    async fn match_payload(
        &self,
        tx: &mut SqliteConnection,
        credential: Option<&Credential>,
        target: TargetAction,
        binding: impl FnOnce(&Payload) -> bool,
    ) -> Result<(i32, Payload)> {
        let row = credential.ok_or(Error::NotFound)?;
        let version = row.current_version.ok_or(Error::Unavailable)?;
        if !matches!(row.status.as_str(), "valid" | "expiring") && target != TargetAction::XVerify {
            return Err(Error::Unavailable);
        }
        let payload = load_envelope(tx, &row.id).await?.open(&self.keys)?;
        if !matches!(payload, Payload::XMember { .. })
            && let Some(expires) = &row.expires_at
            && OffsetDateTime::parse(expires, &Rfc3339).map_err(|_| Error::Envelope)?
                <= OffsetDateTime::now_utc()
        {
            return Err(Error::Unavailable);
        }
        if !binding(&payload) {
            return Err(Error::Target);
        }
        Ok((version, payload))
    }

    pub(super) async fn finish(&self, use_: &Admission, result: Result<()>) -> Result<()> {
        let mut tx = self.database.write().await?;
        let mut event = Event {
            operation: Some(&use_.operation),
            target: Some(use_.target),
            ..Event::ok(Action::Use, Some(&use_.id))
        };
        match result {
            Ok(()) => {
                sqlx::query(
                    "UPDATE credentials SET last_used_at = ? WHERE id = ? AND current_version = ?",
                )
                .bind(timestamp(OffsetDateTime::now_utc()))
                .bind(&use_.id)
                .bind(use_.version)
                .execute(&mut *tx)
                .await?;
            }
            Err(error) => {
                event.outcome = if error == Error::Target {
                    "denied"
                } else {
                    "error"
                };
                event.code = Some(error.code());
            }
        }
        event.insert(&mut tx, &use_.actor).await?;
        if use_.target == TargetAction::XVerify {
            record_x_health(&mut tx, use_, result).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(super) async fn existing_env_import(
        &self,
        provider: Provider,
        account: &str,
    ) -> Result<Option<ImportResult>> {
        let mut tx = self.database.pool.begin().await?;
        self.active(&mut tx).await?;
        let existing = find_binding(&mut tx, provider, account).await?;
        let result = if let Some(id) = existing {
            Some(import_result(
                provider,
                metadata(&mut tx, &id).await?,
                false,
            )?)
        } else {
            None
        };
        tx.commit().await?;
        Ok(result)
    }

    pub(super) async fn import_verified(
        &self,
        items: &[(Payload, Verification)],
    ) -> Result<Vec<ImportResult>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        loop {
            let mut tx = self.database.write().await?;
            let key = self.active(&mut tx).await?;
            let bindings = existing_imports(&mut tx, items).await?;
            let reserved = bindings.iter().filter(|id| id.is_none()).count();
            if reserved == 0 {
                let results = finish_import(&mut tx, key, items, bindings).await?;
                tx.commit().await?;
                return Ok(results);
            }
            charge(&mut tx, key.id(), reserved as i64).await?;
            tx.commit().await?;

            let mut tx = self.database.write().await?;
            self.confirm_reservation(&mut tx, key).await?;
            let bindings = existing_imports(&mut tx, items).await?;
            if bindings.iter().filter(|id| id.is_none()).count() > reserved {
                tx.rollback().await?;
                continue;
            }
            let results = finish_import(&mut tx, key, items, bindings).await?;
            tx.commit().await?;
            return Ok(results);
        }
    }
}

async fn existing_imports(
    conn: &mut SqliteConnection,
    items: &[(Payload, Verification)],
) -> Result<Vec<Option<String>>> {
    let mut bindings = Vec::new();
    for (payload, checked) in items {
        let account = checked
            .identity
            .import_account()
            .ok_or(Error::ProviderUnavailable)?;
        bindings.push(find_binding(conn, payload.provider()?, account).await?);
    }
    Ok(bindings)
}

async fn find_binding(
    conn: &mut SqliteConnection,
    provider: Provider,
    account: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT credential_id FROM credential_account_bindings
         WHERE provider = ? AND account = ? ORDER BY credential_id LIMIT 1",
    )
    .bind(provider.as_str())
    .bind(account)
    .fetch_optional(conn)
    .await?)
}

async fn finish_import(
    conn: &mut SqliteConnection,
    key: &MasterKey,
    items: &[(Payload, Verification)],
    bindings: Vec<Option<String>>,
) -> Result<Vec<ImportResult>> {
    let mut results = Vec::new();
    for ((payload, checked), existing) in items.iter().zip(bindings) {
        let provider = payload.provider()?;
        let (row, imported) = if let Some(id) = existing {
            (metadata(conn, &id).await?, false)
        } else {
            if expired(checked.expires_at) {
                return Err(Error::ProviderExpired);
            }
            (
                insert_credential(conn, key, &Actor::system(), payload, checked).await?,
                true,
            )
        };
        results.push(import_result(provider, row, imported)?);
    }
    Ok(results)
}

fn import_result(provider: Provider, row: Credential, imported: bool) -> Result<ImportResult> {
    let names: &[_] = match provider {
        Provider::Bluesky => &["BLUESKY_HANDLE", "BLUESKY_APP_PASSWORD"],
        Provider::GitHub => &["GITHUB_TOKEN"],
        _ => return Err(Error::Invalid),
    };
    let env_vars = if matches!(row.status.as_str(), "valid" | "expiring") {
        names
    } else {
        &[]
    };
    Ok(ImportResult {
        id: row.id,
        provider: row.provider,
        status: row.status,
        imported,
        env_vars,
    })
}

pub(super) struct Admission {
    id: String,
    pub(super) version: i32,
    operation: String,
    target: TargetAction,
    actor: Actor,
    pub payload: Payload,
}

fn check_error(error: Error) -> Error {
    match error {
        Error::ProviderAuthentication | Error::ProviderExpired => error,
        Error::Target => Error::ProviderAuthentication,
        _ => Error::ProviderUnavailable,
    }
}

fn cursor_parts(cursor: &str) -> Result<(&str, &str)> {
    let (stamp, id) = cursor.split_once('~').ok_or(Error::Invalid)?;
    let parsed = OffsetDateTime::parse(stamp, &Rfc3339).map_err(|_| Error::Invalid)?;
    if !valid_id(id) || timestamp(parsed) != stamp {
        return Err(Error::Invalid);
    }
    Ok((stamp, id))
}

fn status(expires: Option<OffsetDateTime>) -> &'static str {
    if expires.is_some_and(|expires| expires <= OffsetDateTime::now_utc() + Duration::days(7)) {
        "expiring"
    } else {
        "valid"
    }
}

fn expired(expires: Option<OffsetDateTime>) -> bool {
    expires.is_some_and(|expires| expires <= OffsetDateTime::now_utc())
}

fn check_replace(row: &Credential, version: i32, payload: &Payload) -> Result<()> {
    if row.current_version != Some(version) {
        return Err(Error::Conflict);
    }
    let provider = payload.provider()?;
    if row.provider != provider.as_str() || row.kind != provider.kind() {
        return Err(Error::Invalid);
    }
    Ok(())
}

async fn metadata(conn: &mut SqliteConnection, id: &str) -> Result<Credential> {
    if !valid_id(id) {
        return Err(Error::Invalid);
    }
    sqlx::query_as("SELECT * FROM credentials WHERE id = ?")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(Error::NotFound)
}

async fn load_envelope(conn: &mut SqliteConnection, id: &str) -> Result<Envelope> {
    sqlx::query_as(
        "SELECT v.*, c.provider, c.kind FROM credential_versions v
        JOIN credentials c ON c.id = v.credential_id AND c.current_version = v.version
        WHERE v.credential_id = ? AND v.rotated_at IS NULL",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(Error::Envelope)
}

async fn envelopes(conn: &mut SqliteConnection) -> Result<Vec<Envelope>> {
    Ok(sqlx::query_as(
        "SELECT v.*, c.provider, c.kind FROM credential_versions v
        JOIN credentials c ON c.id = v.credential_id AND c.current_version = v.version
        WHERE v.rotated_at IS NULL",
    )
    .fetch_all(conn)
    .await?)
}

async fn active_binding(
    conn: &mut SqliteConnection,
    provider: Provider,
    account: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT c.id FROM credentials c JOIN credential_account_bindings b ON b.credential_id = c.id
         WHERE b.provider = ? AND b.account = ? AND c.current_version IS NOT NULL",
    )
    .bind(provider.as_str())
    .bind(account)
    .fetch_optional(conn)
    .await?)
}

async fn replace_credential(
    conn: &mut SqliteConnection,
    key: &MasterKey,
    actor: &Actor,
    id: &str,
    expected: i32,
    payload: &Payload,
    verified: &Verification,
) -> Result<Credential> {
    let label = verified.identity.display_label(payload)?;
    let version = expected.checked_add(1).ok_or(Error::Conflict)?;
    let now = timestamp(OffsetDateTime::now_utc());
    retire(conn, id, expected, &now).await?;
    insert_version(conn, key, id, version, payload, &now).await?;
    sqlx::query("UPDATE credentials SET current_version = ?, account_label = ?, updated_at = ?, last_checked_at = ?,
        expires_at = ?, status = ?, last_error_code = NULL, last_error_summary = NULL WHERE id = ?")
        .bind(version).bind(label).bind(&now).bind(&now).bind(verified.expires_at.map(timestamp))
        .bind(status(verified.expires_at)).bind(id).execute(&mut *conn).await?;
    record_binding(conn, id, payload.provider()?, verified).await?;
    invariant(conn, id).await?;
    Event::ok(Action::Rotate, Some(id))
        .insert(conn, actor)
        .await?;
    metadata(conn, id).await
}

async fn insert_credential(
    conn: &mut SqliteConnection,
    key: &MasterKey,
    actor: &Actor,
    payload: &Payload,
    verified: &Verification,
) -> Result<Credential> {
    let label = verified.identity.display_label(payload)?;
    let now = timestamp(OffsetDateTime::now_utc());
    let id = uuid()?;
    let provider = payload.provider()?;
    sqlx::query("INSERT INTO credentials (id, provider, kind, account_label, status, expires_at,
        last_checked_at, current_version, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)")
        .bind(&id).bind(provider.as_str()).bind(provider.kind()).bind(label)
        .bind(status(verified.expires_at)).bind(verified.expires_at.map(timestamp))
        .bind(&now).bind(&now).bind(&now).execute(&mut *conn).await?;
    insert_version(conn, key, &id, 1, payload, &now).await?;
    record_binding(conn, &id, provider, verified).await?;
    invariant(conn, &id).await?;
    Event::ok(Action::Create, Some(&id))
        .insert(conn, actor)
        .await?;
    metadata(conn, &id).await
}

async fn record_binding(
    conn: &mut SqliteConnection,
    id: &str,
    provider: Provider,
    verified: &Verification,
) -> Result<()> {
    if let Some(account) = verified.identity.import_account() {
        sqlx::query(
            "INSERT INTO credential_account_bindings (provider, account, credential_id) VALUES (?, ?, ?)
            ON CONFLICT(credential_id) DO UPDATE SET account = excluded.account",
        )
        .bind(provider.as_str())
        .bind(account)
        .bind(id)
        .execute(conn)
        .await?;
    }
    Ok(())
}

async fn insert_version(
    conn: &mut SqliteConnection,
    key: &MasterKey,
    id: &str,
    version: i32,
    payload: &Payload,
    now: &str,
) -> Result<()> {
    let provider = payload.provider()?;
    let canonical = payload.canonical()?;
    let seal = crypto::seal_envelope(
        key,
        &aad(
            id,
            version,
            key.id(),
            "wrap",
            provider.as_str(),
            provider.kind(),
        )?,
        &aad(
            id,
            version,
            key.id(),
            "payload",
            provider.as_str(),
            provider.kind(),
        )?,
        &canonical,
    )?;
    sqlx::query(
        "INSERT INTO credential_versions (credential_id, version, kek_id, payload_kek_id,
        cipher_alg, dek_nonce, wrapped_dek, payload_nonce, ciphertext, created_at)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(version)
    .bind(key.id())
    .bind(key.id())
    .bind(ALGORITHM)
    .bind(seal.wrap_nonce.as_slice())
    .bind(seal.wrapped_dek)
    .bind(seal.payload_nonce.as_slice())
    .bind(seal.ciphertext)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

async fn retire(conn: &mut SqliteConnection, id: &str, version: i32, now: &str) -> Result<()> {
    let result = sqlx::query("UPDATE credential_versions SET kek_id = NULL, dek_nonce = NULL,
        wrapped_dek = NULL, rotated_at = ? WHERE credential_id = ? AND version = ? AND rotated_at IS NULL")
        .bind(now).bind(id).bind(version).execute(conn).await?;
    if result.rows_affected() != 1 {
        return Err(Error::Envelope);
    }
    Ok(())
}

async fn invariant(conn: &mut SqliteConnection, id: &str) -> Result<()> {
    let (status, current, live, wraps): (String, Option<i32>, Option<i32>, i64) = sqlx::query_as(
        "SELECT c.status, c.current_version, max(v.version), count(v.version)
         FROM credentials c LEFT JOIN credential_versions v ON c.id = v.credential_id AND v.rotated_at IS NULL
         WHERE c.id = ? GROUP BY c.id",
    ).bind(id).fetch_one(conn).await?;
    if (status == "revoked" && current.is_none() && wraps == 0)
        || (status != "revoked" && current == live && wraps == 1)
    {
        Ok(())
    } else {
        Err(Error::Envelope)
    }
}

async fn confirm_wrap_ids(conn: &mut SqliteConnection, active: &str, old: &str) -> Result<()> {
    let mismatches: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM credential_versions
        WHERE (rotated_at IS NULL AND kek_id IS NOT ?) OR kek_id = ?",
    )
    .bind(active)
    .bind(old)
    .fetch_one(conn)
    .await?;
    if mismatches == 0 {
        Ok(())
    } else {
        Err(Error::Envelope)
    }
}
