use super::{
    Action, Actor, Admission, Credential, Error, Event, OffsetDateTime, Payload, Provider, Result,
    SqliteConnection, Store, TargetAction, Verification, VerifiedIdentity, active_binding,
    check_error, load_envelope, metadata, replace_credential, status, timestamp,
};
use crate::{
    credentials::x_expiry,
    x::{REFRESH_BUFFER, X, valid_id},
};

impl Store {
    pub(crate) async fn x_members(&self) -> Result<Vec<Credential>> {
        let mut conn = self.database.pool.acquire().await?;
        self.active(&mut conn).await?;
        Ok(sqlx::query_as(
            "SELECT c.* FROM credentials c JOIN credential_account_bindings b
               ON b.credential_id = c.id AND b.provider = c.provider
             WHERE c.provider = 'x' AND c.kind = 'oauth_token' AND b.account <> 'oauth:app'",
        )
        .fetch_all(&mut *conn)
        .await?)
    }

    /// Import confidential X application credentials from a write-only JSON source.
    pub async fn import_x_app(&self, actor: &Actor, bytes: &[u8]) -> Result<Credential> {
        let payload = Payload::parse(Provider::X, bytes)?;
        if !matches!(payload, Payload::XApp { .. }) {
            return Err(Error::Invalid);
        }
        let verified = Verification {
            identity: VerifiedIdentity::XApp,
            expires_at: None,
        };
        self.save_bound_credential(actor, &payload, &verified, None)
            .await
    }

    pub(in crate::credentials) async fn x_app(&self) -> Result<Credential> {
        let mut conn = self.database.pool.acquire().await?;
        self.active(&mut conn).await?;
        let id = active_binding(&mut conn, Provider::X, "oauth:app")
            .await?
            .ok_or(Error::NotFound)?;
        metadata(&mut conn, &id).await
    }

    pub(in crate::credentials) async fn use_x_app<T>(
        &self,
        actor: &Actor,
        id: &str,
        version: i32,
        run: impl AsyncFnOnce(&Payload) -> Result<T>,
    ) -> Result<T> {
        let admitted = self
            .admit(actor, id, TargetAction::XOAuth, |payload| {
                matches!(payload, Payload::XApp { .. })
            })
            .await?;
        let result = if admitted.version == version {
            run(&admitted.payload).await
        } else {
            Err(Error::Conflict)
        };
        self.finish(
            &admitted,
            result.as_ref().map(|_| ()).map_err(|error| *error),
        )
        .await?;
        result
    }

    pub(in crate::credentials) async fn save_x_member(
        &self,
        actor: &Actor,
        payload: &Payload,
        app_id: &str,
        app_version: i32,
    ) -> Result<Credential> {
        let verified = member_verification(payload)?;
        self.save_bound_credential(actor, payload, &verified, Some((app_id, app_version)))
            .await
    }

    pub(crate) async fn use_x_member<T>(
        &self,
        x: &X,
        actor: &Actor,
        id: &str,
        target: TargetAction,
        run: impl AsyncFnOnce(&Payload) -> Result<T>,
    ) -> Result<T> {
        let mut admitted = self
            .admit(actor, id, target, |payload| {
                matches!(payload, Payload::XMember { .. })
            })
            .await?;
        let result = match self.refresh_x_member(x, &mut admitted).await {
            Ok(()) => run(&admitted.payload).await,
            Err(error) => Err(error),
        };
        if let Err(error) = self
            .finish(
                &admitted,
                result.as_ref().map(|_| ()).map_err(|error| *error),
            )
            .await
        {
            if target == TargetAction::PublishPost
                && (result.is_ok() || matches!(result, Err(Error::XPublishUnknown)))
            {
                return Err(Error::XPublishUnknown);
            }
            return Err(error);
        }
        result
    }

    pub(super) async fn verify_x(
        &self,
        x: &X,
        actor: &Actor,
        id: &str,
        is_app: bool,
    ) -> Result<Credential> {
        if is_app {
            let admitted = self
                .admit(actor, id, TargetAction::XVerify, |payload| {
                    matches!(payload, Payload::XApp { .. })
                })
                .await?;
            self.finish(&admitted, Ok(())).await?;
        } else {
            self.use_x_member(x, actor, id, TargetAction::XVerify, async |payload| {
                let Payload::XMember {
                    access_token,
                    user_id,
                    ..
                } = payload
                else {
                    return Err(Error::Target);
                };
                let user = x.user(access_token, false).await?;
                if &user.id != user_id {
                    return Err(Error::Target);
                }
                Ok(())
            })
            .await
            .or_else(|error| match error {
                Error::Target
                | Error::ProviderAuthentication
                | Error::ProviderExpired
                | Error::ProviderUnavailable => Ok(()),
                _ => Err(error),
            })?;
        }
        self.get(id).await
    }

    async fn refresh_x_member(&self, x: &X, admitted: &mut Admission) -> Result<()> {
        if !needs_refresh(&admitted.payload)? {
            return Ok(());
        }
        // Serialize refresh through SQLite across the HTTP server and independent CLI
        // processes. A second caller must never spend a refresh token already rotated.
        let key = self.reserve(1).await?;
        let mut tx = self.database.write().await?;
        self.confirm_reservation(&mut tx, key).await?;
        let current = metadata(&mut tx, &admitted.id).await?;
        let version = current.current_version.ok_or(Error::Unavailable)?;
        if !matches!(current.status.as_str(), "valid" | "expiring")
            && admitted.target != TargetAction::XVerify
        {
            return Err(Error::Unavailable);
        }
        let member = load_envelope(&mut tx, &admitted.id)
            .await?
            .open(&self.keys)?;
        let Payload::XMember { user_id, .. } = &member else {
            return Err(Error::Target);
        };
        if !matches!(&admitted.payload, Payload::XMember { user_id: expected, .. } if expected == user_id)
        {
            return Err(Error::Target);
        }
        if !needs_refresh(&member)? {
            tx.commit().await?;
            admitted.payload = member;
            admitted.version = version;
            return Ok(());
        }
        let app_id = active_binding(&mut tx, Provider::X, "oauth:app")
            .await?
            .ok_or(Error::Unavailable)?;
        let app = load_envelope(&mut tx, &app_id).await?.open(&self.keys)?;
        let replacement = x.refresh(&app, &member).await?;
        let checked = member_verification(&replacement)?;
        let updated = replace_credential(
            &mut tx,
            key,
            &admitted.actor,
            &admitted.id,
            version,
            &replacement,
            &checked,
        )
        .await?;
        tx.commit().await?;
        admitted.payload = replacement;
        admitted.version = updated.current_version.ok_or(Error::Conflict)?;
        Ok(())
    }

    pub(crate) async fn record_x_post(&self, user_id: &str, tweet_id: &str) -> Result<()> {
        if !valid_id(user_id) || !valid_id(tweet_id) {
            return Err(Error::Invalid);
        }
        sqlx::query(
            "INSERT INTO x_post_receipts (tweet_id, user_id, published_at) VALUES (?, ?, ?)",
        )
        .bind(tweet_id)
        .bind(user_id)
        .bind(timestamp(OffsetDateTime::now_utc()))
        .execute(&self.database.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn x_posts(&self, user_id: &str) -> Result<Vec<(String, String)>> {
        Ok(sqlx::query_as("SELECT tweet_id, published_at FROM x_post_receipts WHERE user_id = ? ORDER BY tweet_id")
            .bind(user_id).fetch_all(&self.database.pool).await?)
    }
}

fn member_verification(payload: &Payload) -> Result<Verification> {
    let Payload::XMember {
        user_id,
        expires_at,
        ..
    } = payload
    else {
        return Err(Error::Target);
    };
    let identity = VerifiedIdentity::XMember {
        user_id: user_id.clone(),
    };
    identity.display_label(payload)?;
    Ok(Verification {
        identity,
        expires_at: Some(x_expiry(expires_at)?),
    })
}

fn needs_refresh(payload: &Payload) -> Result<bool> {
    let expires = member_verification(payload)?
        .expires_at
        .ok_or(Error::Envelope)?;
    Ok(expires <= OffsetDateTime::now_utc() + REFRESH_BUFFER)
}

pub(super) async fn record_x_health(
    conn: &mut SqliteConnection,
    admitted: &Admission,
    result: Result<()>,
) -> Result<()> {
    let error = result.err().map(check_error);
    let expires = match &admitted.payload {
        Payload::XMember { expires_at, .. } => Some(x_expiry(expires_at)?),
        _ => None,
    };
    let label = if error.is_none() {
        let identity = match &admitted.payload {
            Payload::XMember { user_id, .. } => VerifiedIdentity::XMember {
                user_id: user_id.clone(),
            },
            _ => VerifiedIdentity::XApp,
        };
        Some(identity.display_label(&admitted.payload)?)
    } else {
        None
    };
    let now = timestamp(OffsetDateTime::now_utc());
    let updated = sqlx::query(
        "UPDATE credentials SET status = ?, last_checked_at = ?, updated_at = ?,
        account_label = COALESCE(?, account_label), last_error_code = ?, last_error_summary = ?
        WHERE id = ? AND current_version = ?",
    )
    .bind(if error.is_some() {
        "failed"
    } else {
        status(expires)
    })
    .bind(&now)
    .bind(&now)
    .bind(label)
    .bind(error.map(Error::code))
    .bind(error.map(|error| error.to_string()))
    .bind(&admitted.id)
    .bind(admitted.version)
    .execute(&mut *conn)
    .await?;
    if updated.rows_affected() > 0 {
        let mut event = Event::ok(Action::HealthCheck, Some(&admitted.id));
        if let Some(error) = error {
            event.outcome = "error";
            event.code = Some(error.code());
        }
        event.insert(conn, &admitted.actor).await?;
    }
    Ok(())
}
