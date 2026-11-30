import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Button } from '../components/ui/button'
import { Card } from '../components/ui/card'
import { Icon } from '../components/icons'
import { articlesQuery, modeLabels, platformGroups, platformsQuery, publishStateLabels, publishStatusQuery } from '../lib/publishing-queries'

export function PublishingPage() {
  const status = useQuery(publishStatusQuery)
  const platforms = useQuery(platformsQuery)
  const articles = useQuery(articlesQuery)
  const names = new Map(platforms.data?.platforms.map(platform => [platform.id, platform.name] as const))
  const titles = new Map(articles.data?.articles.map(article => [article.id, article.title] as const))
  const items = status.data?.items ?? []
  const states = Object.entries(publishStateLabels).map(([state, label]) => ({
    label, count: items.filter(item => item.state === state).length,
  }))

  return <div className="publishing-page">
    <div className="publishing-heading">
      <div><h1>Publishing</h1><p>Track local packages, draft verification, and operator-recorded outcomes.</p></div>
      <Button asChild variant="outline"><Link to="/handoffs"><Icon name="handoffs"/>Open Handoffs</Link></Button>
    </div>
    {status.isPending && <p role="status">Loading publishing status…</p>}
    {(status.error ?? platforms.error ?? articles.error) && <p role="alert" className="error">{(status.error ?? platforms.error ?? articles.error)?.message}</p>}
    {status.data && <div className="article-stats">
      {states.map(({ label, count }) => <Card key={label} className="stat-card"><span className="stat-label">{label}</span><strong>{count}</strong></Card>)}
    </div>}
    {status.data && <Card>
      <h2>Recent attempts</h2>
      {items.length === 0 && <p className="muted-copy">Packages will appear here after you prepare an article for a platform.</p>}
      <ul className="studio-rows">
        {items.slice(-5).reverse().map(item => <li className="studio-row" key={item.attempt_id}>
          <div>
            <strong>{(item.article_id && titles.get(item.article_id)) || item.article_id || item.attempt_id}</strong>
            <p>{item.platform ? names.get(item.platform) ?? item.platform : 'Platform unavailable'}{item.stale && ' · Older proposal'}</p>
          </div>
          <span className="studio-badge" data-state={item.state}>{publishStateLabels[item.state]}</span>
          <Button asChild size="sm" variant="outline"><a href={`/handoffs?attempt=${encodeURIComponent(item.attempt_id)}`}>Open handoff</a></Button>
        </li>)}
      </ul>
    </Card>}
  </div>
}

export function PlatformsPage() {
  const catalog = useQuery(platformsQuery)
  const platforms = catalog.data?.platforms
  return <div className="publishing-page">
    <div className="publishing-heading"><div><h1>Platforms</h1><p>See which platforms support supervised drafts and which require manual publishing.</p></div></div>
    {catalog.isPending && <p role="status">Loading platforms…</p>}
    {catalog.error && <p role="alert" className="error">{catalog.error.message}</p>}
    {platforms && platformGroups.map(group => <Card key={group.mode}>
      <h2>{group.label}</h2>
      <ul className="studio-rows">
        {platforms.filter(platform => platform.mode === group.mode).map(platform => <li key={platform.id} className="studio-row">
          <div><strong>{platform.name}</strong><p>{platform.notes}</p></div>
          <span className="studio-badge" data-mode={platform.mode}>{modeLabels[platform.mode]}</span>
        </li>)}
      </ul>
    </Card>)}
  </div>
}
