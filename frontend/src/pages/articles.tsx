import { useState } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { PageHeading } from '../components/forms'
import { MarkdownPreview } from '../components/markdown-preview'
import { Button } from '../components/ui/button'
import {
  AgentArticleEmpty, collectorNote, DestinationBadge, DraftDecision, draftShortcuts, ManualOverride, PlatformResult, PostActivity,
} from '../components/publishing'
import { bundleQuery } from '../lib/publishing-queries'
import { canReviewDraft, failed, inFlight, live, usePublishingView, waiting, type Destination } from '../lib/publishing-view'

const filters = ['Needs you', 'In flight', 'Published', 'All'] as const
type RadarFilter = typeof filters[number]

function matches(destinations: Destination[], filter: RadarFilter) {
  if (filter === 'Needs you') return destinations.some(destination => waiting(destination) || failed(destination))
  if (filter === 'In flight') return destinations.some(inFlight)
  if (filter === 'Published') return destinations.some(live)
  return true
}

export function ArticlesPage({ id }: { id?: string }) {
  const view = usePublishingView()
  const [filter, setFilter] = useState<RadarFilter>('All')
  const navigate = useNavigate()
  const listed = view.articles.filter(article => matches(view.byArticle.get(article.id) ?? [], filter))
  const selected = listed.find(article => article.id === id) ?? listed[0]

  return <>
    <PageHeading title="Article radar">Review drafts, decisions, and live posts by article.</PageHeading>
    {view.loading && <p role="status">Loading articles…</p>}
    {view.error && <p className="error" role="alert">{view.error.message}</p>}
    {!view.loading && !view.error && id && !view.articles.some(article => article.id === id) &&
      <p role="status" className="card">This article is unavailable. Choose a saved article from the radar.</p>}
    {!view.loading && !view.error && (view.articles.length === 0 ? <AgentArticleEmpty/> : <div className="radar-layout">
      <aside aria-label="Article radar">
        <div className="inline filters" role="group" aria-label="Filter articles">
          {filters.map(label => <Button type="button" key={label} aria-pressed={filter === label}
            variant={filter === label ? 'default' : 'outline'} onClick={() => {
              setFilter(label)
              if (id && !matches(view.byArticle.get(id) ?? [], label)) void navigate({ to: '/articles', replace: true })
            }}>{label}</Button>)}
        </div>
        <div className="radar-list">
          {listed.map(article => {
            const destinations = (view.byArticle.get(article.id) ?? []).filter(destination =>
              destination.current || live(destination) || failed(destination))
            return <Link key={article.id} className="card radar-item" to="/articles/$id" params={{ id: article.id }}
              aria-current={selected?.id === article.id ? 'true' : undefined}>
              <strong>{article.title}</strong>
              {article.summary && <p className="muted">{article.summary}</p>}
              <div className="inline">{destinations.map(destination =>
                <DestinationBadge key={destination.item.attempt_id} destination={destination} named/>)}</div>
              {destinations.length === 0 && <p className="muted">Awaiting packages</p>}
            </Link>
          })}
          {listed.length === 0 && <p className="card muted">No articles match this filter.</p>}
        </div>
      </aside>
      {selected && <DecisionCanvas key={selected.id} article={selected} destinations={view.byArticle.get(selected.id) ?? []}/>}
    </div>)}
  </>
}

type SelectedArticle = ReturnType<typeof usePublishingView>['articles'][number]

function DecisionCanvas({ article, destinations }: { article: SelectedArticle; destinations: Destination[] }) {
  const [selectedDraft, setSelectedDraft] = useState<string>()
  const reviews = destinations.filter(destination => canReviewDraft(destination) || failed(destination))
  const active = reviews.find(destination => destination.item.attempt_id === selectedDraft) ??
    reviews.find(waiting) ?? reviews[0]
  const posts = destinations.filter(live)
  const importPackage = destinations.filter(destination => destination.current).at(-1) ?? destinations.at(-1)

  return <article className="card inspector" aria-label="Decision canvas">
    <div className="pinned-decision" role="region" aria-label="Draft decisions" tabIndex={0} onKeyDown={draftShortcuts}>
      <h2>{article.title}</h2>
      {article.summary && <p className="muted">{article.summary}</p>}
      {reviews.length > 1 && <label className="field">Draft to review
        <select value={active?.item.attempt_id ?? ''} onChange={event => setSelectedDraft(event.target.value)}>
          {reviews.map(destination => <option key={destination.item.attempt_id} value={destination.item.attempt_id}>
            {destination.name} · proposal v{destination.item.proposal_version}
          </option>)}
        </select>
      </label>}
      {active && <div className="draft-controls">
        <div className="inline"><strong>{active.name}</strong><DestinationBadge destination={active}/>
          <span className="muted">Proposal v{active.item.proposal_version}</span></div>
        <DraftDecision key={active.item.attempt_id} destination={active}/>
      </div>}
      <ManualOverride destinations={destinations}/>
    </div>
    <section className="block" aria-labelledby="platform-results">
      <h3 id="platform-results">Platform results</h3>
      {destinations.length === 0 ? <p className="muted">The agent has not packaged this article yet.</p> :
        destinations.map(destination => <PlatformResult key={destination.item.attempt_id} destination={destination}/>)}
    </section>
    <section className="block" aria-labelledby="article-preview">
      <h3 id="article-preview">Article preview</h3>
      <div className="paper">
        {article.body_markdown !== undefined ? <MarkdownPreview markdown={article.body_markdown} label="Article Markdown preview"/> :
          importPackage ? <ImportedPreview destination={importPackage}/> :
            <p className="muted">The source Markdown is held in the agent’s CLI import. The preview will appear when it is packaged.</p>}
      </div>
    </section>
    <section className="block" aria-labelledby="post-activity">
      <h3 id="post-activity">Post activity</h3>
      <p className="muted">{collectorNote}</p>
      {posts.length === 0 ? <p className="muted">No published posts recorded yet.</p> :
        posts.map(destination => <PostActivity key={destination.item.attempt_id} destination={destination}/>)}
    </section>
  </article>
}

function ImportedPreview({ destination }: { destination: Destination }) {
  const { item } = destination
  const bundle = useQuery(bundleQuery(item.article_id!, item.platform!, item.attempt_id, item.package_digest))
  if (bundle.isPending) return <p role="status">Loading prepared Markdown…</p>
  if (bundle.isError) return <p className="muted">Open the agent’s original package to view the prepared Markdown.</p>
  return <>
    <p className="muted">Prepared Markdown · {destination.name}</p>
    <MarkdownPreview markdown={bundle.data.article_md} label="Packaged Markdown preview"/>
  </>
}
