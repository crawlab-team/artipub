import { useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Facts, PageHeading, Status } from '../components/forms'
import { OwnerUnlock } from '../components/owner-unlock'
import { Button } from '../components/ui/button'
import { credentialsKey, credentialsPath, OwnerApiError, ownerRequestError, useOwnerAuth, type Credential, type OwnerSession } from '../lib/owner-auth'
import { formatUtcTimestamp } from '../lib/utils'

const providers = {
  bluesky: { label: 'Bluesky', kind: 'app_password', fields: [['identifier', 'Identifier'], ['password', 'App password']] },
  github: { label: 'GitHub', kind: 'api_token', fields: [['token', 'Token']] },
  vercel: { label: 'Vercel', kind: 'api_token', fields: [['token', 'Token'], ['project_id', 'Project ID'], ['team_id', 'Team ID (optional)']] },
  wechat_oa: { label: 'WeChat Official Account', kind: 'api_token', fields: [['app_id', 'AppID'], ['app_secret', 'AppSecret']] },
} as const

type Provider = keyof typeof providers

function isProvider(provider: string): provider is Provider {
  return Object.hasOwn(providers, provider)
}

const statusTone = { valid: 'good', expiring: 'warning', failed: 'error', revoked: 'neutral' }
const statusOrder = { failed: 0, expiring: 1, valid: 2, revoked: 3 }
const auditOutcomes = {
  ok: { label: 'Succeeded', tone: 'good' },
  error: { label: 'Failed', tone: 'error' },
  denied: { label: 'Denied', tone: 'warning' },
}

function CredentialFields({ provider, busy, submitLabel, onSubmit }: {
  provider: Provider
  busy: boolean
  submitLabel: string
  onSubmit: (payload: Record<string, string>) => void
}) {
  const [wechatReady, setWechatReady] = useState(false)
  const isWechat = provider === 'wechat_oa'
  const disabledReason = isWechat && (busy ? 'Checking the credential with WeChat…' :
    wechatReady ? '' : 'Enter both AppID and AppSecret to continue.')

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy || (isWechat && !wechatReady)) return
    const form = event.currentTarget
    const data = new FormData(form)
    form.reset()
    if (isWechat) setWechatReady(false)
    const payload: Record<string, string> = {}
    for (const [name] of providers[provider].fields) {
      const value = data.get(name)
      if (typeof value === 'string' && value !== '') payload[name] = value
    }
    onSubmit(payload)
  }

  return <form className="credential-form" method="post" autoComplete="off" onSubmit={submit}
    onChange={isWechat ? event => {
      const data = new FormData(event.currentTarget)
      setWechatReady(['app_id', 'app_secret'].every(name => Boolean(String(data.get(name) ?? '').trim())))
    } : undefined}>
    {providers[provider].fields.map(([name, label]) => <label key={name} className="field">{label}
      <input name={name} type={name === 'app_id' ? 'text' : 'password'}
        placeholder={name === 'app_id' ? 'wx…' : undefined}
        autoComplete={isWechat ? 'off' : 'new-password'} required={name !== 'team_id'} disabled={busy}/>
    </label>)}
    {isWechat && <p className="muted">Kirzner validates AppID and AppSecret with WeChat’s stable_token endpoint and encrypts both at rest.</p>}
    <Button type="submit" disabled={busy || Boolean(disabledReason)}>{submitLabel}</Button>
    {disabledReason && <p className="muted">{disabledReason}</p>}
  </form>
}

function useCredentialAction(session: OwnerSession) {
  const client = useQueryClient()
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState('')
  const [error, setError] = useState('')

  async function run(path: string, success: string, body?: unknown) {
    setBusy(true)
    setMessage('')
    setError('')
    try {
      const credential = await session.request<Credential>(path, { method: 'POST', body })
      if (session.signal.aborted) return false
      client.setQueryData<Credential[]>(credentialsKey, list => [
        credential, ...(list ?? []).filter(item => item.id !== credential.id),
      ])
      setMessage(success)
      return true
    } catch (error) {
      setError(ownerRequestError(error, 'Could not complete the credential operation.'))
      if (error instanceof OwnerApiError && error.status === 409) {
        void client.invalidateQueries({ queryKey: credentialsKey })
      }
      return false
    } finally {
      if (!session.signal.aborted) void client.invalidateQueries({ queryKey: ['owner', 'audit'] })
      setBusy(false)
    }
  }

  return { run, busy, feedback: error ? <p role="alert" className="error">{error}</p> :
    message ? <p role="status">{message}</p> : null }
}

type AuditPage = {
  events: {
    id: string
    action: string
    target_action: string | null
    actor_type: string
    actor_id: string
    outcome: keyof typeof auditOutcomes
    detail_code: string | null
    created_at: string
  }[]
}

function CredentialActivity({ id, session }: { id: string; session: OwnerSession }) {
  const audit = useQuery({
    queryKey: ['owner', 'audit', id],
    queryFn: () => session.request<AuditPage>(`${credentialsPath}/audit?credential_id=${encodeURIComponent(id)}`),
    retry: false,
  })
  return <section className="drawer" aria-label="Credential activity">
    <h4>Recent activity</h4>
    {audit.isPending ? <p role="status">Loading activity…</p> :
      audit.isError ? <p role="alert" className="error">Could not load credential activity.</p> :
      audit.data.events.length === 0 ? <p className="muted">No activity recorded.</p> :
      <ul className="compact-list">{audit.data.events.map(row => {
        const outcome = auditOutcomes[row.outcome]
        return <li key={row.id}>
          <div className="row">
            <strong>{row.action.replaceAll('_', ' ')}{row.target_action && ` · ${row.target_action.replaceAll('_', ' ')}`}</strong>
            <Status tone={outcome.tone}>{outcome.label}</Status>
          </div>
          <div className="row muted">
            <span>{row.actor_type} {row.actor_id}{row.detail_code && ` · ${row.detail_code.replaceAll('_', ' ')}`}</span>
            <time dateTime={row.created_at}>{formatUtcTimestamp(row.created_at)}</time>
          </div>
        </li>
      })}</ul>}
  </section>
}

function CredentialCard({ credential, session }: { credential: Credential; session: OwnerSession }) {
  const { id, provider, kind, status, account_label, current_version } = credential
  const path = `${credentialsPath}/${encodeURIComponent(id)}`
  const [activity, setActivity] = useState(false)
  const [rotationVersion, setRotationVersion] = useState<number | null>(null)
  const [confirm, setConfirm] = useState(false)
  const { run, busy, feedback } = useCredentialAction(session)
  const manualProvider = isProvider(provider) && kind === providers[provider].kind ? provider : null
  const providerLabel = provider === 'x' && account_label === 'X OAuth app' ? 'X OAuth app' :
    manualProvider ? providers[manualProvider].label : provider

  return <article className="card" aria-label={`${providerLabel} · ${account_label}`}>
    <div className="row"><h3>{providerLabel}</h3><Status tone={statusTone[status]}>{status}</Status></div>
    <p><strong>{account_label}</strong></p>
    {credential.last_error_summary && <p className="error">{credential.last_error_summary}</p>}
    <Facts items={[
      ['Active version', current_version ?? 'No active version'],
      ['Last checked', credential.last_checked_at ? <time dateTime={credential.last_checked_at}>{formatUtcTimestamp(credential.last_checked_at)}</time> : '—'],
      ['Last used', credential.last_used_at ? <time dateTime={credential.last_used_at}>{formatUtcTimestamp(credential.last_used_at)}</time> : '—'],
      ['Expires', credential.expires_at ? <time dateTime={credential.expires_at}>{formatUtcTimestamp(credential.expires_at)}</time> : '—'],
    ]}/>
    <div className="inline">
      {current_version !== null && <>
        <Button type="button" variant="outline" disabled={busy} onClick={() => void run(`${path}/verify`, 'Credential check completed.')}>Test</Button>
        {manualProvider && <Button type="button" variant="outline" disabled={busy} aria-expanded={rotationVersion !== null}
          onClick={() => { setConfirm(false); setRotationVersion(rotationVersion === null ? current_version : null) }}>Rotate</Button>}
        <Button type="button" variant="outline" disabled={busy} aria-expanded={confirm}
          onClick={() => { setRotationVersion(null); setConfirm(!confirm) }}>Revoke</Button>
      </>}
      <Button type="button" variant="outline" aria-expanded={activity} onClick={() => setActivity(!activity)}>Activity</Button>
    </div>
    {feedback}
    {rotationVersion !== null && current_version !== null && manualProvider &&
      <section className="drawer" aria-label="Rotate credential">
        <h4>Replace {providerLabel} credential</h4>
        <CredentialFields provider={manualProvider} busy={busy} submitLabel="Save replacement" onSubmit={async payload => {
          if (await run(`${path}/rotate`, 'Credential rotated.', { expected_version: rotationVersion, payload })) setRotationVersion(null)
        }}/>
      </section>}
    {confirm && current_version !== null && <section className="drawer" aria-label="Confirm revocation">
      <p>Revoke this credential in Kirzner? The provider token must be revoked separately at the provider.</p>
      <div className="inline">
        <Button type="button" disabled={busy} onClick={async () => {
          if (await run(`${path}/revoke`, 'Credential revoked.')) setConfirm(false)
        }}>Confirm revocation</Button>
        <Button type="button" variant="outline" disabled={busy} onClick={() => setConfirm(false)}>Cancel</Button>
      </div>
    </section>}
    {activity && <CredentialActivity id={id} session={session}/>}
  </article>
}

function ConnectCredential({ session }: { session: OwnerSession }) {
  const [provider, setProvider] = useState<Provider>('bluesky')
  const [manual, setManual] = useState(false)
  const { run, busy, feedback } = useCredentialAction(session)
  return <section className="card" aria-labelledby="connect-heading">
    <h2 id="connect-heading">Connect a provider</h2>
    <p>Enter credentials for Bluesky, GitHub, Vercel, or WeChat Official Account. Connect X with OAuth below.</p>
    <details onToggle={event => setManual(event.currentTarget.open)}>
      <summary>Manual token fallback</summary>
      {manual && <div className="drawer">
        <label className="field">Provider
          <select value={provider} disabled={busy} onChange={event => {
            if (isProvider(event.target.value)) setProvider(event.target.value)
          }}>
            {Object.entries(providers).map(([value, info]) => <option key={value} value={value}>{info.label}</option>)}
          </select>
        </label>
        <CredentialFields key={provider} provider={provider} busy={busy} submitLabel="Connect credential" onSubmit={payload => {
          void run(credentialsPath, 'Credential connected.', { provider, kind: providers[provider].kind, payload })
        }}/>
      </div>}
    </details>
    {feedback}
  </section>
}

function ConnectX({ session, credentials }: { session: OwnerSession; credentials: Credential[] }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const connected = credentials.some(credential => credential.provider === 'x' &&
    credential.account_label !== 'X OAuth app' && credential.status !== 'revoked')

  async function connect() {
    setBusy(true)
    setError('')
    try {
      const response = await session.request<{ authorize_url: string; expires_at: string }>(
        '/api/credentials/oauth/x/start', { method: 'POST', credentials: 'same-origin' },
      )
      if (session.signal.aborted) return
      const url = new URL(response.authorize_url)
      if (!(
        url.protocol === 'https:' &&
        (url.hostname === 'x.com' || url.hostname === 'twitter.com') &&
        url.port === '' && url.username === '' && url.password === ''
      )) throw new Error('Invalid authorization URL')
      window.location.assign(url.href)
    } catch {
      if (!session.signal.aborted) setError('Could not start X sign-in. Check that the X OAuth app is connected, then try again.')
    } finally {
      if (!session.signal.aborted) setBusy(false)
    }
  }

  return <section className="card" aria-labelledby="connect-x-heading">
    <h2 id="connect-x-heading">X account</h2>
    <p>Connect an X account to publish and monitor activity.</p>
    <Button type="button" disabled={busy} onClick={() => void connect()}>{connected ? 'Reconnect X' : 'Connect X'}</Button>
    <p className="muted">X will show a short confirmation; then return to Credentials.</p>
    {error && <p role="alert" className="error">{error}</p>}
  </section>
}

function UnlockedCredentials({ session }: { session: OwnerSession }) {
  const { data, isError, isPending } = useQuery({
    queryKey: credentialsKey,
    queryFn: () => session.request<Credential[]>(credentialsPath),
    retry: false,
  })
  const credentials = [...(data ?? [])].sort((a, b) => statusOrder[a.status] - statusOrder[b.status])
  return <>
    {data && <section className="card" aria-labelledby="encryption-heading">
      <h2 id="encryption-heading">Encrypted credential store</h2>
      <p className="muted">Provider credentials are encrypted at rest with AES-256-GCM.</p>
    </section>}
    <section aria-labelledby="credentials-heading">
      <div className="row credential-section-heading">
        <h2 id="credentials-heading">Connection status</h2>
      </div>
      {isError && <p role="alert" className="error">Could not load credentials.</p>}
      {isPending ? <p role="status">Loading credentials…</p> : data && (credentials.length === 0 ?
        <p className="muted">No credentials connected.</p> :
        <div className="card-grid">{credentials.map(credential => <CredentialCard key={credential.id} credential={credential} session={session}/>)}</div>)}
    </section>
    <ConnectCredential session={session}/>
    <ConnectX session={session} credentials={credentials}/>
  </>
}

export function CredentialsPage() {
  const { session } = useOwnerAuth()
  return <>
    <PageHeading title="Credentials">Manage provider access for publishing and monitoring.</PageHeading>
    {session ? <UnlockedCredentials session={session}/> : <OwnerUnlock/>}
  </>
}
