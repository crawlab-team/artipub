import { useState } from 'react'
import { ActivityChart } from '../components/activity-chart'
import { PageHeading, Status } from '../components/forms'
import { KpiStrip, showNumber } from '../components/kpis'
import { MonitoringLink, MonitoringNote, useMonitoring, type Attention, type PublicationEvent } from '../components/monitoring'
import { OwnerUnlock } from '../components/owner-unlock'
import { Button } from '../components/ui/button'
import { MobileFold } from '../components/subpage-nav'
import { channels, type CampaignChannel } from '../lib/campaigns-api'
import { useOwnerAuth } from '../lib/owner-auth'
import { formatUtcTimestamp } from '../lib/utils'

const attentionLabels: Record<string, string> = {
  unreplied_comment: 'Awaiting reply',
  failed_publish: 'Failed publish',
  needs_approval: 'Needs approval',
}
const panels = { paths: 'Top Blog Paths', replies: 'Attention & Replies' } as const

function MonitoringPanelFold({ panel, setPanel }: { panel: keyof typeof panels; setPanel: (panel: keyof typeof panels) => void }) {
  return <MobileFold className="mobile-monitoring-fold" label={panel === 'paths' ? 'View · Paths' : 'View · Replies'}>
    <div className="mobile-fold-options" role="group" aria-label="Monitoring detail">
      {(Object.keys(panels) as (keyof typeof panels)[]).map(key => <Button key={key} type="button" variant="outline"
        aria-pressed={panel === key} onClick={() => setPanel(key)}>{panels[key]}</Button>)}
    </div>
  </MobileFold>
}

function sumKnown(values: (number | null)[]) {
  const known = values.filter(value => value !== null)
  return known.length ? known.reduce((total, value) => total + value, 0) : null
}

function AttentionPanel({ attention, unreplied, panel, setPanel }: {
  attention: Attention[]; unreplied: number; panel: keyof typeof panels; setPanel: (panel: keyof typeof panels) => void
}) {
  return <section className="card" aria-labelledby="attention-title" data-monitoring-pane="replies">
    <div className="row"><h2 id="attention-title">{panels.replies}</h2><MonitoringPanelFold panel={panel} setPanel={setPanel}/>
      <Status tone={unreplied > 0 ? 'warning' : 'neutral'}>{showNumber(unreplied)} unreplied</Status></div>
    {attention.length === 0 ? <p className="muted">No open attention items.</p> :
      <ul className="compact-list">{attention.map(item => <li className="row" key={item.id}>
        <Status tone={item.kind === 'failed_publish' ? 'error' : 'warning'}>{attentionLabels[item.kind] ?? 'Attention needed'}</Status>
        <MonitoringLink url={item.post_url}>{item.kind === 'unreplied_comment' ? 'Open thread' : 'Open post'}</MonitoringLink>
      </li>)}</ul>}
  </section>
}

function CampaignPublications({ publications }: { publications: PublicationEvent[] }) {
  return <section className="card" aria-labelledby="publications-title">
    <h2 id="publications-title">Campaign Publications</h2>
    {publications.length === 0 ? <p className="muted">No campaign publications recorded yet.</p> :
      <ul className="compact-list" role="list">{publications.map(item => <li className="monitoring-publication" key={item.id}>
        <div><strong>{item.title}</strong><p className="muted">{item.campaign_slug}</p></div>
        <Status>{Object.hasOwn(channels, item.channel) ? channels[item.channel as CampaignChannel].name : item.channel}</Status>
        <div className="muted">{item.posted_at &&
          <time dateTime={item.posted_at}>{formatUtcTimestamp(item.posted_at)}</time>}
        </div>
        <MonitoringLink url={item.posted_url}>Open live</MonitoringLink>
      </li>)}</ul>}
  </section>
}

function MonitoringDashboard() {
  const { data, state } = useMonitoring()
  const [panel, setPanel] = useState<keyof typeof panels>('paths')
  if (!data) return <MonitoringNote state={state}/>

  const history = data.daily_series
  const accounts = data.accounts.filter(account => account.platform === 'bluesky')
  const unreplied = data.attention.filter(item => item.kind === 'unreplied_comment').length
  const pages = data.page_views.filter(page => page.platform === 'vercel')
  const lastWindow = pages.map(page => page.window_7d_end).sort().at(-1)
  const top = pages.flatMap(page => page.window_7d_end === lastWindow && page.pageviews_7d !== null ?
    [{ ...page, views: page.pageviews_7d }] : []).sort((a, b) => b.views - a.views).slice(0, 8)
  const max = top[0]?.views || 1
  const daysWithViews = history.filter(row => row.blog_views !== null).length

  return <>
    {data.collected_at && <p className="muted monitoring-collected">
      Collected <time dateTime={data.collected_at}>{formatUtcTimestamp(data.collected_at)}</time>
    </p>}
    {state === 'error' && <MonitoringNote state={state}/>}
    <KpiStrip label="Monitoring summary" metrics={[
      { label: 'Blog Views', value: sumKnown(history.map(row => row.blog_views)),
        detail: daysWithViews > 0 && (daysWithViews === 14 ? 'Last 14 UTC days' : daysWithViews + ' reported days in the last 14') },
      { label: 'Bluesky Followers', value: sumKnown(accounts.map(account => account.followers)) },
      { label: 'Tracked Posts', value: data.collected_at ? data.posts.length : null },
      { label: 'Attention Items', value: data.collected_at || data.attention.length ? data.attention.length : null },
    ]}/>
    <ActivityChart history={history}/>
    <div className="inline monitoring-switch" role="group" aria-label="Monitoring detail">
      {(Object.keys(panels) as (keyof typeof panels)[]).map(key => <Button key={key} type="button" variant="outline"
        aria-pressed={panel === key} onClick={() => setPanel(key)}>{panels[key]}</Button>)}
    </div>
    <div className="card-grid monitoring-panels" data-panel={panel}>
      <section className="card" aria-labelledby="paths-title" data-monitoring-pane="paths">
        <div className="row"><h2 id="paths-title">{panels.paths}</h2><MonitoringPanelFold panel={panel} setPanel={setPanel}/>{top.length > 0 && <span className="muted">7d views</span>}</div>
        {top.length === 0 ? <p className="muted">No blog path counts available.</p> : <ul className="monitoring-paths">
          {top.map(page => <li className="monitoring-path" key={page.project_slug + ':' + page.request_path}>
            <span><code>{page.request_path}</code><br/><span className="muted">{page.project_name}</span></span>
            <strong>{showNumber(page.views)}</strong>
            <div className="path-meter" aria-hidden="true"><span style={{ width: page.views / max * 100 + '%' }}/></div>
          </li>)}
        </ul>}
      </section>
      <AttentionPanel attention={data.attention} unreplied={unreplied} panel={panel} setPanel={setPanel}/>
    </div>
    <CampaignPublications publications={data.publications}/>
  </>
}

export function MonitoringPage() {
  const { session } = useOwnerAuth()
  return <>
    <PageHeading title="Monitoring"/>
    {session ? <MonitoringDashboard/> : <OwnerUnlock/>}
  </>
}
