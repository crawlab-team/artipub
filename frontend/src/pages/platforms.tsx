import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Icon } from '../components/icons'
import { Button } from '../components/ui/button'
import { Card } from '../components/ui/card'
import type { Platform, PublishStatusItem } from '../lib/articles-api'
import { modeLabels, platformsQuery, publishStatusQuery } from '../lib/publishing-queries'
import { externalHttpsUrl } from '../lib/utils'

const trackedStates = [
  { state: 'packaged', label: 'Packaged' },
  { state: 'verified_draft', label: 'Verified drafts' },
  { state: 'confirmed_public', label: 'Confirmed public' },
] as const

export function PlatformsPage() {
  const catalog = useQuery(platformsQuery)
  const status = useQuery(publishStatusQuery)
  const platforms = catalog.data?.platforms ?? []
  const groups = [
    { id: 'supervised', label: 'Supervised Draft-First CN Platforms', platforms: platforms.filter(platform => platform.mode === 'supervised_draft') },
    { id: 'manual', label: 'Manual-Only Targets', platforms: platforms.filter(platform => platform.mode === 'manual_only') },
  ]
  const stats = [
    { label: 'Supervised CN Platforms', count: groups[0].platforms.length },
    { label: 'Manual-Only Targets', count: groups[1].platforms.length },
    { label: 'Stored Cookies / Credentials', count: 0 },
  ]
  const error = catalog.error ?? status.error

  return <div className="publishing-page">
    <header className="publishing-heading">
      <div><h1>Platforms Overview</h1><p>Compare platform policies, editor access, and the status of your packages.</p></div>
      <Button asChild variant="outline"><Link to="/publishing"><Icon name="publishing"/>Publishing Dashboard</Link></Button>
    </header>
    {(catalog.isPending || status.isPending) && <p role="status">Loading platforms and package counts…</p>}
    {error && <p role="alert" className="error">{error.message}</p>}

    {catalog.data && <>
      <section className="article-stats platform-stats" aria-label="Platform summary">
        {stats.map(({ label, count }) => <Card key={label} className="dashboard-stat">
          <dl><dt className="stat-label">{label}</dt><dd><strong>{count}</strong></dd></dl>
        </Card>)}
      </section>
      {groups.map(group => <section key={group.id} aria-labelledby={`platform-group-${group.id}`}>
        <h2 id={`platform-group-${group.id}`} className="platform-group-heading">{group.label} <span>({group.platforms.length})</span></h2>
        <div className="platform-cards">
          {group.platforms.map(platform => <PlatformCard key={platform.id} platform={platform} items={status.data?.items}/>)}
        </div>
      </section>)}
    </>}

    <Card className="platform-boundary" aria-labelledby="platform-boundary-title">
      <Icon name="brief" width={22} height={22}/>
      <div>
        <h2 id="platform-boundary-title">Architecture &amp; Boundary</h2>
        <p>You sign in and work in your own visible browser session. Kirzner prepares local packages and records supervised draft evidence. You control the final Publish action in the platform editor.</p>
        <p>Keeping sign-in in the browser removes the need for legacy ArtiPub’s cookie scraping, stored passwords, and Chrome extension login sync. The mock AI tabs are excluded so each status here comes from a saved package or recorded operator action.</p>
      </div>
    </Card>
  </div>
}

function PlatformCard({ platform, items }: { platform: Platform; items: PublishStatusItem[] | undefined }) {
  const editorUrl = externalHttpsUrl(platform.editor_url)
  const attempts = items?.filter(item => item.platform === platform.id)
  return <Card className="platform-overview-card" aria-label={platform.name}>
    <div className="platform-overview-title">
      <div><h3>{platform.name}</h3><code>{platform.id}</code></div>
      <span className="studio-badge" data-mode={platform.mode}>{modeLabels[platform.mode]}</span>
    </div>
    <p className="platform-capability">{platform.notes}</p>
    <dl className="platform-counts">
      {trackedStates.map(({ state, label }) => <div key={state} data-state={state}>
        <dt>{label}</dt>
        <dd>{attempts ? attempts.filter(item => item.state === state).length : '—'}</dd>
      </div>)}
    </dl>
    <div className="button-group">
      {editorUrl && <Button asChild variant="outline" size="sm"><a href={editorUrl} target="_blank" rel="noopener noreferrer">Open Editor<Icon name="external"/></a></Button>}
      <Button asChild variant="outline" size="sm"><Link to="/articles/new"><Icon name="plus"/>Write &amp; Package</Link></Button>
    </div>
  </Card>
}
