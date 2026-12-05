import { useEffect } from 'react'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { OwnerChoices, PageHeading, Status } from '../components/forms'
import { KpiStrip } from '../components/kpis'
import { AgentArticleEmpty, DestinationBadge, DraftDecision, draftShortcuts, ManualOverride } from '../components/publishing'
import { Button } from '../components/ui/button'
import { proposalChoices } from './experiments'
import { canReviewDraft, draftReview, failed, isArticlePackageExperiment, pendingProposal, usePublishingView, type Destination } from '../lib/publishing-view'
import { useWorkspace } from '../store'
import { MobileFold } from '../components/subpage-nav'
import { parseFilter, useSavedFilter } from '../lib/selection'

const filters = ['All', 'Pending Approval', 'Verify Live', 'Blocked'] as const
type Filter = typeof filters[number]
const filterKey = 'kirzner-queue-filter'
export function validateQueueSearch(search: Record<string, unknown>): { filter?: Filter } {
  return { filter: parseFilter(filters, search.filter) }
}
const summaryLabels = [...filters.slice(1), 'Published 7d']

export function QueueSummary({ counts }: { counts?: number[] }) {
  return <KpiStrip label="Decision summary" metrics={summaryLabels.map((label, i) => ({ label, value: counts?.[i] }))}/>
}

export function QueueHeading() {
  return <PageHeading title="Publishing queue">Review drafts and check live outcomes.</PageHeading>
}

export function BrandSetupNotice() {
  return <p className="card muted">Configure your brand name, site URL, and publishing channels in <Link to="/settings">Settings</Link>.</p>
}

export function QueueLoading({ workspace = false }: { workspace?: boolean }) {
  return <div className="card queue-list">
    <header className="list-heading">
      <h2>Exceptions</h2>
      <Button variant="outline" disabled className="mobile-fold mobile-fold-trigger">Filter</Button>
      <div aria-hidden="true" className="filters queue-filter-placeholder"/>
    </header>
    <p className="queue-item muted" role="status">{workspace ? 'Opening your workspace…' : 'Loading the publishing queue…'}</p>
  </div>
}

function draftFilter(destination: Destination): Exclude<Filter, 'All'> | null {
  if (failed(destination)) return 'Blocked'
  if (!canReviewDraft(destination)) return null
  const review = draftReview(destination)
  if (!review) return 'Pending Approval'
  return review.choice === 'approve' ? 'Verify Live' : 'Blocked'
}

export function ExceptionQueue() {
  const { workspace } = useWorkspace()
  const view = usePublishingView()
  const { filter: requested } = useSearch({ from: '/' })
  const navigate = useNavigate({ from: '/' })
  const [filter, rememberFilter] = useSavedFilter(filterKey, filters, requested, 'All')
  useEffect(() => {
    if (requested === undefined && filter !== 'All') {
      void navigate({ search: { filter }, replace: true, resetScroll: false })
    }
  }, [requested, filter, navigate])
  function setFilter(next: Filter) {
    rememberFilter(next)
    void navigate({ search: next === 'All' ? {} : { filter: next }, replace: true, resetScroll: false })
  }
  const filterButtons = <>
    {filters.map(label => <Button type="button" key={label} variant="outline" aria-pressed={filter === label}
      onClick={() => setFilter(label)}>{label}</Button>)}
    {filter !== 'All' && <Button type="button" variant="outline" onClick={() => setFilter('All')}>Reset</Button>}
  </>
  const drafts = view.destinations.flatMap(destination => {
    const category = draftFilter(destination)
    return category ? [{ destination, category }] : []
  })
  const proposals = workspace.experiments.flatMap(experiment => {
    const proposal = pendingProposal(experiment)
    if (!proposal) return []
    const articleId = isArticlePackageExperiment(experiment) ?
      view.destinations.find(({ current, item }) => current && item.experiment_id === experiment.id)?.item.article_id : null
    return articleId === undefined ? [] : [{ experiment, proposal, articleId }]
  })
  const titles = new Map(view.articles.map(article => [article.id, article.title]))
  const titleOf = (articleId: string | null, videoId?: string) =>
    articleId ? titles.get(articleId) ?? articleId : videoId ? 'Video · ' + videoId : 'Publication package'
  const shownDrafts = drafts.filter(({ category }) => filter === 'All' || category === filter)
  const shownProposals = filter === 'All' || filter === 'Pending Approval' ? proposals : []
  const cutoff = Date.now() / 1000 - 7 * 86400
  const published = workspace.experiments.flatMap(experiment => experiment.actions)
    .filter(action => action.publish_attempt_id && (action.completed_at ?? action.recorded_at) >= cutoff)

  return <>
    <QueueSummary counts={view.loading || view.error ? undefined : [
      drafts.filter(row => row.category === 'Pending Approval').length + proposals.length,
      drafts.filter(row => row.category === 'Verify Live').length,
      drafts.filter(row => row.category === 'Blocked').length,
      new Set(published.map(action => action.publish_attempt_id)).size,
    ]}/>
    {(!workspace.settings || Object.values(workspace.settings).every(value => Array.isArray(value) ? value.length === 0 : value === '')) && <BrandSetupNotice/>}
    {view.error ? <p className="error" role="alert">Could not load the publishing queue. {view.error.message}</p> :
      view.loading ? <QueueLoading/> : <>
      <section className="card queue-list" aria-labelledby="exceptions-heading">
        <header className="list-heading">
          <h2 id="exceptions-heading">Exceptions</h2>
          <MobileFold className="mobile-filter-fold" label={filter === 'All' ? 'Filter' : `Filter · ${filter}`}>
            <div className="mobile-fold-options" role="group" aria-label="Filter exceptions">
              {filterButtons}
            </div>
          </MobileFold>
          <div className="inline filters" role="group" aria-label="Filter exceptions">
            {filterButtons}
          </div>
        </header>
        {shownDrafts.length + shownProposals.length === 0 && <p className="queue-item muted">No matching exceptions.</p>}
        {shownDrafts.map(({ destination, category }) => {
          const { item } = destination
          const related = item.article_id ? view.byArticle.get(item.article_id) ?? [] : [destination]
          const title = titleOf(item.article_id, item.video_id)
          return <article className="queue-item" key={item.attempt_id} aria-label={title + ' · ' + destination.name}
            tabIndex={0} onKeyDown={draftShortcuts}>
            <div className="row">
              <h3>{title}</h3>
              {failed(destination) ? <DestinationBadge destination={destination}/> :
                <Status tone={category === 'Verify Live' ? 'info' : 'warning'}>
                  {category === 'Pending Approval' ? 'Needs approval' : category}
                </Status>}
            </div>
            <div className="inline">
              <Status>{destination.name}</Status>
              <span className="muted">Proposal v{item.proposal_version}</span>
              {related.some(entry => entry.current && entry.item.platform === 'v2ex') && <Status>V2EX · Manual only</Status>}
            </div>
            <div className="inline queue-actions">
              <DraftDecision destination={destination} inspect={item.article_id &&
                <Link className="button queue-inspect" to="/articles/$id" params={{ id: item.article_id }}>Inspect →</Link>}/>
            </div>
            <ManualOverride destinations={related}/>
          </article>
        })}
        {shownProposals.map(({ experiment, proposal, articleId }) => {
          const title = articleId ? titleOf(articleId) : proposal.content.action
          return <article key={experiment.id} className="queue-item" aria-label={title}
            tabIndex={0} onKeyDown={draftShortcuts}>
            <div className="row">
              <h3>{title}</h3>
              <Status tone="warning">{articleId ? 'Article package' : 'Business proposal'}</Status>
            </div>
            <p className="muted">Proposal v{proposal.version} · {proposal.content.expected_deliverables}</p>
            <p>{proposal.content.authorization_scope}</p>
            <div className="inline queue-actions">
              <OwnerChoices choices={proposalChoices(experiment.id, proposal.version, true)}/>
              {articleId ?
                <Link className="button queue-inspect" to="/articles/$id" params={{ id: articleId }}>View packages</Link> :
                <Link className="button queue-inspect" to="/experiments" search={{ experiment: experiment.id }}>View proposal</Link>}
            </div>
          </article>
        })}
      </section>
      {view.articles.length === 0 && view.destinations.length === 0 && <AgentArticleEmpty/>}
    </>}
  </>
}
