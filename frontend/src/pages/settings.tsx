import { useEffect, useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Button } from '../components/ui/button'
import { PageHeading, Panel } from '../components/forms'
import { credentialsKey, credentialsPath, useOwnerAuth, type Credential } from '../lib/owner-auth'
import { useWorkspace } from '../store'
import type { WorkspaceSettings } from '../types'

const channels = ['bluesky', 'x', 'linkedin', 'wechat_oa', 'v2ex', 'juejin', 'zhihu', 'xiaohongshu'] as const
type Channel = (typeof channels)[number]
const credentialsUiChannels = new Set<Channel>(['bluesky', 'x', 'wechat_oa'])
const channelLabels: Record<(typeof channels)[number], string> = {
  bluesky: 'Bluesky', x: 'X', linkedin: 'LinkedIn', wechat_oa: 'WeChat OA',
  v2ex: 'V2EX', juejin: 'Juejin', zhihu: 'Zhihu', xiaohongshu: 'Xiaohongshu',
}
const empty: WorkspaceSettings = { brand_name: '', site_url: '', enabled_channels: [], voice_notes: '', schedule_notes: '' }

export function SettingsPage() {
  const { workspace, save, busy } = useWorkspace()
  const { session } = useOwnerAuth()
  const credentialQuery = useQuery({
    queryKey: credentialsKey,
    queryFn: () => {
      if (!session) throw new Error('Owner session is locked')
      return session.request<Credential[]>(credentialsPath)
    },
    enabled: Boolean(session),
    retry: false,
  })
  const [settings, setSettings] = useState<WorkspaceSettings>({ ...empty, ...workspace.settings })
  const [saved, setSaved] = useState(JSON.stringify({ ...empty, ...workspace.settings }))
  const dirty = JSON.stringify(settings) !== saved
  useEffect(() => {
    if (!dirty) {
      const current = { ...empty, ...workspace.settings }
      setSettings(current); setSaved(JSON.stringify(current))
    }
  }, [workspace.settings, dirty])
  function update(key: keyof WorkspaceSettings, value: string | string[]) {
    setSettings(current => ({ ...current, [key]: value }))
  }
  async function submit(event: FormEvent) {
    event.preventDefault()
    if (await save({ type: 'save_settings', settings })) setSaved(JSON.stringify(settings))
  }
  const status = busy ? 'Saving settings…' : dirty ? 'Unsaved changes' : 'No unsaved changes'
  const connectedProviders = new Set((credentialQuery.data ?? [])
    .filter(credential => credential.status === 'valid' || credential.status === 'expiring')
    .map(credential => credential.provider))
  const selectedChannels = channels.filter(channel => settings.enabled_channels.includes(channel))
  const connectedChannels = selectedChannels.filter(channel => connectedProviders.has(channel))
  const notConnectedCredentialChannels = credentialQuery.isSuccess ? selectedChannels.filter(channel =>
    credentialsUiChannels.has(channel) && !connectedProviders.has(channel)) : []
  const handoffChannels = selectedChannels.filter(channel => !credentialsUiChannels.has(channel) && !connectedProviders.has(channel))
  return <>
    <PageHeading title="Workspace settings">Set the brand and publishing context used in your workspace.</PageHeading>
    <form onSubmit={event => void submit(event)}>
      <Panel title="Brand">
        <label className="field">Brand name<input value={settings.brand_name} maxLength={120} onChange={event => update('brand_name', event.target.value)}/></label>
        <label className="field">Site URL<input type="url" placeholder="https://example.com" value={settings.site_url} maxLength={512} onChange={event => update('site_url', event.target.value)}/></label>
      </Panel>
      <Panel title="Publishing channels">
        <p className="muted">Choose the channels relevant to this workspace.</p>
        <div className="inline" role="group" aria-label="Enabled channels">
          {channels.map(channel => {
            const selected = settings.enabled_channels.includes(channel)
            return <Button type="button" key={channel} variant={selected ? 'default' : 'outline'} aria-pressed={selected}
              onClick={() => update('enabled_channels', channels.filter(value =>
                value === channel ? !selected : settings.enabled_channels.includes(value)))}>{selected && <span aria-hidden="true">✓</span>}{channelLabels[channel]}
              {selected && notConnectedCredentialChannels.includes(channel) && <span className="channel-chip-status">not connected</span>}</Button>
          })}
        </div>
        {!session ? <p className="muted">Sign in as owner in <Link to="/credentials" hash="owner-token">Credentials</Link> to view live channel connections and connect Bluesky, X, or WeChat OA. The remaining channels use manual or CLI handoffs.</p> :
          credentialQuery.isPending ? <p className="muted" role="status">Checking channel connections…</p> :
          credentialQuery.isError ? <p className="muted">Could not load channel connections. <Link to="/credentials">Check Credentials</Link>.</p> :
          settings.enabled_channels.length === 0 ? <p className="muted">Bluesky, X, and WeChat OA can be connected in <Link to="/credentials">Credentials</Link>.</p> :
          <p className="muted">{connectedChannels.length > 0 && <>Connected: {connectedChannels.map(channel => channelLabels[channel]).join(', ')}. </>}
            {notConnectedCredentialChannels.length > 0 && <>Some selected channels are not connected. <Link to="/credentials">Connect in Credentials</Link>. </>}
            {handoffChannels.length > 0 && <> {handoffChannels.map(channel => channelLabels[channel]).join(', ')}: Manual / CLI handoff.</>}
          </p>}
      </Panel>
      <Panel title="Voice and schedule">
        <label className="field">Voice notes<textarea rows={5} maxLength={4000} value={settings.voice_notes} onChange={event => update('voice_notes', event.target.value)}/></label>
        <label className="field">Schedule notes<textarea rows={4} maxLength={2000} value={settings.schedule_notes} onChange={event => update('schedule_notes', event.target.value)}/></label>
      </Panel>
      <div className="inline"><Button type="submit" disabled={!dirty || busy} aria-describedby="settings-save-status">Save settings</Button><span id="settings-save-status" className="muted" aria-live="polite">{status}</span></div>
    </form>
  </>
}
