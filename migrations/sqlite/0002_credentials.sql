CREATE TABLE credentials (
    id TEXT NOT NULL PRIMARY KEY,
    provider TEXT NOT NULL,
    account_label TEXT NOT NULL CHECK (length(account_label) BETWEEN 1 AND 128
        AND instr(account_label, char(10)) = 0 AND instr(account_label, char(13)) = 0),
    kind TEXT NOT NULL CHECK (kind IN
        ('oauth_token', 'app_password', 'api_token', 'session_cookie')),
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
    CHECK ((status = 'revoked' AND current_version IS NULL AND revoked_at IS NOT NULL)
        OR (status <> 'revoked' AND current_version IS NOT NULL AND revoked_at IS NULL)),
    FOREIGN KEY (id, current_version) REFERENCES credential_versions (credential_id, version)
        DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE credential_versions (
    credential_id TEXT NOT NULL REFERENCES credentials (id),
    version INTEGER NOT NULL CHECK (version BETWEEN 1 AND 2147483647),
    kek_id TEXT,
    payload_kek_id TEXT NOT NULL,
    cipher_alg TEXT NOT NULL CHECK (cipher_alg = 'aes-256-gcm'),
    dek_nonce BLOB,
    wrapped_dek BLOB,
    payload_nonce BLOB NOT NULL CHECK (length(payload_nonce) = 12),
    ciphertext BLOB NOT NULL CHECK (length(ciphertext) > 16),
    created_at TEXT NOT NULL,
    rotated_at TEXT,
    PRIMARY KEY (credential_id, version),
    CHECK ((rotated_at IS NULL AND kek_id IS NOT NULL
            AND dek_nonce IS NOT NULL AND length(dek_nonce) = 12
            AND wrapped_dek IS NOT NULL AND length(wrapped_dek) = 48)
        OR (rotated_at IS NOT NULL AND kek_id IS NULL
            AND dek_nonce IS NULL AND wrapped_dek IS NULL))
);

CREATE TABLE credential_audit_log (
    id TEXT NOT NULL PRIMARY KEY,
    credential_id TEXT REFERENCES credentials (id),
    operation_id TEXT REFERENCES credential_audit_log (id),
    actor_type TEXT NOT NULL CHECK (actor_type IN ('user', 'agent', 'system')),
    actor_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN
        ('create', 'rotate', 'revoke', 'use_started', 'use', 'health_check', 'kek_rotate')),
    target_action TEXT,
    outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'denied', 'error')),
    detail_code TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE credential_key_state (
    singleton INTEGER NOT NULL PRIMARY KEY CHECK (singleton = 1),
    product TEXT NOT NULL,
    active_kek_id TEXT NOT NULL
);

CREATE TABLE credential_kek_usage (
    kek_id TEXT NOT NULL PRIMARY KEY,
    created_at TEXT NOT NULL,
    reserved_wraps INTEGER NOT NULL CHECK (reserved_wraps BETWEEN 0 AND 268435455)
);

CREATE TRIGGER credential_audit_no_update
BEFORE UPDATE ON credential_audit_log
BEGIN
    SELECT RAISE(ABORT, 'credential_audit_log is append-only');
END;

CREATE TRIGGER credential_audit_no_delete
BEFORE DELETE ON credential_audit_log
BEGIN
    SELECT RAISE(ABORT, 'credential_audit_log is append-only');
END;

CREATE UNIQUE INDEX credential_one_live_wrap
    ON credential_versions (credential_id) WHERE rotated_at IS NULL;
CREATE INDEX credential_audit_page ON credential_audit_log (created_at DESC, id DESC);

CREATE TABLE api_tokens (
    id TEXT NOT NULL PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('owner', 'agent', 'monitoring')),
    actor_id TEXT NOT NULL,
    token_prefix TEXT NOT NULL,
    token_sha256 BLOB NOT NULL UNIQUE CHECK (length(token_sha256) = 32),
    capabilities_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT,
    last_used_at TEXT
);

CREATE TABLE credential_account_bindings (
    provider TEXT NOT NULL,
    account TEXT NOT NULL,
    credential_id TEXT NOT NULL PRIMARY KEY REFERENCES credentials (id)
);
CREATE INDEX credential_import_binding ON credential_account_bindings (provider, account);
