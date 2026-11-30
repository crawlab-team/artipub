# Shared encrypted credential store

**Status** — Draft for review. Contract and envelope schema version 1.

## 1. Purpose and scope

User-facing products store their outbound platform credentials in their own
database. The language-neutral contract covers storage bytes, lifecycle and
server-mediated use for Go (Crawlab), Rust (Kirzner) and TypeScript/Node products.
Kirzner's Axum/SQLite server is the first server reference implementation.
Its React/TypeScript frontend is the UI and HTTP client reference implementation.

The store belongs to the product's server and its authorized CLI. Kirzner's
business core stays independently usable, and external executors retain their
own tools, credentials and scheduling. The store does not grant platform scopes
or publishing approval. A general-purpose secrets manager, shared cross-product
database, root/OS compromise and live-process memory dumps are outside scope.

## 2. Crypto and storage format

Generate a fresh 32-byte data encryption key (DEK) for each credential version.
AES-256-GCM encrypts the payload with that DEK and wraps the DEK with the active
32-byte master key (KEK). Each operation uses an independent 12-byte random
nonce from the OS CSPRNG and a 16-byte tag. Store each GCM result as ciphertext
followed by tag. Authenticate before returning any plaintext to the caller.
Generate a new wrap nonce on every re-wrap. Rotate each KEK before 2³² wrapping
encryptions across its entire lifetime, including replicas and retries.

AAD is the following exact UTF-8 string, with literal ASCII pipes and no final
newline. Angle brackets denote substitutions and are omitted from the bytes.

```text
credentials|1|<credential_id>|<version>|<kek_id>|<purpose>|<provider>|<kind>
```

IDs are lowercase hyphenated UUIDv4 for credentials and lowercase 64-digit hex
for KEKs. Versions are positive signed 32-bit integers in decimal without
leading zeroes. Providers use lowercase ASCII letters, digits and underscores
and start with a letter. Kinds use the enum below. These domains exclude pipes.
The provider and kind bindings prevent changing which adapter interprets the
secret by editing plaintext metadata.

- For `wrap`, use the current `credential_versions.kek_id` and purpose `wrap`.
- For `payload`, use `credential_versions.payload_kek_id` and purpose
  `payload`. This is the KEK ID at version creation, copied from `kek_id` and
  immutable for that version. It is an AAD field only and never selects a key.

A mutable KEK ID in payload AAD would make the existing payload tag fail after
rotation. The separate creation-time ID binds the payload while the current
KEK ID binds the wrap. Decrypt by rebuilding both AAD values from the selected
row and its parent credential, then opening the wrap before opening the payload.

### SQLite schema

Enable `PRAGMA foreign_keys = ON` on every connection. The `1` in the AAD is
the schema version of these tables. A new envelope format requires a new
explicit decoder. For Postgres/MySQL use `BYTEA`/`BLOB` for bytes and bounded
ASCII identifier columns with exact comparison. Add the circular FK after
table creation, or enforce the same pointer invariant in a locked transaction
where a deferred FK is unavailable. Store UTC timestamps as RFC 3339 strings
with millisecond precision and a `Z` suffix.

```sql
CREATE TABLE credentials (
    id TEXT NOT NULL PRIMARY KEY,
    provider TEXT NOT NULL,
    account_label TEXT NOT NULL,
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
    active_kek_id TEXT NOT NULL
);
```

Only the current version of a non-revoked credential has a usable wrap.
Create, replace and revoke update that invariant and their audit event in one
transaction. Replacement increments the version, creates a fresh DEK and
retires the old wrap by clearing `kek_id`, `dek_nonce` and `wrapped_dek` and
setting `rotated_at`. Revocation retires the current wrap the same way, clears
the current pointer and keeps the metadata and audit trail. A revoked ID is
terminal. `credential_id` in audit is null for store-wide events or denials
where no credential was resolved. The server generates UUIDv4 audit IDs.
`account_label` is a non-secret display label. Error summaries come from a
fixed server mapping of codes to safe messages.

### Encrypted payload

Serialize compact UTF-8 JSON using RFC 8785 (JCS). Each object below is the
payload itself, with display metadata omitted. Strings are nonempty.
Omit absent optional fields, reject unknown fields for the chosen provider and
kind, and preserve secret bytes represented by the JSON strings without
trimming or normalization. The examples are synthetic.

| Kind or adapter | Fields |
| --- | --- |
| `oauth_token` | `{"access_token":"example","refresh_token":"example"}` with an optional `refresh_token`. |
| `app_password` | `{"identifier":"example","password":"example"}` with a normalized handle as `identifier` for Bluesky. |
| `api_token` | `{"token":"example"}` is the base form and the GitHub form. |
| Vercel `api_token` | `{"project_id":"example","team_id":"example","token":"example"}` with `team_id` required for team projects and omitted for personal projects. |
| `session_cookie` | `{"cookies":[{"name":"example","value":"example"}]}` contains only permitted cookies for the adapter's fixed HTTPS origin, with unique names. |

A provider adapter owns target binding and scope checks. It must not send a
credential to caller-supplied URLs or follow cross-origin redirects with it.
For example, a Bluesky adapter checks the encrypted handle against the
approved account and uses its verified PDS. A Vercel adapter gets team/project
scope from the encrypted payload. Neither uses the display label as identity.

## 3. Master key and zero-loss rotation

Select keys in order from a compatible KMS provider (future and optional), OS
keyring, or `<PRODUCT>_MASTER_KEY` (for Kirzner, `KIRZNER_MASTER_KEY`). An env
key is exactly 32 decoded bytes, as 43 characters of canonical unpadded
base64url or 64 hexadecimal digits. The KEK ID is the lowercase hexadecimal
SHA-256 of the raw key. Use a separate KEK per product database. A KMS integration
must supply the same key identity and AES-GCM nonce, AAD and tag semantics.
A configured source failure must fail closed. Only KEKs may live in env as secrets.

One KEK is active for new writes. The selected source may supply the previous
key for rotation (`<PRODUCT>_MASTER_KEY_PREVIOUS` for env) or a map of
`{kek_id: key}` entries. Validate that each map ID matches its key. Initialize
`credential_key_state` at store setup. Every mutation that creates a wrap must
read its active ID inside the same write transaction. A process missing the
selected key fails closed.

1. Stage the new key and load both keys in all server and CLI instances before
   switching the active ID. Take a recoverable pre-rotation backup and retain
   its required KEKs separately under the backup retention policy.
2. In one serialized write transaction (SQLite `BEGIN IMMEDIATE` or a
   key-state row lock), open every active wrap with its old KEK and wrap
   AAD. Seal the same DEK with the new KEK, fresh nonce and new wrap AAD.
   Update only `kek_id`, `dek_nonce` and `wrapped_dek` on version rows.
   Any missing key or authentication failure rolls back the whole operation.
3. In that transaction, confirm that every live wrap uses the new ID and
   that the count of rows with the old `kek_id` is zero. Switch the active ID
   and commit a `kek_rotate` audit event. The persisted active ID prevents
   a stale writer from adding a wrap under the retired key after the check.
4. On a fresh DB snapshot, confirm the zero count and open every live envelope
   with the new key. Let in-flight reads finish, then remove the old key from
   live env/keyring configuration. Keep the separate recovery copy while a retained backup
   requires it, or replace that backup before retiring the old key entirely.
   `payload_kek_id` values can still name the retired key.

Never put plaintext, keys or capture input into logs, traces, crash dumps,
generic serializers or `Debug` output. Keep plaintext scoped to provider use
and zeroize mutable key and plaintext buffers where supported. Managed strings
and runtime copies can remain until collected. A compromised KEK paired with a
prior DB copy requires upstream credential replacement as well as KEK rotation.

## 4. HTTP API and server-side agent broker

**A saved secret is never returned by any API endpoint, UI response, error
message or log.** Omit payloads, ciphertext, keys and nonces from responses.
Set `Cache-Control: no-store` on credential and capture responses. Disable body
logging and tracing for submissions and callbacks. TLS is required across
hosts. Require authenticated authorization for each workspace and operation,
plus same-origin/CSRF checks for browser mutations. Kirzner's current loopback
and origin checks alone cannot distinguish an owner from an agent.

| Endpoint | Authorized behavior |
| --- | --- |
| `GET /api/credentials` | Owner lists ID, provider, account label, kind, current version, status, timestamps and safe error fields. |
| `POST /api/credentials` | Owner submits a write-only manual payload. Verify upstream and return metadata only. Capture completion invokes the same server-side create operation. |
| `POST /api/credentials/{id}/rotate` | Owner submits a write-only replacement with the expected version. Verify, then replace atomically. A stale version yields `409`. Return metadata only. Capture completion invokes the same rotate operation. |
| `POST /api/credentials/{id}/revoke` | Owner confirms revocation. Retire the wrap atomically and return revoked metadata. Repeated calls return that state. |
| `POST /api/credentials/{id}/verify` | Owner asks for a lightweight authenticated provider check without a publishing write. Return updated metadata. Discard results for an obsolete or revoked version. |
| `POST /api/credentials/capture/start` | Owner starts an expiring, single-use capture bound to the session, provider and create/rotate intent, including ID and expected version for rotation. Return a capture ID and safe next step. |
| `GET /api/credentials/capture/callback`, `POST /api/credentials/capture/complete` | Server validates provider callback state and OAuth PKCE, or accepts an authenticated supervised capture from a supported connector. Consume once, store directly in the intended operation, and return only a safe redirect or metadata. |
| `GET /api/credentials/audit` | Owner reads cursor-paginated events, optionally filtered by `credential_id`, `actor_id` or `action`. Order by `created_at DESC, id DESC`. |

A check sets `valid` on success or `expiring` if successful and expiry is within
seven days. Check failure sets `failed` with a sanitized code, distinguishing
authentication, expiry and transient failure. Null expiry means unknown.
Known expired secrets are ineligible for use. A failed replacement leaves the
current credential intact. A supported OAuth refresh that yields new payload
bytes goes through version replacement. Local revoke blocks new use in this
store. Provider revocation is separate and may require an owner action.
Only `valid` or `expiring` credentials can be admitted. A call admitted
before revoke can finish.

Agents call authorized capability endpoints, such as `publish.draft` or
`monitoring.fetch`, under a server-verified actor identity. The server checks
action scope and approval, resolves the credential and specific target from
server configuration, and executes the provider call internally. No agent can
read raw credentials, change bindings or choose an arbitrary outbound host.
Check the current version and status and persist `use_started` in one admission
transaction serialized with rotation and revocation. Record a `use`
outcome, including denials and errors. Set the outcome's `operation_id` to
the start event's ID when one exists. Success updates `last_used_at` only
for the version still current. Audit records carry the actor, credential,
target action and safe result code. A crash can leave a start without an
outcome, which does not authorize a retry. Return only allowlisted result
fields to the caller.

A read-only cross-service endpoint such as `GET /api/monitoring/summary` for
Ostrom requires its own scoped, high-entropy bearer token even on the tailnet.
Kirzner stores only the token's SHA-256 digest plus scope and compares the
digest in constant time. The token authorizes reading the summary only, and is
distinct from the platform credentials used by Kirzner's collectors. Scope
and verification data belong to inbound access control, outside these tables.

## 5. Agent-first Credentials page

Show connection status and issues first. Each row or card shows the provider,
account label, `valid`/`expiring`/`failed`/`revoked` badge, last use and expiry
when known. A drawer shows recent audited activity. Use at least 15 px text,
one column at 390 px and at most two cards per row at 1280 px.

Add and Rotate offer OAuth or supervised browser sign-in where the platform
and product permit capture. Keep manual paste collapsed as a secondary option
for app passwords and API tokens such as Bluesky and Vercel. Clear sensitive
input when submission starts, including on errors. Never persist it in
browser storage or offer a reveal action. Expose one-click Rotate and Test
actions and a Revoke action with confirmation. Existing Kirzner supervised
publishing adapters retain their visible-browser boundary. Adding browser
session capture to one requires an explicit scope decision for that adapter.

## 6. Threat model

| Threat | Mitigation | Residual risk or non-goal |
| --- | --- | --- |
| Database or backup stolen without the master key | AES-GCM envelopes and a separately held KEK | Display metadata and activity remain visible. |
| Database attacker swaps ciphertext, edits binding fields, or downgrades an envelope | GCM authenticates schema version, credential ID, version, KEK ID, purpose, provider and kind. Reject unknown formats. | A consistent old snapshot or restored historical wrap can defeat freshness or local revocation. |
| Compromised or prompt-injected agent seeks credentials | Capability-only broker, server-verified identity and audit for each attempt | A permitted agent can misuse a permitted capability. Narrow scopes and supervised publishing approval limit impact. |
| UI, API or log leakage | Write-only submission, allowlisted responses, fixed error codes, redacted logs and no reveal action | Input can be observed by a compromised client or live process. |
| Scheduled rotation or KEK compromise | Per-version DEK, transactional re-wrap and separate key retention | Re-wrap cannot undo prior disclosure. Replace upstream credentials after exposure. |
| Individual credential compromise | Replace or revoke its wrap and revoke the old credential upstream | In-flight calls, backups and SQLite/WAL copies may retain old data after local revoke. |
| Root/OS compromise or live-process memory dump | Outside scope | An attacker with live server control can read keys or invoke authorized use. |

## 7. Kirzner migration plan

This inventory reflects `origin/main` at `54c9138`.

| Variables directly read by `src/` | Current use and migration |
| --- | --- |
| `BLUESKY_HANDLE`, `BLUESKY_APP_PASSWORD` | `src/campaign/bluesky.rs` reads the pair. Import it into the encrypted Bluesky `app_password` payload. XRPC access JWTs are obtained on demand and held in memory. |
| `GITHUB_TOKEN` | `src/campaign/github.rs` reads the token. Import it into an encrypted GitHub `api_token` payload when configured. Public release lookup is unauthenticated. |
| `HTTPS_PROXY`, `https_proxy` | `src/campaign/bluesky.rs` configures transport for Bluesky requests and link cards, uppercase first. Keep a credential-free proxy URL as config. If URL userinfo is configured, require an approved encrypted proxy credential path before cutting over that installation. |
| `KIRZNER_DATA_DIR`, `KIRZNER_PORT`, `KIRZNER_ALLOWED_ORIGINS`, `KIRZNER_FRONTEND_DIR` | `src/main.rs` reads these operational settings. |

The README documents the campaign variables. The brief identifies
`~/.config/kirzner/bluesky.env` as a possible operator-side source. No tracked
source or docs on this base mention the path, and Kirzner itself has no env-file
loader. The deployment file and its values were not inspected. Current
supervised publishing uses the operator's browser session. No Vercel token
or project/team env reader exists in Kirzner today.

1. Prepare the key source on the deployed instance, and deploy the additive
   SQLite migration and store-capable binary. Keep current campaign consumers
   running while preparing the new rows. Target the serving instance's exact
   `KIRZNER_DATA_DIR/kirzner.sqlite3`. The old campaign CLI enters before
   opening this database.
2. Run the proposed `kirzner credentials import-env` once in the existing
   campaign environment. Read the Bluesky pair and GitHub token in memory,
   verify the intended provider identity, and write all verified rows and
   audits in one transaction. Reject a partial Bluesky pair. A repeat skips an
   already imported provider/account binding and never overwrites it.
   The command prints only credential IDs, providers, safe health status and
   the variable names eligible for cleanup.
3. Enter the upcoming Vercel monitoring token with its project and applicable
   team ID directly through authorized capture or one-time write-only input.
   Store the three fields together in the encrypted Vercel payload. Never
   stage them in Kirzner env or JSON files. Verify with a read-only request to
   the scoped project.
4. Verify with a fresh process using only the store. For Bluesky, verify login
   and confirm the returned account/DID. The existing `check-bluesky-health`
   checks connectivity only. Check GitHub token identity and any bound repo
   access via read-only calls, which establish identity and read scope. Send
   no test publication. Switch new campaign runs and monitoring
   uses to the store after verification. Keep a working legacy configuration
   until the switch succeeds and legacy jobs drain. Store-backed readers never
   fall back to env on missing, failed or revoked credentials.
5. Remove `BLUESKY_HANDLE`, `BLUESKY_APP_PASSWORD` and `GITHUB_TOKEN` from
   launchers and shell config. Remove the obsolete `bluesky.env` if present and
   dedicated to these credentials, or remove the migrated entries from it.
   Keep only the KEK as any env-held secret, plus the previous KEK during
   rotation. For monitoring, keep Ostrom's live fetchers until two consecutive
   daily parity runs pass, then switch Ostrom to the read-only summary and
   retire its direct collectors and obsolete credential copies.

## 8. Cross-language compatibility checklist

- Go uses `crypto/aes`, `crypto/cipher` GCM and `crypto/rand`. Rust uses
  `aes-gcm` and the OS CSPRNG. Node uses `node:crypto` AES-256-GCM and
  `randomBytes`. Append its detached tag on seal and split it on open.
- Pass AAD as exact UTF-8 bytes. Persist binary values as raw BLOBs. Use
  unpadded base64url for binary values represented as JSON in fixtures only.
  Compare decoded bytes and reject unexpected nonce, tag, DEK or KEK lengths.
- Each implementation reads the same synthetic fixture. The normative fixture
  fields are `schema_version`, `credential_id`, `version`, `provider`, `kind`,
  `kek`, `kek_id`, `dek`, `dek_nonce`, `payload_nonce`, `payload_json`,
  `wrap_aad`, `payload_aad`, `wrapped_dek` and `ciphertext`. The JSON and AAD
  strings are literal UTF-8 inputs. Binary fields use the encoding above.
  Include a second `kek`, `kek_id`, `dek_nonce`, `wrap_aad` and `wrapped_dek`
  in a `rewrap` object. Fixed keys and nonces are for fixtures only.
- In CI, reproduce both GCM results byte for byte, open both versions of the
  wrap to the same DEK, and open the unchanged payload without the old KEK.
  Require authentication failure after changing either tag, a binding field
  or purpose, swapping credential/version rows, or using the new KEK ID in
  place of `payload_kek_id`. Check that rotation rollback leaves the old store
  readable and a stale writer cannot create a wrap with the retired key.
