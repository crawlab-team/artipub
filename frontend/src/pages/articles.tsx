import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Icon, type IconName } from '../components/icons'
import { Button } from '../components/ui/button'
import { Card } from '../components/ui/card'
import { deleteArticle, type Article, type PublishState } from '../lib/articles-api'
import { articleQuery, articlesQuery, platformsQuery, publishStateLabels, publishStatusQuery } from '../lib/publishing-queries'

const updatedDate = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })

export function ArticlesPage() {
  const [search, setSearch] = useState('')
  const client = useQueryClient()
  const articles = useQuery(articlesQuery)
  const platforms = useQuery(platformsQuery)
  const status = useQuery(publishStatusQuery)
  const remove = useMutation({
    mutationFn: deleteArticle,
    onSuccess: async ({ id }) => {
      client.removeQueries({ queryKey: articleQuery(id).queryKey, exact: true })
      await client.invalidateQueries({ queryKey: articlesQuery.queryKey })
    },
  })

  const platformNames = new Map(platforms.data?.platforms.map(platform => [platform.id, platform.name] as const))
  const articlePlatforms = new Map<string, Map<string, PublishState>>()
  for (const item of status.data?.items ?? []) {
    if (!item.article_id || !item.platform) continue
    const existing = articlePlatforms.get(item.article_id) ?? new Map<string, PublishState>()
    existing.set(item.platform, item.state)
    articlePlatforms.set(item.article_id, existing)
  }

  const stats: { label: string; icon: IconName; value: number | undefined }[] = [
    { label: 'Total Articles', icon: 'articles', value: articles.data?.articles.length },
    { label: 'Supervised Platforms', icon: 'platforms', value: platforms.data?.platforms.filter(platform => platform.supervised_draft).length },
    { label: 'Packaged / Drafted Attempts', icon: 'package', value: status.data?.items.filter(item =>
      item.state === 'packaged' || item.state === 'prepared_in_editor' || item.state === 'verified_draft').length },
    { label: 'Manual-Only Platforms', icon: 'handoffs', value: platforms.data?.platforms.filter(platform => !platform.supervised_draft).length },
  ]
  const filter = search.trim().toLowerCase()
  const visibleArticles = articles.data?.articles.filter(article =>
    [article.title, article.category ?? '', ...article.tags].some(value => value.toLowerCase().includes(filter))) ?? []

  return <div className="publishing-page">
    <div className="publishing-heading">
      <div><h1>Article Library</h1><p>Write in Markdown and prepare drafts for the platforms you publish on.</p></div>
      <Button asChild><Link to="/articles/new"><Icon name="plus"/>New Article</Link></Button>
    </div>
    <div className="article-stats" aria-label="Article library summary">
      {stats.map(stat => <Card key={stat.label} className="stat-card">
        <div className="stat-label"><Icon name={stat.icon}/><span>{stat.label}</span></div>
        <strong>{stat.value ?? '—'}</strong>
      </Card>)}
    </div>
    <label className="article-search">
      <Icon name="search"/>
      <input type="search" aria-label="Search articles" placeholder="Search by title, tag, or category…" value={search} onChange={event => setSearch(event.target.value)}/>
    </label>
    {articles.isPending && <p role="status">Loading articles…</p>}
    {(articles.error ?? platforms.error ?? status.error ?? remove.error) &&
      <p className="error" role="alert">{(articles.error ?? platforms.error ?? status.error ?? remove.error)?.message}</p>}
    {articles.data && articles.data.articles.length === 0 && <Card className="article-empty">
      <span className="empty-icon"><Icon name="articles" width="24" height="24"/></span>
      <h2>No articles yet</h2>
      <p>Save an article here to prepare platform-specific bundles from one Markdown source.</p>
      <Button asChild><Link to="/articles/new"><Icon name="plus"/>Create your first article</Link></Button>
    </Card>}
    {articles.data && articles.data.articles.length > 0 && visibleArticles.length === 0 &&
      <Card className="article-empty"><h2>No matching articles</h2><p>Try a different title, tag, or category.</p></Card>}
    <div className="article-list">
      {visibleArticles.map(article => <ArticleCard key={article.id} article={article}
        platforms={articlePlatforms.get(article.id)} platformNames={platformNames} deleting={remove.isPending}
        onDelete={() => {
          if (window.confirm(`Delete “${article.title}” from the library? Existing publishing handoffs will be kept.`)) remove.mutate(article.id)
        }}/>)}
    </div>
  </div>
}

function ArticleCard({ article, platforms, platformNames, deleting, onDelete }: {
  article: Article
  platforms?: Map<string, PublishState>
  platformNames: Map<string, string>
  deleting: boolean
  onDelete: () => void
}) {
  const updated = new Date(Number(article.updated_at))
  const body = article.body_markdown.trim()
  const words = body ? body.split(/\s+/u).length : 0
  const characters = Array.from(article.body_markdown).length
  return <Card aria-label={article.title} className="article-card">
    <div className="article-card-title">
      <h2><Link to="/articles/$id" params={{ id: article.id }}>{article.title}</Link></h2>
      {article.category && <span className="studio-badge">{article.category}</span>}
    </div>
    {(article.summary || body) && <p className="article-excerpt">{article.summary || body}</p>}
    {article.tags.length > 0 && <ul className="studio-chips" aria-label="Tags">
      {article.tags.map((tag, index) => <li className="studio-badge" key={index}>{tag}</li>)}
    </ul>}
    {platforms && <ul className="studio-chips" aria-label="Packaged platforms">
      {[...platforms].map(([id, state]) => <li key={id} className="studio-badge" data-state={state}>
        {platformNames.get(id) ?? id} · {publishStateLabels[state]}
      </li>)}
    </ul>}
    <div className="article-card-footer">
      <p>{words.toLocaleString()} words · {characters.toLocaleString()} characters · <time dateTime={updated.toISOString()}>Updated {updatedDate.format(updated)}</time></p>
      <div className="button-group">
        <Button asChild size="sm" variant="outline"><Link to="/articles/$id" params={{ id: article.id }}><Icon name="edit"/>Edit</Link></Button>
        <Button asChild size="sm" variant="outline"><Link to="/articles/$id" params={{ id: article.id }} hash="packaging"><Icon name="package"/>Package</Link></Button>
        <Button type="button" size="sm" variant="ghost" className="delete-article" disabled={deleting} onClick={onDelete}><Icon name="trash"/>Delete</Button>
      </div>
    </div>
  </Card>
}
