import { useQuery } from '@tanstack/react-query'
import { PageHeading } from '../components/forms'
import { platformsQuery } from '../lib/publishing-queries'
import { externalHttpsUrl } from '../lib/utils'
import type { Platform } from '../lib/articles-api'

const groups = [
  { title: 'Supervised Article Platforms', matches: (p: Platform) => p.mode === 'supervised_draft' && p.content_kind === 'article' },
  { title: 'Supervised Video Platforms', matches: (p: Platform) => p.mode === 'supervised_draft' && p.content_kind === 'video' },
  { title: 'Manual-Only Platforms', matches: (p: Platform) => p.mode === 'manual_only' },
]

export function PlatformsPage() {
  const catalog = useQuery(platformsQuery)
  return <>
    <PageHeading title="Platforms">Draft capabilities and editor access for each destination.</PageHeading>
    {catalog.isPending && <p role="status">Loading platforms…</p>}
    {catalog.error && <p className="error" role="alert">{catalog.error.message}</p>}
    {catalog.data && groups.map(({ title, matches }, i) => {
      const platforms = catalog.data.platforms.filter(matches)
      return <section key={title} aria-labelledby={`platform-group-${i}`}>
        <h2 id={`platform-group-${i}`}>{title} ({platforms.length})</h2>
        <div className="card-grid">{platforms.map(platform => {
          const editor = externalHttpsUrl(platform.editor_url)
          return <article className="card" key={platform.id}>
            <div className="row"><h3>{platform.name}</h3><span className="passive-tag">{platform.supervised_draft ? 'Draft-first' : 'Manual only'}</span></div>
            <p>{platform.notes}</p>
            {editor && <a href={editor} target="_blank" rel="noopener noreferrer">Open editor</a>}
          </article>
        })}</div>
      </section>
    })}
  </>
}
