import { Link } from '@tanstack/react-router'
import { OwnerChoices, PageHeading, Status } from '../components/forms'
import {
  AgentArticleEmpty, collectorNote, DestinationBadge, DraftDecision, draftShortcuts, ManualOverride, PostActivity,
} from '../components/publishing'
import { proposalChoices } from './experiments'
import { failed, inFlight, isArticlePackageExperiment, live, pendingProposal, usePublishingView, waiting } from '../lib/publishing-view'
import { useWorkspace } from '../store'

const summaryItems = [
  ['Waiting on you', 'warning', 'decisions'],
  ['Failed / Unknown', 'error', 'decisions'],
  ['In flight', 'info', 'activity'],
  ['Published', 'good', 'performance'],
  ['Replies to review', 'neutral', 'replies'],
] as const

export function QueueSummary({ counts }: { counts?: number[] }) {
  return <nav aria-label="Decision summary" className="card summary-strip inline">
    {summaryItems.map(([label, tone, section], index) => {
      const badge = <Status tone={counts ? tone : 'neutral'}>{counts?.[index] ?? '—'} {label}</Status>
      return counts ? <a key={label} href={`#${section}`}>{badge}</a> : <span key={label}>{badge}</span>
    })}
  </nav>
}

export function ExceptionQueue() {
  const { workspace } = useWorkspace()
  const view = usePublishingView()
  const needsApproval = view.destinations.filter(waiting)
  const exceptions = view.destinations.filter(failed)
  const inProgress = view.destinations.filter(inFlight)
  const published = view.destinations.filter(live)
  const proposals = workspace.experiments.flatMap(experiment => {
    const proposal = pendingProposal(experiment)
    if (!proposal) return []
    const articleId = isArticlePackageExperiment(experiment) ?
      view.destinations.find(({ current, item }) => current && item.experiment_id === experiment.id)?.item.article_id : null
    return articleId === undefined ? [] : [{ experiment, proposal, articleId }]
  })
  const titles = new Map(view.articles.map(article => [article.id, article.title]))
  const titleOf = (articleId: string | null, videoId?: string) =>
    articleId ? titles.get(articleId) ?? articleId : videoId ? `Video · ${videoId}` : 'Publication package'
  return <>
    <PageHeading title="Exception queue">Publishing and business work that needs your decision.</PageHeading>
    {view.error ? <>
      <p className="error" role="alert">Could not load the exception queue. {view.error.message}</p>
      <QueueSummary/>
    </> : view.loading ? <p role="status">Loading the exception queue…</p> : <>
      <QueueSummary counts={[needsApproval.length + proposals.length, exceptions.length, inProgress.length, published.length]}/>
      {view.articles.length === 0 && view.destinations.length === 0 && <AgentArticleEmpty/>}
      <section id="decisions" aria-labelledby="decision-heading">
        <h2 id="decision-heading">Needs your decision</h2>
        {needsApproval.length + exceptions.length + proposals.length === 0 && <p className="muted">Nothing is waiting for a decision.</p>}
        <div className="card-grid">
          {[...needsApproval, ...exceptions].map(destination => {
            const { item } = destination
            const related = item.article_id ? view.byArticle.get(item.article_id) ?? [] : [destination]
            return <article className={`card exception${failed(destination) ? ' exception-unknown' : ''}`}
              key={item.attempt_id} aria-label={`${titleOf(item.article_id, item.video_id)} · ${destination.name}`}
              tabIndex={0} onKeyDown={draftShortcuts}>
              <div className="row">
                {failed(destination) ? <DestinationBadge destination={destination}/> : <Status tone="warning">Needs approval</Status>}
                <span className="muted">Proposal v{item.proposal_version}</span>
              </div>
              <p className="destination-name">{destination.name}</p>
              <h3>{titleOf(item.article_id, item.video_id)}</h3>
              {!failed(destination) && <p>The agent reopened the saved draft and matched the package’s SHA-256 digest.</p>}
              <DraftDecision destination={destination}/>
              {item.article_id && <Link className="button button-outline" to="/articles/$id" params={{ id: item.article_id }}>View detail</Link>}
              <ManualOverride destinations={related}/>
            </article>
          })}
          {proposals.map(({ experiment, proposal, articleId }) => {
            const title = articleId ? titleOf(articleId) : proposal.content.action
            return <article key={experiment.id} className="card exception"
              aria-label={title} tabIndex={0} onKeyDown={draftShortcuts}>
              <div className="row">
                <Status tone="warning">{articleId ? 'Article package' : 'Business proposal'}</Status>
                <span className="muted">Proposal v{proposal.version}</span>
              </div>
              <h3>{title}</h3>
              <p>{proposal.content.expected_deliverables}</p>
              <p className="muted">{proposal.content.authorization_scope}</p>
              <OwnerChoices choices={proposalChoices(experiment.id, proposal.version, true)}/>
              {articleId ?
                <Link className="button button-outline" to="/articles/$id" params={{ id: articleId }}>View packages</Link> :
                <Link className="button button-outline" to="/experiments" search={{ experiment: experiment.id }}>View proposal</Link>}
            </article>
          })}
        </div>
      </section>
      <section id="activity" aria-labelledby="activity-heading">
        <h2 id="activity-heading">In flight &amp; published</h2>
        <div className="card-grid">
          {([['In flight', inProgress], ['Published', published]] as const).map(([label, entries]) => <div className="card" key={label}>
            <h3>{label}</h3>
            {entries.length === 0 ? <p className="muted">No {label.toLowerCase()} posts yet.</p> :
              <ul className="compact-list">{entries.map(destination => {
                const { item } = destination
                return <li key={item.attempt_id} className="row">
                  {item.article_id ? <Link to="/articles/$id" params={{ id: item.article_id }}>{titleOf(item.article_id)}</Link> :
                    <span>{titleOf(item.article_id, item.video_id)}</span>}
                  <DestinationBadge destination={destination} named/>
                </li>
              })}</ul>}
          </div>)}
        </div>
      </section>
      <section id="performance" aria-labelledby="performance-heading">
        <h2 id="performance-heading">Platform performance</h2>
        <p className="muted">{collectorNote}</p>
        {published.length === 0 && <p className="card">No published posts recorded yet.</p>}
        <div className="card-grid">{published.map(destination => <article className="card" key={destination.item.attempt_id}>
          <h3>{titleOf(destination.item.article_id, destination.item.video_id)}</h3>
          <PostActivity destination={destination}/>
        </article>)}</div>
      </section>
      <section id="replies" className="card"><h2>Unreplied comments</h2><p className="muted">Reply data is unavailable.</p></section>
    </>}
  </>
}
