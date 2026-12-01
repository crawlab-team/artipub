use super::{
    Action, Actor, Credential, Error, Event, OffsetDateTime, Payload, Provider, Result, Store,
    TargetAction, Verification, VerifiedIdentity, metadata, timestamp,
};

pub(crate) struct BrowserUse {
    credential: Option<String>,
    operation: String,
}

impl Store {
    /// Import an operator-supplied Playwright export. Reimporting the same account rotates it.
    pub async fn import_browser_session(
        &self,
        actor: &Actor,
        provider: Provider,
        account_id: &str,
        bytes: &[u8],
    ) -> Result<Credential> {
        if !provider.is_browser_session() || bytes.len() > crate::credentials::STORAGE_STATE_LIMIT {
            return Err(Error::Invalid);
        }
        let storage_state_json = std::str::from_utf8(bytes).map_err(|_| Error::Invalid)?;
        let payload = Payload::BrowserSession {
            site: provider.as_str().into(),
            account_id: account_id.into(),
            storage_state_json: storage_state_json.into(),
            captured_at: timestamp(OffsetDateTime::now_utc()),
        };
        let checked = Verification {
            identity: VerifiedIdentity::BrowserSession {
                account_id: account_id.into(),
            },
            expires_at: None,
        };
        self.save_bound_credential(actor, &payload, &checked, None)
            .await
    }

    // Record the attempt before preflight. Lock, approval and thermal denials
    // get the same pair of events without unsealing the session.
    pub(crate) async fn start_browser_use(&self, actor: &Actor, id: &str) -> Result<BrowserUse> {
        let mut tx = self.database.write().await?;
        let credential = match metadata(&mut tx, id).await {
            Ok(row) => Some(row.id),
            Err(Error::NotFound | Error::Invalid) => None,
            Err(error) => return Err(error),
        };
        let operation = Event {
            target: Some(TargetAction::BrowserPrefill),
            ..Event::ok(Action::UseStarted, credential.as_deref())
        }
        .insert(&mut tx, actor)
        .await?;
        tx.commit().await?;
        Ok(BrowserUse {
            credential,
            operation,
        })
    }

    pub(crate) async fn load_browser_session(
        &self,
        attempt: &BrowserUse,
        provider: Provider,
    ) -> Result<(i32, Payload)> {
        let id = attempt.credential.as_deref().ok_or(Error::NotFound)?;
        let mut tx = self.database.pool.begin().await?;
        self.active(&mut tx).await?;
        let row = metadata(&mut tx, id).await?;
        if !provider.is_browser_session() || row.provider != provider.as_str() {
            return Err(Error::Target);
        }
        let session = self.match_payload(&mut tx, Some(&row), TargetAction::BrowserPrefill, |payload| {
            matches!(payload, Payload::BrowserSession { site, .. } if site == provider.as_str())
        }).await?;
        tx.commit().await?;
        Ok(session)
    }

    pub(crate) async fn finish_browser_use(
        &self,
        actor: &Actor,
        attempt: &BrowserUse,
        version: Option<i32>,
        outcome: &'static str,
        code: Option<&'static str>,
    ) -> Result<()> {
        let mut tx = self.database.write().await?;
        let id = attempt.credential.as_deref();
        if let (Some(id), Some(version)) = (id, version) {
            sqlx::query(
                "UPDATE credentials SET last_used_at = ? WHERE id = ? AND current_version = ?",
            )
            .bind(timestamp(OffsetDateTime::now_utc()))
            .bind(id)
            .bind(version)
            .execute(&mut *tx)
            .await?;
        }
        Event {
            operation: Some(&attempt.operation),
            target: Some(TargetAction::BrowserPrefill),
            outcome,
            code,
            ..Event::ok(Action::Use, id)
        }
        .insert(&mut tx, actor)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
