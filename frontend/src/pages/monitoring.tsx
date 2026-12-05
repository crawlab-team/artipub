import { useEffect } from 'react'
import { useNavigate, useSearch } from '@tanstack/react-router'
import { activityRanges, ActivityChart, seriesKeys, type ActivityRange } from '../components/activity-chart'
import { PageHeading, Status } from '../components/forms'
import { KpiStrip, showNumber } from '../components/kpis'
import { MonitoringLink, MonitoringNote, useMonitoring, type Attention, type PublicationEvent } from '../components/monitoring'
import { OwnerUnlock } from '../components/owner-unlock'
import { Button } from '../components/ui/button'
import { MobileFold } from '../components/subpage-nav'
import { channels, type CampaignChannel } from '../lib/campaigns-api'
import { useOwnerAuth } from '../lib/owner-auth'
import { parseFilter, parseSelectionList, readSelection, storeSelection } from '../lib/selection'
import { formatUtcTimestamp } from '../lib/utils'

const attentionLabels: Record<string, string> = {
  unreplied_comment: 'Awaiting reply',
  failed_publish: 'Failed publish',
  needs_approval: 'Needs approval',
}
const panels = { paths: 'Top Blog Paths', replies: 'Attention & Replies' } as const
const panelKeys = ['paths', 'replies'] as const
const panelKey = 'kirzner-monitoring-panel'
const seriesKey = 'kirzner-monitoring-series'
const rangeKey = 'kirzner-monitoring-range'
const dayMs = 24 * 60 * 60 * 1000
type Panel = typeof panelKeys[number]
type MonitoringSearch = { panel?: Panel; series?: string; range?: ActivityRange }

export function validateMonitoringSearch(search: Record<string, unknown>): MonitoringSearch {
  return {
    panel: parseFilter(panelKeys, search.panel),
    series: parseSelectionList(seriesKeys, search.series),
    range: parseFilter(activityRanges, search.range),
  }
}

function storeMonitoringSelection({ panel, series, range }: MonitoringSearch) {
  storeSelection(panelKey, panel ?? null)
  storeSelection(seriesKey, series ?? null)
  storeSelection(rangeKey, range ?? null)
}

function customMonitoringSearch({ panel, series, range }: MonitoringSearch): MonitoringSearch {
  return { panel: panel === 'replies' ? panel : undefined, series, range: range === '7d' ? range : undefined }
}

function MonitoringPanelFold({ panel, setPanel, reset }: { panel: Panel; setPanel: (panel: Panel) => void; reset?: () => void }) {
  return <MobileFold className="mobile-monitoring-fold" label={panel === 'paths' ? 'View · Paths' : 'View · Replies'}>
    <div className="mobile-fold-options" role="group" aria-label="Monitoring detail">
      {panelKeys.map(key => <Button key={key} type="button" variant="outline"
        aria-pressed={panel === key} onClick={() => setPanel(key)}>{panels[key]}</Button>)}
      {reset && <Button type="button" variant="outline" onClick={reset}>Reset</Button>}
    </div>
  </MobileFold>
}

function sumKnown(values: (number | null)[]) {
  const known = values.filter(value => value !== null)
  return known.length ? known.reduce((total, value) => total + value, 0) : null
}

function AttentionPanel({ attention, unreplied, panel, setPanel, reset }: {
  attention: Attention[]; unreplied: number; panel: Panel; setPanel: (panel: Panel) => void; reset?: () => void
}) {
  return <section className="card" aria-labelledby="attention-title" data-monitoring-pane="replies">
    <div className="row"><h2 id="attention-title">{panels.replies}</h2><MonitoringPanelFold panel={panel} setPanel={setPanel} reset={reset}/>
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
  const requested = useSearch({ from: '/monitoring' })
  const navigate = useNavigate({ from: '/monitoring' })
  const fromUrl = requested.panel !== undefined || requested.series !== undefined || requested.range !== undefined
  const { panel = 'paths', series, range = '14d' } = fromUrl ? requested : validateMonitoringSearch({
    panel: readSelection(panelKey), series: readSelection(seriesKey), range: readSelection(rangeKey),
  })
  useEffect(() => {
    const search = customMonitoringSearch({ panel, series, range })
    if (fromUrl) storeMonitoringSelection(search)
    else if (search.panel || search.series || search.range) {
      void navigate({ search, replace: true, resetScroll: false })
    }
  }, [fromUrl, panel, series, range, navigate])

  function select(next: MonitoringSearch) {
    const search = customMonitoringSearch(next)
    storeMonitoringSelection(search)
    void navigate({ search, replace: true, resetScroll: false })
  }
  const setPanel = (next: Panel) => select({ panel: next, series, range })
  const reset = panel !== 'paths' || series || range !== '14d' ? () => select({}) : undefined
  if (!data) return <MonitoringNote state={state}/>

  const collected = data.collected_at
  const stale = collected && Date.now() - Date.parse(collected) > dayMs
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
    {collected && <p className="muted monitoring-collected">
      Collected <time dateTime={collected}>{formatUtcTimestamp(collected)}</time>
      {stale && <> <Status tone="warning">Stale</Status></>}
    </p>}
    {stale && <p className="muted">The latest snapshot is over 24 hours old. Check your external collector schedule or run <code>kirzner monitoring collect</code> to refresh it.</p>}
    {state === 'error' && <MonitoringNote state={state}/>}
    <KpiStrip label="Monitoring summary" metrics={[
      { label: 'Blog Views', value: sumKnown(history.map(row => row.blog_views)),
        detail: daysWithViews > 0 && (daysWithViews === 14 ? 'Last 14 UTC days' : daysWithViews + ' reported days in the last 14') },
      { label: 'Bluesky Followers', value: sumKnown(accounts.map(account => account.followers)) },
      { label: 'Tracked Posts', value: data.collected_at ? data.posts.length : null },
      { label: 'Attention Items', value: data.collected_at || data.attention.length ? data.attention.length : null },
    ]}/>
    <ActivityChart history={history} range={range} setRange={next => select({ panel, series, range: next })}
      hiddenSeries={series?.split(',') ?? []} setHiddenSeries={keys => select({ panel, series: keys.join(',') || undefined, range })}
      reset={reset}/>
    <div className="card-grid monitoring-panels" data-panel={panel}>
      <section className="card" aria-labelledby="paths-title" data-monitoring-pane="paths">
        <div className="row"><h2 id="paths-title">{panels.paths}</h2><MonitoringPanelFold panel={panel} setPanel={setPanel} reset={reset}/>{top.length > 0 && <span className="muted">7d views</span>}</div>
        {top.length === 0 ? <p className="muted">No blog path counts available.</p> : <ul className="monitoring-paths">
          {top.map(page => <li className="monitoring-path" key={page.project_slug + ':' + page.request_path}>
            <span><code>{page.request_path}</code><br/><span className="muted">{page.project_name}</span></span>
            <strong>{showNumber(page.views)}</strong>
            <div className="path-meter" aria-hidden="true"><span style={{ width: page.views / max * 100 + '%' }}/></div>
          </li>)}
        </ul>}
      </section>
      <AttentionPanel attention={data.attention} unreplied={unreplied} panel={panel} setPanel={setPanel} reset={reset}/>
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
