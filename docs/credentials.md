# Shared encrypted credential store

**Status** — Security-reviewed (cross-provider `claude-sonnet-5-5`
PASS_WITH_EDITS applied) and approved for v1 implementation in Kirzner.
Contract and envelope schema version 1.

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
Each DEK may seal a payload at most once. AES-256-GCM encrypts the payload
with that DEK and wraps the DEK with the active
32-byte master key (KEK). Each operation uses an independent 12-byte random
nonce from the OS CSPRNG and a 16-byte tag. Store each GCM result as ciphertext
followed by tag. Authenticate before returning any plaintext to the caller.
Generate a fresh CSPRNG nonce inside every seal attempt, including retries.
Generate a fresh DEK if retrying the payload seal. Persist a nonce only after
its seal succeeds and never log it. Rotate each KEK before 2²⁸ wrapping
encryptions or its first annual anniversary, whichever comes first. Rotate
before serving again after any VM snapshot or DB backup rollback (§3a).

AAD is the following exact UTF-8 string, with literal ASCII pipes and no final
newline. Angle brackets denote substitutions and are omitted from the bytes.

```text
credentials|1|<product>|<credential_id>|<version>|<kek_id>|<purpose>|<provider>|<kind>
```

Product matches `^[a-z][a-z0-9_]{0,31}$` (for example, `kirzner` or
`crawlab`). At startup, validate that the stored product matches the configured
product. Use the configured product to build AAD and reject malformed or
non-canonical inputs before opening an envelope.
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
Reject any `cipher_alg` other than `aes-256-gcm` before opening.

### SQLite schema

Enable `PRAGMA foreign_keys = ON` and `PRAGMA recursive_triggers = ON` on
every connection. The `1` in the AAD is
the schema version of these tables. A new envelope format requires a new
explicit decoder. For Postgres/MySQL use `BYTEA`/`BLOB` for bytes and bounded
ASCII identifier columns with exact comparison. On Postgres, add the deferred
pointer FK after table creation. On MySQL, keep the FK to `credentials` and
enforce the reverse pointer under the §3 lock. Before commit, verify that
each changed live credential points to its sole usable wrap and that each
changed revoked credential has neither a current pointer nor a usable wrap.
Store UTC timestamps as RFC 3339 strings with millisecond precision and a `Z`
suffix.

```sql
CREATE TABLE credentials (
    id TEXT NOT NULL PRIMARY KEY,
    provider TEXT NOT NULL,
    account_label TEXT NOT NULL CHECK (
        length(account_label) BETWEEN 1 AND CASE WHEN provider = 'linkedin' THEN 142 ELSE 128 END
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
```

Only the current version of a non-revoked credential has a usable wrap.
Create, replace and revoke update that invariant and their audit event in one
transaction. Replacement increments the version, creates a fresh DEK and
retires the old wrap by clearing `kek_id`, `dek_nonce` and `wrapped_dek` and
setting `rotated_at`. Revocation retires the current wrap the same way, clears
the current pointer and keeps the metadata and audit trail. A revoked ID is
terminal. `credential_id` in audit is null for store-wide events or denials
where no credential was resolved. The server generates UUIDv4 audit IDs.
The audit log is append-only. On Postgres/MySQL, revoke `UPDATE` and `DELETE`
from runtime roles and grant no privilege that permits truncation or schema
changes. `operation_id` is the only cross-row reference within the audit log.

`actor_id` matches `^[a-z0-9][a-z0-9._:/-]{0,127}$`. `target_action` and
`detail_code` are nullable server-owned allowlists of ASCII codes, each 1–64
characters using lowercase letters, digits, dots and underscores. Never use
raw secrets, bearer tokens, bearer-token prefixes or token hashes as actor IDs
or detail codes. The server derives `account_label`, a single-line display
label of 1–128 characters, from verified non-secret provider identity. It
uses the normalized Bluesky handle, the GitHub login, the verified Vercel
project name and `project_id` in the form `project_name (project_id)`. LinkedIn
member labels use `urn:li:person:<sub>` and can be up to 142 characters. X member
labels use `x:<numeric_user_id>`, verified through X. Every product rejects caller-supplied labels and stores only the derived value.
Error summaries come from a fixed server mapping of codes to safe messages.

### Encrypted payload

Serialize compact UTF-8 JSON using RFC 8785 (JCS). Each object below is the
payload itself, with display metadata omitted. Strings are nonempty.
Omit absent optional fields, reject unknown fields for the chosen provider and
kind, and preserve secret bytes represented by the JSON strings without
trimming or normalization. The examples are synthetic.

| Kind or adapter | Fields |
| --- | --- |
| `oauth_token` | `{"access_token":"example","refresh_token":"example"}` with an optional `refresh_token`. |
| LinkedIn app (`oauth_token`) | `client_id`, `client_secret`, `redirect_uri`. The app row uses the fixed label `LinkedIn OAuth app`. |
| LinkedIn member (`oauth_token`) | `access_token`, `expires_at` (UTC RFC 3339), `person_urn` (`urn:li:person:<sub>`), optional `refresh_token`. |
| X OAuth app | `{"client_id":"example","client_secret":"example"}` |
| X member OAuth token | `{"access_token":"example","expires_at":"2026-12-01T08:00:00.000Z","refresh_token":"example","user_id":"12345","username":"example"}` |
| `app_password` | `{"identifier":"example","password":"example"}` with a normalized handle as `identifier` for Bluesky. |
| `api_token` | `{"token":"example"}` is the base form and the GitHub form. |
| Vercel `api_token` | `{"project_id":"example","team_id":"example","token":"example"}` with `team_id` required for team projects and omitted for personal projects. |
| WeChat Official Account `api_token` | `app_id` and `app_secret`. Kirzner trims the AppID and preserves the AppSecret as entered. |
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

Kirzner v1 uses `KIRZNER_MASTER_KEY` in a mode-`0600` systemd environment
file, with `KIRZNER_MASTER_KEY_PREVIOUS` during rotation.

One KEK is active for new writes. The selected source may supply the previous
key for rotation (`<PRODUCT>_MASTER_KEY_PREVIOUS` for env) or a map of
`{kek_id: key}` entries. Validate that each map ID matches its key. Initialize
`credential_key_state` at store setup. Never reuse a KEK across databases.

Every mutation that reads `active_kek_id` or creates or retires a wrap,
including `create`, `replace`, `revoke`, `use_started` and `kek_rotate`,
must use `BEGIN IMMEDIATE` on SQLite or lock the singleton key-state row
with `SELECT ... FOR UPDATE` on Postgres/MySQL before reading the active ID.
Hold the lock through commit. A process missing a required KEK fails closed.

Record each KEK's creation time and reserve its wrap budget in
`credential_kek_usage`. Atomically charge one slot per planned seal in a
committed transaction before encrypting so failed seals and rolled-back
writes still count across instances. Never refund unused slots. Stop sealing
under a key at its age or budget limit. Under the mutation lock, confirm that
the sealing key and available reservation match the operation before sealing.
For re-wrap, reserve a batch for the live wraps and check its size under the
rotation lock. If the live count exceeds the batch, reserve again before
sealing. Each retry consumes a fresh reservation for the seals it attempts.

1. Stage the new key. Before Step 2, confirm from non-secret KEK IDs that all
   running server and CLI instances loaded both keys. Include subsequent
   launches during rotation. An instance that missed the new KEK will refuse
   reads of re-wrapped rows until it loads the key. Take a recoverable
   pre-rotation backup and retain its KEKs separately under §3a.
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
   live env/keyring configuration. Keep the separate recovery copy while a
   retained backup requires it, or replace that backup before retiring the key.
   `payload_kek_id` values can still name the retired key.

Never put plaintext, keys or capture input into logs, traces, crash dumps,
generic serializers or `Debug` output. Keep plaintext scoped to provider use
and zeroize mutable key and plaintext buffers where supported. Managed strings
and runtime copies can remain until collected. A compromised KEK paired with a
prior DB copy requires upstream credential replacement as well as KEK rotation.

## 3a. Master-key backup, restore, and loss

Losing the active KEK and all its backups permanently loses every credential
wrapped under it. Recovery requires re-entering or re-authorizing each
credential with its upstream provider.

- Back up KEKs separately from DB backups, on different media, with at least
  two independent copies (for example, an encrypted password manager and an
  offline backup). Keeping the mode-`0600` systemd environment file
  and SQLite backups on the same host defeats separation against host theft.
  An off-host or offline KEK backup is mandatory.
- Record the backup's UTC timestamp and all required `kek_id` values as
  non-secret DB backup metadata. Keep each retired KEK for as long as any
  retained backup requires it, with a 30-day minimum matching
  the DB backup retention floor. Longer DB retention extends key retention.
- Periodically drill a restore in an isolated environment. Open at least one
  live envelope from the restored snapshot using only the backed-up copy
  of its KEK. For a backup that requires multiple KEKs, verify each one.
- Keep a restored instance offline. A VM snapshot restore or DB rollback
  invalidates nonce-use accounting, so rotate to a freshly generated KEK
  before bringing it online. Use restored keys for decryption only. An older
  DB can resurrect old wraps and erase later revocations. Reapply affected
  revocations and rotate those credentials upstream before going online.
  If the affected records cannot be determined, treat all potentially
  resurrected credentials as affected.

## 4. HTTP API and server-side agent broker

**A saved secret is never returned by any API endpoint, UI response, error
message or log.** Omit payloads, ciphertext, keys and nonces from responses.
Set `Cache-Control: no-store` on credential and capture responses. Omit
submission and callback bodies, callback query strings and authorization
headers from logs and traces. Require TLS across hosts and authorize every
operation for its workspace.

- `/api/credentials` and all its subpaths require an authenticated owner
  session or a dedicated owner admin bearer token. Session-based mutations
  require a same-origin request and a CSRF token. Valid agent and monitoring
  bearer tokens receive `403` on these routes. Capture requires the owner
  browser session, including when the owner also has an admin token.
- Agents use separate agent bearer tokens bound to a server-verified
  `actor_id` and an explicit allowlist of broker capabilities.
- Ostrom uses a separate read-only monitoring bearer token for
  `GET /api/monitoring/summary`, including over the tailnet. Its scope permits
  only reading the summary.

Each bearer token has a non-secret `<prod>_<scope>_` prefix and an unpadded
base64url suffix containing at least 32 CSPRNG bytes (256 bits). Kirzner uses
`kz_owner_`, `kz_agent_` and `kz_mon_`. On the server, store only the raw
32-byte SHA-256 digest of the full token, its scope and its `actor_id`.
Compare digests in constant time and authorize from the stored scope.
Plain SHA-256 is sufficient at this entropy. Inbound access records are
separate from the encrypted outbound credential store.

| Endpoint | Authorized behavior |
| --- | --- |
| `GET /api/credentials` | Owner lists ID, provider, account label, kind, current version, status, timestamps and safe error fields. |
| `POST /api/credentials` | Owner submits a write-only manual payload. Verify upstream, derive the account label from the verified provider identity and return metadata only. Capture completion invokes the same server-side create operation. |
| `POST /api/credentials/{id}/rotate` | Owner submits a write-only replacement with the expected version. Verify, then replace the credential and refresh its derived account label atomically. A stale version yields `409`. Return metadata only. Capture completion invokes the same rotate operation. |
| `POST /api/credentials/{id}/revoke` | Owner confirms revocation. Retire the wrap atomically and return revoked metadata. Repeated calls return that state. |
| `POST /api/credentials/{id}/verify` | Owner asks for a lightweight authenticated provider check without a publishing write. Return updated metadata. Discard results for an obsolete or revoked version. |
| `POST /api/credentials/capture/start` | Owner starts capture for a provider and create/rotate intent, with ID and expected version for rotation. Return a capture ID and safe next step. |
| `GET /api/credentials/capture/callback`, `POST /api/credentials/capture/complete` | Complete OAuth or an approved supervised capture and store it directly in the intended operation. Return a safe redirect or metadata only. |
| `GET /api/credentials/audit` | Owner reads cursor-paginated events, optionally filtered by `credential_id`, `actor_id` or `action`. Order by `created_at DESC, id DESC`. |

`account_label` is response metadata. Create, rotate, capture and import
derive it server-side from the verified non-secret provider identity in §2.
Create and rotate requests that supply `account_label` receive `400`.

Bind capture to the exact authenticated owner session that started it.
These shared capture route rules apply subject to §5, which defines when confidential OAuth requires PKCE S256 and how providers such as LinkedIn bind the callback to the initiating browser.
Expire captures after 10 minutes and consume each once. For OAuth, generate
an unguessable `state` from 32 CSPRNG bytes, keep the PKCE `code_verifier`
server-side and send only its S256 challenge to the authorization endpoint.
Reject callbacks unless the state and active owner session both match the
stored capture. Require same-origin `POST` with a valid CSRF token and that
same session on `capture/complete` for approved supervised connectors.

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

## 5. Agent-first Credentials page

Show connection status and issues first. Each row or card shows the provider,
the server-derived account label, the `valid`/`expiring`/`failed`/`revoked`
badge, and last use and expiry when known. A drawer shows recent audited
activity. Use at least 15 px text,
one column at 390 px and at most two cards per row at 1280 px.

Add and Rotate offer OAuth or supervised browser sign-in where the platform
and product permit capture. Display the verified Bluesky handle, GitHub login
or Vercel project name and ID returned by the server. The forms have no
account-label input. Keep manual paste collapsed as a secondary option
for app passwords and API tokens such as Bluesky and Vercel. Clear sensitive
input when submission starts, including on errors. Never persist it in
browser storage or offer a reveal action. Expose one-click Rotate and Test
actions and a Revoke action with confirmation. The Credentials page supports
Bluesky (`app_password`), GitHub, Vercel, and WeChat Official Account (`api_token`).
Chinese-platform publishing adapters retain their visible-browser boundary
until browser capture is approved separately for each adapter.

- PKCE S256 is required wherever the provider's confidential OAuth flow supports it (such as X OAuth 2.0).
- For providers whose standard confidential flow does not support PKCE (such as LinkedIn `/oauth/v2/authorization`), require confidential server-side `client_secret` exchange + 32-byte single-use `state` (10-minute TTL) + same-session `HttpOnly` cookie binding (`SameSite=Lax`, `Secure` on HTTPS).

### WeChat Official Account API access

Unlock `/credentials` with an owner token. Open **Manual token fallback**,
choose **WeChat Official Account**, and enter the AppID and AppSecret from the
Official Account settings. Kirzner saves each connection as an encrypted
`api_token` credential with a label derived from the AppID. An imported WeChat
`browser_session` is a separate credential for supervised browser pre-fill.

Connect, Rotate, and Test send the AppID and AppSecret to WeChat's
`POST https://api.weixin.qq.com/cgi-bin/stable_token` with `force_refresh: false`.
Kirzner discards the returned access token after checking it.
For error `40164`, check that the server's public egress IP is in the app's
IP allowlist (IP白名单). With an egress proxy, allowlist the proxy's public
egress IP. Errors `40013` and `40125` identify AppID and AppSecret issues,
respectively.

Set `KIRZNER_WECHAT_PROXY_URL` on the Kirzner server to route validation through
a dedicated forward proxy with a stable public egress IP, for example
`http://proxy.internal:3129`. If unset or blank, validation connects directly.
It ignores system proxy variables such as `HTTPS_PROXY`.

### LinkedIn personal profile

Self-hosted Kirzner binds to IPv4 loopback (`127.0.0.1`) by default and is a
single-user application. Keep it on loopback or a private network; do not expose
it publicly without adding authentication. OAuth is disabled until its callback
origin is configured with `KIRZNER_PUBLIC_BASE_URL`, or an explicit provider
callback is set with `KIRZNER_LINKEDIN_REDIRECT_URI` or
`KIRZNER_X_REDIRECT_URI`. A provider-specific callback override takes
precedence over the shared base URL.

Enable **Share on LinkedIn** and **Sign In with LinkedIn using OpenID Connect**
for the LinkedIn app. Register this exact redirect URI with LinkedIn and
include its origin in the serving instance's `KIRZNER_ALLOWED_ORIGINS`.

```text
https://<configured-origin>/api/credentials/oauth/linkedin/callback
```

Pass a JSON object containing `client_id`, `client_secret`, and `redirect_uri`
to `kirzner credentials import-linkedin-app` on piped stdin, or use
`--file <secret-file>` with a transient secret-delivery file. Use the
serving instance's `KIRZNER_DATA_DIR` and configured credential master key.
Reimporting rotates the app credentials and invalidates pending grants.

Send an owner bearer-authenticated POST from the browser to
`/api/credentials/oauth/linkedin/start` on the redirect origin. Open the returned
`authorize_url` in the same browser within ten minutes and consent on LinkedIn.
The callback checks the browser cookie, consumes the state, verifies the member
subject through LinkedIn UserInfo, and returns
`{"status":"connected"}`. Find the member credential ID with
`kirzner credentials list`. Reconnecting the same verified member replaces
its encrypted credential version. Reconnect after expiry to obtain a fresh
token.

An operator can prepare a post JSON document with `text` and an optional
`images` array. Each image has a `path` relative to the document and
non-empty `alt` text of up to 4,086 characters. Kirzner accepts up to 3,000
post characters and up to nine PNG, JPEG or GIF images of 5 MiB each.

```sh
kirzner publish linkedin --credential <member-id> --post post.json
kirzner publish linkedin --credential <member-id> --post post.json \
  --approval-hash <reviewed-sha256>
```

The first command prints the hash for review. The second checks the member
credential ID, text, image order, image bytes, alt text, and public visibility
against that hash before making any LinkedIn request. Save the JSON receipt
with its LinkedIn post URN and approval hash. If publication is reported as
unknown, check LinkedIn for the post before trying again. The CLI defaults
to `Linkedin-Version: 202611` and accepts `--api-version <YYYYMM>` for
publishing against another supported version.

### X Pay-Per-Use

Register the configured redirect URI with the X confidential OAuth app and
include its origin in the serving instance's `KIRZNER_ALLOWED_ORIGINS`.

```text
https://<configured-origin>/api/credentials/oauth/x/callback
```

Pipe JSON with `client_id` and `client_secret` to
`kirzner credentials import-x-app`, or pass a transient secret-delivery file
with `--file <secret-file>`. Use the serving instance's `KIRZNER_DATA_DIR`
and credential master key. Reimporting replaces the encrypted app version and
invalidates pending authorizations.

From the browser on the redirect origin, send an owner bearer-authenticated
POST to `/api/credentials/oauth/x/start`. Open its `authorize_url` in the
same browser within ten minutes. The callback verifies the browser cookie
before consuming authorization state, uses PKCE S256, and verifies the X user
ID before saving an encrypted member credential. The response is
`{"status":"connected"}`. Get the `x:<id>` member credential ID with
`kirzner credentials list`. Kirzner refreshes the member token through
encrypted version replacement when it expires or has five minutes or less
remaining.

Prepare a JSON document with ordered `posts` and an optional
`reply_to_tweet_id` for the first post. Each post has `text` and optional
`images`, each with a `path` relative to the document and a non-empty
`alt` of up to 1,000 characters. A post may attach up to four PNG, JPEG,
or WebP images of up to 5 MiB each. The CLI uses conservative X text weighting
for its 280-character check, without credit for shortened URLs or
multi-code-point emoji.

```sh
kirzner publish x --credential <member-id> --post publication.json
kirzner publish x --credential <member-id> --post publication.json \
  --approval-hash <reviewed-sha256>
```

The first command prints the approval hash. The second checks the credential,
text, ordered image bytes and alt text, and initial reply parent before making
any X request. The command returns confirmed post IDs and the approval hash.
Each subsequent post replies to the previous confirmed ID. Check X after an
unknown result before trying again. If a thread stops after publishing some
posts, use the last confirmed post as the parent for a separately reviewed
document containing the remaining posts. X's self-serve reply rules can limit
which parents the API accepts.

To publish the X item staged under a campaign and post slug, run:

```sh
kirzner publish x --campaign <slug> --post <post-slug>
kirzner publish x --campaign <slug> --post <post-slug> \
  --approval-hash <reviewed-sha256>
```

Kirzner selects the only active X member credential. Pass `--credential <id>`
to choose an account when there are several. The staged copy becomes one X
post with its images in manifest order. Each image needs alt text. Supply
`--reply-to <tweet-id>` on both commands to publish as a reply. Drafts and
holds require `--allow-draft` and `--allow-held`, respectively, on both
commands.

A confirmed publish records the URL and time on the campaign item and includes
`published_url` in the receipt. A posted item cannot be published again. If X
confirms the post and campaign recording fails, use the URL printed in the
error. Set `status` to `"posted"`, `posted_url` to the confirmed URL, and
`posted_at` to the publication time in RFC 3339 format in the manifest. Run
`kirzner campaign-track import --upsert <manifest.json>`. For an approved or
failed item, you can also send
`POST /api/campaigns/<id>/posts/<post-id>/channels/x/mark-posted` with
`{"posted_url": "<url>"}`. Rerunning the publish command could create a duplicate.

The existing `kirzner monitoring collect` command includes X when an active
member credential is configured. Use `--platform x` to collect only X.
It fetches account counters and public metrics for confirmed post IDs saved by
this publisher. These are Pay-Per-Use reads. Reply and post bodies are not
persisted. Read the snapshots through `/api/monitoring/summary`.

### Publish a staged Bluesky post

```sh
kirzner publish bluesky --campaign <slug> --post <post-slug>
kirzner publish bluesky --campaign <slug> --post <post-slug> \
  --approval-hash <reviewed-sha256>
```

The first command reads the staged copy, images, and credential metadata
offline and prints the hash. Kirzner selects the sole active Bluesky app
password. Pass `--credential <id>` on both commands to choose an account.
Use `--allow-draft` and `--allow-held` on both commands to override a draft
or hold, respectively. Copy allows 300 graphemes and 3,000 UTF-8 bytes.
Attach up to four PNG, JPEG, or WebP images with alt text, each at most
976,560 bytes.

Kirzner checks the same Bluesky record key on each run for that campaign item
and account. It records the URL and confirmation time only after public AppView
read-back and prints a JSON receipt. If the command reports a pending,
unverified, conflicting, or unknown result, check the reported record before
changing the staged copy or switching accounts.

If the error reports a confirmed public URL and campaign recording failed,
reconcile with that URL. Set `status` to `"posted"`, `posted_url` to the
confirmed URL, and `posted_at` to the publication time in RFC 3339 format in
the manifest. Run `kirzner campaign-track import --upsert <manifest.json>`.
For an approved or failed item, you can also send
`POST /api/campaigns/<id>/posts/<post-id>/channels/bluesky/mark-posted`
with `{"posted_url":"<url>"}`.

For a reply to a post outside a tracked campaign, first review a hash with:

```sh
kirzner publish bluesky --reply-to <parent-at-uri> --reply-cid <parent-cid> \
  [--root-uri <root-at-uri> --root-cid <root-cid>] --text <text> \
  [--credential <id>]
```

Then repeat the command with `--approval-hash <sha256>`. When replying to a
reply, `--root-uri` and `--root-cid` are required. For a top-level post, they
default to the parent. Use `--credential <id>` to select a stored credential
when multiple credentials are available. The command verifies the public
parent and root references and uses a deterministic record key so a retry
checks the same post before writing.

## 6. Threat model

| Threat | Mitigation | Residual risk or non-goal |
| --- | --- | --- |
| Database or backup stolen without the master key | AES-GCM envelopes and a separately held KEK | Display metadata and activity remain visible. |
| Database attacker swaps ciphertext, edits binding fields, or downgrades an envelope | GCM authenticates schema version, product, credential ID, version, KEK ID, purpose, provider and kind. Reject unknown formats. | A consistent old snapshot or restored historical wrap can defeat freshness or local revocation. |
| Compromised or prompt-injected agent seeks credentials | Capability-only broker, server-verified identity and audit for each attempt | A permitted agent can misuse a permitted capability. Narrow scopes and supervised publishing approval limit impact. |
| UI, API or log leakage | Write-only submission, allowlisted responses, fixed error codes, redacted logs and no reveal action | Input can be observed by a compromised client or live process. |
| A secret pasted into account display metadata | Derive labels only from verified non-secret provider identity and reject caller-supplied labels | Verified provider display identities are visible in metadata. |
| Scheduled rotation or KEK compromise | Per-version DEK, transactional re-wrap and separate key retention | Re-wrap cannot undo prior disclosure. Replace upstream credentials after exposure. |
| Individual credential compromise | Replace or revoke its wrap and revoke the old credential upstream | In-flight calls, backups and SQLite/WAL copies may retain old data after local revoke. |
| Root/OS compromise or live-process memory dump | Outside scope | An attacker with live server control can read keys or invoke authorized use. |

## Issue an owner token

Run this command on the host running the Kirzner service. The token is stored
with that service's credential database, so use the same data directory as the
service:

```sh
kirzner credentials issue-token --scope owner --actor owner
```

By default, Kirzner uses `$XDG_DATA_HOME/kirzner` when `XDG_DATA_HOME` is set,
or `~/.local/share/kirzner` when `HOME` is set. `KIRZNER_DATA_DIR` overrides
the directory. If neither home variable is set, it falls back to `data`. The
command writes the resolved directory to stderr and the token to stdout, so
capture stdout when passing the token to the owner unlock form.

## 7. Kirzner migration plan

This inventory reflects the current `origin/main` implementation.

| Variables directly read by `src/` | Current use and migration |
| --- | --- |
| `BLUESKY_HANDLE`, `BLUESKY_APP_PASSWORD` | `src/campaign/bluesky.rs` reads the pair. Import it into the encrypted Bluesky `app_password` payload. XRPC access JWTs are obtained on demand and held in memory. |
| `GITHUB_TOKEN` | `src/campaign/github.rs` reads the token. Import it into an encrypted GitHub `api_token` payload when configured. Public release lookup is unauthenticated. |
| `HTTPS_PROXY`, `https_proxy` | `src/campaign/bluesky.rs` configures transport for Bluesky requests and link cards, uppercase first. Keep a credential-free proxy URL as config. If URL userinfo is configured, require an approved encrypted proxy credential path before cutting over that installation. |
| `KIRZNER_WECHAT_PROXY_URL` | Optional forward proxy URL for WeChat Official Account API validation. Use a credential-free URL. |
| `KIRZNER_DATA_DIR`, `XDG_DATA_HOME`, `HOME`, `KIRZNER_PORT`, `KIRZNER_ALLOWED_ORIGINS`, `KIRZNER_FRONTEND_DIR` | `src/main.rs` reads these operational settings. |

`kirzner credentials import-env` is implemented and tested for migrating
environment-backed Bluesky and GitHub credentials into the encrypted store.
Live environment retirement is tracked operationally after store-backed
verification. Current supervised publishing uses the operator's browser
session. No Vercel token or project/team env reader exists in Kirzner today.

1. `kirzner credentials import-env` is implemented and tested for importing
   environment-backed Bluesky and GitHub credentials. It verifies provider
   identity, writes verified rows and audits transactionally, rejects a
   partial Bluesky pair, skips an already imported provider/account binding,
   and prints only credential IDs, providers, safe health status and variable
   names eligible for cleanup.
2. Verify with a fresh process using only the store. For Bluesky, verify login
   and confirm the returned account/DID. The existing `check-bluesky-health`
   checks connectivity only. Check GitHub token identity and any bound repo
   access via read-only calls, which establish identity and read scope. Send
   no test publication. Store-backed readers never fall back to env on
   missing, failed or revoked credentials. Track live environment retirement
   operationally after store-backed verification.
3. Enter the upcoming Vercel monitoring token with its project and applicable
   team ID directly through authorized capture or one-time write-only input.
   Store the three fields together in the encrypted Vercel payload. Never
   stage them in Kirzner env or JSON files. Verify with a read-only request to
   the scoped project.
4. The read-only monitoring consumer cutover is live: `GET
   /api/monitoring/summary` with `Scope::Monitoring` bearer authentication
   passed two consecutive daily parity checks. Keep only the KEK as an env-held
   secret, plus the previous KEK during rotation.

KMS-backed key selection remains future and optional.

## 8. Cross-language compatibility checklist

- Go uses `crypto/aes`, `crypto/cipher` GCM and `crypto/rand`. Rust uses
  `aes-gcm` and the OS CSPRNG. Node uses `node:crypto` AES-256-GCM and
  `randomBytes`. Append its detached tag on seal and split it on open.
- Pass AAD as exact UTF-8 bytes. Persist binary values as raw BLOBs. Use
  unpadded base64url for binary values represented as JSON in fixtures only.
  Compare decoded bytes and reject unexpected nonce, tag, DEK or KEK lengths.
- Each implementation reads the same synthetic fixture. The normative fixture
  fields are `schema_version`, `product`, `credential_id`, `version`, `provider`, `kind`,
  `kek`, `kek_id`, `dek`, `dek_nonce`, `payload_nonce`, `payload_json`,
  `wrap_aad`, `payload_aad`, `wrapped_dek` and `ciphertext`. The JSON and AAD
  strings are literal UTF-8 inputs. Binary fields use the encoding above.
  Include a second `kek`, `kek_id`, `dek_nonce`, `wrap_aad` and `wrapped_dek`
  in a `rewrap` object. Fixed keys and nonces are for fixtures only.
- In CI, reproduce both GCM results byte for byte, open both versions of the
  wrap to the same DEK, and open the unchanged payload without the old KEK.
  Require authentication failure after changing either tag, a binding field
  or purpose, substituting another product, swapping credential/version rows,
  or using the new KEK ID in place of `payload_kek_id`. Reject non-canonical
  inputs including uppercase UUIDs and KEK hex IDs or zero-prefixed versions.
- Check that failed rotation leaves the old store readable, a stale writer
  cannot create a wrap under the retired key, and failed seal attempts still
  count against the KEK budget. On MySQL or another engine without deferred
  FKs, exercise create, replace and revoke and verify under concurrent
  writers that invalid current pointers roll back under the §3 lock.
- Test append-only audit writes and the §3a restore drill. Verify that agent
  and monitoring tokens receive `403` on all credential routes, and that
  capture rejects changed sessions, expired or reused state and missing CSRF
  tokens on completion.
