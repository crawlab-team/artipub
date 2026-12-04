-- Allow WeChat API credentials alongside existing browser sessions.
PRAGMA defer_foreign_keys = ON;

CREATE TABLE credentials_new (
    id TEXT NOT NULL PRIMARY KEY,
    provider TEXT NOT NULL,
    account_label TEXT NOT NULL CHECK (
        length(account_label) BETWEEN 1 AND CASE WHEN provider = 'linkedin' THEN 142 ELSE 128 END
        AND instr(account_label, char(10)) = 0 AND instr(account_label, char(13)) = 0),
    kind TEXT NOT NULL CHECK (kind IN
        ('oauth_token', 'app_password', 'api_token', 'session_cookie', 'browser_session')),
    status TEXT NOT NULL CHECK (status IN ('valid', 'expiring', 'failed', 'revoked')),
    expires_at TEXT,
    last_used_at TEXT,
    last_checked_at TEXT,
    last_error_code TEXT,
    last_error_summary TEXT,
    current_version INTEGER,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revoked_at TEXT,
    CHECK (CASE
        WHEN provider = 'wechat_oa' THEN kind IN ('browser_session', 'api_token')
        ELSE (provider IN ('juejin', 'zhihu', 'xiaohongshu')) = (kind = 'browser_session')
    END),
    CHECK ((status = 'revoked' AND current_version IS NULL AND revoked_at IS NOT NULL)
        OR (status <> 'revoked' AND current_version IS NOT NULL AND revoked_at IS NULL)),
    FOREIGN KEY (id, current_version) REFERENCES credential_versions (credential_id, version)
        DEFERRABLE INITIALLY DEFERRED
);

INSERT INTO credentials_new SELECT * FROM credentials;
DROP TABLE credentials;
ALTER TABLE credentials_new RENAME TO credentials;

-- Dropping the parent queues deferred violations. Check the restored references
-- explicitly before resetting that queue. SQLx commits the entire migration.
CREATE TEMP TABLE credential_migration_fk_check (violations INTEGER CHECK (violations = 0));
INSERT INTO credential_migration_fk_check SELECT count(*) FROM pragma_foreign_key_check;
DROP TABLE credential_migration_fk_check;
PRAGMA defer_foreign_keys = OFF;
