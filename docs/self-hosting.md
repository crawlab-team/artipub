# Self-hosting Kirzner

Kirzner is a single-user, local-first workspace. By default it binds to
`127.0.0.1`, and its local HTTP boundary is not an authentication system.
**Never expose Kirzner directly to the public internet without adding
authentication.** Keep it on loopback, or place it on a private tailnet or
behind an authenticated reverse proxy.

## Install and configure

Build the frontend with `npm --prefix frontend ci` and
`npm --prefix frontend run build`, then run `cargo run --locked`. Rust 1.95.0
and Node 22.12+ are required. The server prints its local URL on startup.

| Variable | Purpose | Default |
| --- | --- | --- |
| `KIRZNER_DATA_DIR` | SQLite database and application data | `$XDG_DATA_HOME/kirzner`, then `~/.local/share/kirzner`, then `data` |
| `KIRZNER_PORT` | Local HTTP port | `4317` |
| `KIRZNER_FRONTEND_DIR` | Built frontend directory | `frontend/dist` |
| `KIRZNER_ALLOWED_ORIGINS` | Comma-separated additional browser origins | Empty |
| `KIRZNER_PUBLIC_BASE_URL` | Public HTTPS origin used to derive OAuth callback URLs | Unset |
| `KIRZNER_X_REDIRECT_URI` | Explicit X OAuth callback URL | Unset |
| `KIRZNER_LINKEDIN_REDIRECT_URI` | Explicit LinkedIn OAuth callback URL | Unset |
| `KIRZNER_BROWSER_PREFILL_SCRIPT` | Path to the browser pre-fill script | Detected from the checkout or install layout |
| `KIRZNER_PLAYWRIGHT_CORE_PATH` | Path to the installed `playwright-core` package | Detected from the checkout or install layout |
| `KIRZNER_WECHAT_PROXY_URL` | Optional proxy for WeChat API requests | Unset |
| `KIRZNER_MASTER_KEY` | Key used to encrypt stored credentials | Unset |
| `KIRZNER_MASTER_KEY_PREVIOUS` | Previous key during credential key rotation | Unset |

Store secrets in a protected environment file. This example path is specific
to a systemd user service; choose a suitable location for other setups.

```sh
mkdir -p ~/.config/kirzner
install -m 600 /dev/null ~/.config/kirzner/master-key.env
openssl rand -hex 32
```

Put the generated value in that file as `KIRZNER_MASTER_KEY=...` and load it
through the service's `EnvironmentFile=` directive.

Manual handoffs work right away. Bluesky publishing works after you connect a
Bluesky app password in **Credentials**, or supply `BLUESKY_HANDLE` and
`BLUESKY_APP_PASSWORD` to `kirzner campaign`. GitHub Releases use a GitHub
token through `kirzner campaign`. X and WeChat OA are optional and can be
connected later in **Credentials**.

## First workspace setup

Open `/settings` in the local UI to set a brand name, HTTPS site URL, publishing
channels, voice notes, and schedule notes. The same settings can be edited from
the CLI:

```sh
kirzner workspace settings show
kirzner workspace settings set --brand-name "Example Studio" \
  --site-url https://example.com --enabled-channels bluesky
```

## Agents

Issue an agent token with `kirzner credentials issue-token --scope agent
--actor <actor_id>`. The CLI prints a `kz_agent_` bearer token; keep it secret
and send it in the `Authorization: Bearer <token>` header. Agents can create a
workspace with `POST /api/workspace`, create articles with `POST /api/articles`,
and prepare publishing packages with `POST /api/articles/{id}/package`. The
`kirzner publish package` command creates a package from an approved experiment
for owner review. Drafts, packages, and items waiting for approval appear in
the publishing queue.

## Backup and restore

Use `scripts/backup.py` to make a consistent backup of the SQLite data. The
master key must be backed up separately and restored with the same value;
without it, encrypted credentials cannot be decrypted. Restore the data and
key before starting the service.

## Deploy and rollback

For operator deployments, use `scripts/deploy-verify.sh` and the systemd user
service `kirzner.service`. This unit is provided by the operator; it is not
shipped in the repository. Keep the previous release available until the
verification script succeeds. If verification fails, restore the previous
release and restart the service with its existing data directory and master
key.
