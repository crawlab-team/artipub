#![cfg(unix)]

use kirzner::{
    BusinessStore,
    browser_runner::{self, CommandSpec, Draft, Error, Prefill, Runner, Status},
    credentials::{
        Actor, AuditFilter, Provider, STORAGE_STATE_LIMIT, Store,
        crypto::{self, Keys, MasterKey},
    },
};
use serde_json::json;
use sqlx::{SqlitePool, migrate::Migrator, sqlite::SqliteConnectOptions};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const SECRET: &str = "synthetic-session-value";
const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let id = u128::from_be_bytes(crypto::random().unwrap());
        let path = std::env::temp_dir().join(format!("kirzner-browser-test-{id:x}"));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn url(&self) -> String {
        format!("sqlite://{}", self.path("test.sqlite").display())
    }

    async fn store(&self) -> Store {
        BusinessStore::connect(&self.url())
            .await
            .unwrap()
            .credential_database()
            .open(Keys::new(MasterKey::parse(KEY).unwrap(), None).unwrap())
            .await
            .unwrap()
    }

    async fn pool(&self) -> SqlitePool {
        let options: SqliteConnectOptions = self.url().parse().unwrap();
        SqlitePool::connect_with(options.create_if_missing(true).foreign_keys(true))
            .await
            .unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn session(value: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "cookies": [{
            "name": "synthetic", "value": value, "domain": ".juejin.cn",
            "path": "/", "expires": -1, "httpOnly": true, "secure": true, "sameSite": "Lax"
        }],
        "origins": [{
            "origin": "https://juejin.cn",
            "localStorage": [{"name": "example", "value": "synthetic-origin-value"}]
        }]
    }))
    .unwrap()
}

#[tokio::test]
async fn migration_0006_preserves_0005_data_and_constraints() {
    let scratch = Scratch::new();
    let pool = scratch.pool().await;
    let current = Migrator::with_migrations(
        sqlx::migrate!("./migrations/sqlite")
            .iter()
            .filter(|migration| migration.version <= 6)
            .cloned()
            .collect(),
    );
    let previous = Migrator::with_migrations(
        current
            .iter()
            .filter(|migration| migration.version <= 5)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO credentials
        (id, provider, account_label, kind, status, current_version, created_at, updated_at)
        VALUES ('old', 'x', 'X OAuth app', 'oauth_token', 'valid', 1, 'old', 'old')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO credential_versions VALUES
        ('old', 1, 'key', 'key', 'aes-256-gcm', zeroblob(12), zeroblob(48),
         zeroblob(12), zeroblob(32), 'old', NULL)",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO credential_account_bindings VALUES ('x', 'oauth:app', 'old')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO credential_audit_log VALUES
        ('old-start', 'old', NULL, 'system', 'kirzner-cli', 'use_started', 'publish.post', 'ok', NULL, 'old'),
        ('old-finish', 'old', 'old-start', 'system', 'kirzner-cli', 'use', 'publish.post', 'ok', NULL, 'old')")
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO campaigns VALUES ('old','old','Old campaign','','2026-12-01','2026-12-02','old')")
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO x_post_receipts VALUES ('123', '456', 'old')")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    current.run(&pool).await.unwrap();
    let preserved: (String, i64, String, String, String, String) = sqlx::query_as(
        "SELECT c.account_label, length(v.ciphertext), b.account, a.operation_id, p.title, x.user_id
         FROM credentials c JOIN credential_versions v ON v.credential_id = c.id
         JOIN credential_account_bindings b ON b.credential_id = c.id
         JOIN credential_audit_log a ON a.credential_id = c.id
         CROSS JOIN campaigns p CROSS JOIN x_post_receipts x
         WHERE a.id = 'old-finish' AND x.tweet_id = '123'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        preserved,
        (
            "X OAuth app".into(),
            32,
            "oauth:app".into(),
            "old-start".into(),
            "Old campaign".into(),
            "456".into()
        )
    );
    let migration: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(migration, 6);
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(violations, 0);
    for sql in [
        "DELETE FROM credential_audit_log WHERE id = 'old-finish'",
        "UPDATE credential_audit_log SET outcome = 'error' WHERE id = 'old-finish'",
        "DELETE FROM credentials WHERE id = 'old'",
        "UPDATE credentials SET current_version = 2 WHERE id = 'old'",
        "UPDATE credentials SET kind = 'browser_session' WHERE id = 'old'",
        "UPDATE credentials SET provider = 'zhihu' WHERE id = 'old'",
        "INSERT INTO x_post_receipts VALUES ('invalid', '456', 'old')",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
}

#[tokio::test]
async fn import_encrypts_and_validates_sessions_without_reflecting_secrets() {
    let scratch = Scratch::new();
    let store = scratch.store().await;
    let actor = Actor::system();
    for name in ["juejin", "zhihu", "xiaohongshu", "wechat_oa"] {
        let platform = browser_runner::platform(name).unwrap();
        let row = store
            .import_browser_session(&actor, platform, "owner-1", &session(SECRET))
            .await
            .unwrap();
        assert_eq!(row.provider, name);
        assert_eq!(row.kind, "browser_session");
        assert_eq!(row.account_label, format!("{name}:owner-1"));
        let next = store
            .import_browser_session(&actor, platform, "owner-1", br#"{"cookies":[]}"#)
            .await
            .unwrap();
        assert_eq!(next.id, row.id);
        assert_eq!(next.current_version, Some(2));
    }
    let pool = scratch.pool().await;
    let versions: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT cipher_alg, ciphertext FROM credential_versions")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(versions.len(), 8);
    for (algorithm, ciphertext) in versions {
        assert_eq!(algorithm, "aes-256-gcm");
        assert!(
            !ciphertext
                .windows(SECRET.len())
                .any(|bytes| bytes == SECRET.as_bytes())
        );
    }

    for invalid in [
        b"not json".as_slice(),
        br#"{"origins":[]}"#,
        br#"{"cookies":{}}"#,
        br#"{"cookies":[],"origins":null}"#,
        br#"{"cookies":[{"name":"incomplete"}]}"#,
        br#"{"cookies":[],"origins":[{"origin":"https://example.com/path","localStorage":[]}]}"#,
    ] {
        assert!(
            store
                .import_browser_session(&actor, Provider::Juejin, "owner", invalid)
                .await
                .is_err()
        );
    }
    assert!(
        store
            .import_browser_session(
                &actor,
                Provider::Zhihu,
                "owner",
                &vec![b' '; STORAGE_STATE_LIMIT + 1]
            )
            .await
            .is_err()
    );
    for account in [
        "owner\r\n",
        "owner/path",
        "所有者",
        SECRET,
        "pre-synthetic-session-value-post",
        "synthetic-origin-value",
    ] {
        let error = store
            .import_browser_session(&actor, Provider::Juejin, account, &session(SECRET))
            .await
            .unwrap_err();
        assert_eq!(error, kirzner::credentials::Error::Invalid);
        assert!(!error.to_string().contains(SECRET));
    }
    assert!(matches!(
        browser_runner::platform("v2ex"),
        Err(Error::ManualOnly)
    ));
    assert!(
        store
            .import_browser_session(&actor, Provider::X, "owner", &session(SECRET))
            .await
            .is_err()
    );
}

const MOCK: &str = r#"
set -eu
mode=$1 marker=$2 release=$3 state=$4 payload=$5 platform=$6
test "$(stat -c '%a' "$state")" = 600
test "$(stat -c '%a' "$(dirname "$state")")" = 700
test -z "${KIRZNER_MASTER_KEY:-}"
grep -q synthetic-session-value "$state"
grep -q Approved "$payload"
printf '%s\n' "$state" > "$marker"
if [ "$mode" = failure ]; then
    printf '%s\n' synthetic-session-value >&2
    exit 1
fi
if [ "$mode" = verify ]; then
    printf '{"status":"needs_human_verification","platform":"%s","url":"https://juejin.cn/editor/drafts/new"}\n' "$platform"
    exit
fi
if [ "$mode" = hold ]; then
    exec 3<"$state"
fi
if [ "$mode" = hang ]; then
    # This grandchild retains the browser runner's inherited lock descriptor.
    sleep 20 &
    printf '%s\n' "$!" > "$release"
fi
printf '{"status":"ready_for_owner_confirm","platform":"%s","url":"https://juejin.cn/editor/drafts/new","steps_remaining":1}\n' "$platform"
if [ "$mode" = hang ]; then
    wait
fi
if [ "$mode" = hold ]; then
    for unused in $(seq 1 200); do
        if [ -e "$release" ]; then
            test ! -e "$state"
            test "$(tr -d '\000' <&3 | wc -c)" -eq 0
            exit
        fi
        sleep 0.05
    done
    exit 1
fi
"#;

struct Fixture {
    scratch: Scratch,
    store: Store,
    actor: Actor,
    id: String,
    draft: PathBuf,
    hash: String,
}

impl Fixture {
    async fn new() -> Self {
        let scratch = Scratch::new();
        let store = scratch.store().await;
        let actor = Actor::system();
        let credential = store
            .import_browser_session(&actor, Provider::Juejin, "owner-1", &session(SECRET))
            .await
            .unwrap();
        let draft = scratch.path("draft.json");
        fs::write(
            &draft,
            br#"{"title":"Approved","body":"Text","tags":["example"],"images":["draft.png"]}"#,
        )
        .unwrap();
        fs::write(
            scratch.path("draft.png"),
            b"\x89PNG\r\n\x1a\nsynthetic-image",
        )
        .unwrap();
        let hash = browser_runner::approval_hash(
            Provider::Juejin,
            &credential.id,
            &Draft::read(&draft).unwrap(),
            &scratch.0,
        )
        .unwrap();
        Self {
            scratch,
            store,
            actor,
            id: credential.id,
            draft,
            hash,
        }
    }

    fn request(&self) -> Prefill<'_> {
        Prefill {
            data_dir: &self.scratch.0,
            provider: Provider::Juejin,
            credential_id: &self.id,
            post_path: &self.draft,
            approval_hash: &self.hash,
        }
    }

    fn runner(&self, mode: &str, gate: &str) -> Runner {
        Runner::new(
            CommandSpec::new("/bin/sh", ["-c", gate]),
            CommandSpec::new(
                "/bin/sh",
                [
                    "-c",
                    MOCK,
                    "mock",
                    mode,
                    self.scratch.path("marker").to_str().unwrap(),
                    self.scratch.path("release").to_str().unwrap(),
                ],
            ),
        )
    }

    fn removed_state(&self) {
        let path = fs::read_to_string(self.scratch.path("marker")).unwrap();
        let path = Path::new(path.trim_end());
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    async fn assert_browser_group_released_lock(&self) {
        let lock = fs::OpenOptions::new()
            .write(true)
            .open(self.scratch.path("browser-runner.lock"))
            .unwrap();
        // Killing a group schedules signal delivery for each process.
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match lock.try_lock() {
                    Ok(()) => break,
                    Err(fs::TryLockError::WouldBlock) => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(error) => panic!("cannot check browser lock: {error}"),
                }
            }
        })
        .await
        .expect("the browser grandchild still holds the lock");
    }

    async fn audit_codes(&self) -> Vec<String> {
        let page = self
            .store
            .audit(AuditFilter {
                credential_id: Some(self.id.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut codes = Vec::new();
        for event in page.events.iter().filter(|event| event.action == "use") {
            let operation = event.operation_id.as_deref().unwrap();
            assert_eq!(event.target_action.as_deref(), Some("browser.prefill"));
            assert!(page.events.iter().any(|started| started.id == operation
                && started.action == "use_started"
                && started.target_action == event.target_action));
            codes.push(event.detail_code.clone().unwrap_or_else(|| "ok".into()));
        }
        assert_eq!(
            codes.len(),
            page.events
                .iter()
                .filter(|event| event.action == "use_started")
                .count()
        );
        assert!(!serde_json::to_string(&page).unwrap().contains(SECRET));
        codes.sort();
        codes
    }
}

#[tokio::test]
async fn short_flags_and_indexed_db_survive_import_and_open() {
    let fixture = Fixture::new().await;
    let mut state: serde_json::Value = serde_json::from_slice(&session(SECRET)).unwrap();
    let mut flag = state["cookies"][0].clone();
    flag["name"] = json!("enabled");
    flag["value"] = json!("1");
    state["cookies"].as_array_mut().unwrap().push(flag);
    let origin = &mut state["origins"][0];
    origin["localStorage"] = json!([
        {"name": "enabled", "value": "on"},
        {"name": "display", "value": "own"}
    ]);
    origin["indexedDB"] = json!([{"name": "preferences", "version": 1, "stores": []}]);
    let row = fixture
        .store
        .import_browser_session(
            &fixture.actor,
            Provider::Juejin,
            "owner-1",
            &serde_json::to_vec(&state).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(row.id, fixture.id);
    assert_eq!(row.current_version, Some(2));
    let receipt = fixture
        .runner("success", "exit 0")
        .run(
            &fixture.store,
            &fixture.actor,
            fixture.request(),
            |_| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(receipt.status, Status::ReadyForOwnerConfirm);

    let reflected = fixture
        .store
        .import_browser_session(
            &fixture.actor,
            Provider::Juejin,
            "owner-12345678",
            &session("12345678"),
        )
        .await;
    assert!(matches!(
        reflected,
        Err(kirzner::credentials::Error::Invalid)
    ));
}

#[tokio::test]
async fn stopping_or_dropping_the_runner_releases_the_grandchilds_lock() {
    let fixture = Fixture::new().await;
    let runner = fixture.runner("hang", "exit 0");
    let result = runner
        .run(&fixture.store, &fixture.actor, fixture.request(), |_| {
            assert!(fixture.scratch.path("release").is_file());
            Err(std::io::Error::other("synthetic receipt failure"))
        })
        .await;
    assert!(matches!(result, Err(Error::RunnerFailed)));
    fixture.assert_browser_group_released_lock().await;
    fixture.removed_state();
    fs::remove_file(fixture.scratch.path("release")).unwrap();

    let (ready, receipt) = tokio::sync::oneshot::channel();
    {
        let run = runner.run(&fixture.store, &fixture.actor, fixture.request(), |_| {
            ready.send(()).unwrap();
            Ok(())
        });
        tokio::pin!(run);
        tokio::select! {
            ready = tokio::time::timeout(Duration::from_secs(5), receipt) => {
                ready.unwrap().unwrap();
                assert!(fixture.scratch.path("release").is_file());
            }
            result = &mut run => panic!("mock browser exited before cancellation: {result:?}"),
        }
    }
    fixture.assert_browser_group_released_lock().await;
    fixture.removed_state();
    fixture
        .runner("success", "exit 0")
        .run(
            &fixture.store,
            &fixture.actor,
            fixture.request(),
            |_| Ok(()),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn approved_runs_erase_private_state_on_success_and_child_failure() {
    let fixture = Fixture::new().await;
    let success = fixture
        .runner("success", "exit 0")
        .run(
            &fixture.store,
            &fixture.actor,
            fixture.request(),
            |receipt| {
                assert_eq!(receipt.status, Status::ReadyForOwnerConfirm);
                assert_eq!(receipt.steps_remaining, Some(1));
                assert!(!serde_json::to_string(receipt).unwrap().contains(SECRET));
                Ok(())
            },
        )
        .await
        .unwrap();
    assert_eq!(success.status, Status::ReadyForOwnerConfirm);
    fixture.removed_state();

    let error = fixture
        .runner("failure", "exit 0")
        .run(&fixture.store, &fixture.actor, fixture.request(), |_| {
            panic!("unexpected receipt")
        })
        .await
        .unwrap_err();
    assert!(matches!(error, Error::RunnerFailed));
    assert!(!error.to_string().contains(SECRET));
    fixture.removed_state();

    let verification = fixture
        .runner("verify", "exit 0")
        .run(
            &fixture.store,
            &fixture.actor,
            fixture.request(),
            |_| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(verification.status, Status::NeedsHumanVerification);
    assert_eq!(verification.steps_remaining, None);
    fixture.removed_state();
    assert_eq!(
        fixture.audit_codes().await,
        ["needs_human_verification", "ok", "runner_failed"]
    );
}

#[tokio::test]
async fn lock_covers_owner_review_and_state_is_erased_while_window_is_open() {
    let fixture = Fixture::new().await;
    let runner = fixture.runner("hold", "exit 0");
    let (ready, ready_signal) = tokio::sync::oneshot::channel();
    let first = runner.run(&fixture.store, &fixture.actor, fixture.request(), |_| {
        ready.send(()).unwrap();
        Ok(())
    });
    let second = async {
        tokio::time::timeout(Duration::from_secs(5), ready_signal)
            .await
            .unwrap()
            .unwrap();
        let state = fs::read_to_string(fixture.scratch.path("marker")).unwrap();
        assert!(!Path::new(state.trim_end()).exists());
        let error = fixture
            .runner("success", "exit 0")
            .run(&fixture.store, &fixture.actor, fixture.request(), |_| {
                panic!("unexpected receipt")
            })
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Busy));
        fs::write(fixture.scratch.path("release"), "").unwrap();
    };
    let (result, ()) = tokio::join!(first, second);
    result.unwrap();
    fixture.removed_state();
    assert_eq!(fixture.audit_codes().await, ["browser_busy", "ok"]);
}

#[tokio::test]
async fn approval_image_changes_and_thermal_block_stop_before_session_use() {
    let fixture = Fixture::new().await;
    let runner = fixture.runner("success", "exit 75");
    fs::write(
        fixture.scratch.path("draft.png"),
        b"\x89PNG\r\n\x1a\nchanged-image",
    )
    .unwrap();
    let result = runner
        .run(&fixture.store, &fixture.actor, fixture.request(), |_| {
            panic!("unexpected receipt")
        })
        .await;
    assert!(matches!(result, Err(Error::ApprovalMismatch)));

    fs::write(
        fixture.scratch.path("draft.png"),
        b"\x89PNG\r\n\x1a\nsynthetic-image",
    )
    .unwrap();
    sqlx::query("UPDATE credential_versions SET ciphertext = zeroblob(length(ciphertext))")
        .execute(&fixture.scratch.pool().await)
        .await
        .unwrap();
    let result = runner
        .run(&fixture.store, &fixture.actor, fixture.request(), |_| {
            panic!("unexpected receipt")
        })
        .await;
    assert!(matches!(result, Err(Error::ThermalBlocked)));
    assert!(!fixture.scratch.path("marker").exists());
    assert!(
        fixture
            .store
            .get(&fixture.id)
            .await
            .unwrap()
            .last_used_at
            .is_none()
    );
    assert_eq!(
        fixture.audit_codes().await,
        ["approval_mismatch", "thermal_blocked"]
    );
}
