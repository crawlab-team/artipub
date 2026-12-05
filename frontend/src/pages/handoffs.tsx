import { useState, type ReactNode } from 'react'
import { Link, useSearch } from '@tanstack/react-router'
import { Empty, JsonDetails, OwnerChoices, PageHeading, Status } from '../components/forms'
import { ProposalFacts } from '../components/proposal'
import { SubpageNav, useDrillTarget, useParentScroll } from '../components/subpage-nav'
import { Icon } from '../components/icons'
import { Button } from '../components/ui/button'
import { externalHttpUrl } from '../lib/utils'
import { useWorkspace } from '../store'
import { BriefFacts } from './brief'
import { OpportunityEvidence } from './opportunities'
import type { Attempt, Deliverable, ProposalInput, Receipt } from '../types'

function Material({ deliverable }: { deliverable: Deliverable }) {
  const [preview, setPreview] = useState<string | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(false)
  const local = /^\/?files\/[a-f0-9]{64}$/.test(deliverable.reference) ? `/${deliverable.reference.replace(/^\//, '')}` : null
  const url = local ?? externalHttpUrl(deliverable.reference)
  const canPreview = local && /^(text\/(plain|markdown|x-markdown)|application\/json)(;|$)/i.test(deliverable.media_type)
  async function showPreview() {
    if (preview !== null) {
      setPreview(null)
      return
    }
    if (!local) return
    setLoading(true)
    setError('')
    try {
      const response = await fetch(local)
      if (!response.ok) throw new Error('Could not open this local file.')
      setPreview(await response.text())
    } catch (error) {
      setError(error instanceof Error ? error.message : 'Could not preview this material.')
    } finally {
      setLoading(false)
    }
  }
  return <div className="material">
    <div className="row">
      {url ? <a href={url} target="_blank" rel="noopener noreferrer">{deliverable.title}</a> : <strong>{deliverable.title}</strong>}
      {canPreview && <Button type="button" variant="outline" disabled={loading} onClick={() => void showPreview()}>
        {loading ? 'Loading…' : preview === null ? 'Preview material' : 'Hide material preview'}
      </Button>}
    </div>
    {deliverable.note && <p>{deliverable.note}</p>}
    {!url && <p>{deliverable.reference}</p>}
    {error && <p role="alert" className="error">{error}</p>}
    {preview !== null && <pre>{preview.slice(0, 20_000)}{preview.length > 20_000 && '\nPreview limited to 20,000 characters.'}</pre>}
  </div>
}

function ReturnCard({ attempt, receipt }: { attempt: Attempt; receipt: Receipt }) {
  const { input } = receipt
  const { workspace } = useWorkspace()
  const [evidence, setEvidence] = useState('')
  const reviews = attempt.reviews.filter(review => review.return_id === input.return_id)
  const reconciliations = attempt.reconciliations.filter(entry => entry.return_id === input.return_id)
  const review = reviews.at(-1)
  const reconciliation = reconciliations.at(-1)
  const scope = { attempt_id: attempt.id, return_id: input.return_id }

  return <article className="result" aria-label={`Agent return ${input.return_id}`}>
    <h3>Agent return</h3>
    <div className="inline">
      <Status>Execution · {input.status}</Status>
      <Status tone={review?.accepted ? 'good' : 'neutral'}>{review ? review.accepted ? 'Materials accepted' : 'Changes requested' : 'Unreviewed'}</Status>
      <Status tone={input.external_effects === 'unknown' && !reconciliation ? 'warning' : 'neutral'}>
        External effects · {reconciliation ? `${reconciliation.external_effects} (reconciled)` : input.external_effects}
      </Status>
    </div>
    <p>{input.summary}</p>
    {input.no_opportunity_reason && <p>{input.no_opportunity_reason}</p>}
    {input.deliverables.map((deliverable, i) => <Material key={i} deliverable={deliverable}/>)}
    {input.opportunities.map((opportunity, i) => <section className="block" key={i}>
      <h4>{opportunity.title}</h4><OpportunityEvidence evidence={opportunity}/>
    </section>)}
    {input.brief_suggestion && <details><summary>Suggested business brief</summary>
      <BriefFacts brief={input.brief_suggestion}/>
      <OwnerChoices withNote={false} choices={[{
        label: 'Use suggested brief', disabled: JSON.stringify(workspace.brief) === JSON.stringify(input.brief_suggestion),
        command: () => ({ type: 'save_brief', brief: input.brief_suggestion }),
      }]}/>
    </details>}
    {input.deliverables.length > 0 && <OwnerChoices choices={[true, false].map(accepted => ({
      label: accepted ? 'Accept materials' : 'Request changes', primary: accepted,
      disabled: review?.accepted === accepted,
      command: note => ({
        type: 'review_return', ...scope, accepted,
        note: note || (accepted ? 'Founder accepted the returned materials.' : 'Founder requested changes to the returned materials.'),
      }),
    }))}/>}
    {input.external_effects === 'unknown' && !reconciliation && <div className="block">
      <h4>Reconcile unknown external effects</h4>
      <p>Keep this effect unknown until you have a read-back result or another direct receipt.</p>
      <details>
        <summary>Add read-back evidence</summary>
        <label className="field">Read-back evidence
          <input value={evidence} onChange={event => setEvidence(event.target.value)} maxLength={500}/>
        </label>
      </details>
      <OwnerChoices withNote={false} choices={[
        { value: 'none', label: 'Confirm no effect' },
        { value: 'confirmed', label: 'Confirm effect' },
      ].map(effect => ({
        label: effect.label,
        disabled: !evidence.trim(),
        command: () => ({
          type: 'reconcile_effects', ...scope, external_effects: effect.value,
          evidence: evidence.trim(),
        }),
      }))}/>
    </div>}
    {(reviews.length > 0 || reconciliations.length > 0) && <details><summary>Review and reconciliation history</summary>
      {reviews.map((entry, i) => <p key={i}>{entry.accepted ? 'Accepted' : 'Changes requested'} · {entry.note}</p>)}
      {reconciliations.map((entry, i) => <p key={i}>Reconciled as {entry.external_effects} · {entry.evidence}</p>)}
    </details>}
    <details><summary>Original agent return</summary><p>Return <code>{input.return_id}</code> · SHA-256 <code>{receipt.digest}</code></p><pre>{receipt.original_text}</pre></details>
  </article>
}

export function AttemptCard({ attempt, target = false, linkTitle }: {
  attempt: Attempt; target?: boolean; linkTitle?: (title: string) => ReactNode
}) {
  const { workspace } = useWorkspace()
  const snapshot = attempt.snapshot as { proposal?: { content?: ProposalInput } } | null
  const articleId = attempt.publish_package?.article_id
  const title = attempt.kind === 'publish_package' ? 'Publication package' :
    attempt.kind === 'research' ? 'Opportunity research task' : 'Experiment preparation task'
  const conflicts = workspace.return_conflicts.filter(conflict => conflict.attempt_id === attempt.id)
  return <article className={target ? "card drill-target" : "card"} id={attempt.id}>
    <div className="row">
      <h3>{linkTitle ? linkTitle(title) : title}</h3>
      {attempt.proposal_version !== null && <Status>Proposal v{attempt.proposal_version}</Status>}
    </div>
    <p className="muted">{attempt.id}{attempt.experiment_id && ` · ${attempt.experiment_id}`}</p>
    {attempt.kind === 'publish_package' ? <>
      <p>{attempt.publish_package?.platform}</p>
      {articleId && <Link to="/articles/$id" params={{ id: articleId }}>View platform results</Link>}
    </> : <>
      <div className="inline">
        <Status>{attempt.returns.length > 0 ? `${attempt.returns.length} returns` : 'Awaiting return'}</Status>
        <a href={`/api/handoffs/${encodeURIComponent(attempt.id)}`}>Download task brief</a>
        <a href={`/api/handoffs/${encodeURIComponent(attempt.id)}/continuation`}>Download continuation brief</a>
      </div>
      <details><summary>Original task brief</summary><pre>{attempt.brief_markdown}</pre></details>
    </>}
    {snapshot?.proposal?.content && <details><summary>Original proposal criteria</summary><ProposalFacts proposal={snapshot.proposal.content}/></details>}
    {attempt.returns.map(receipt => <ReturnCard key={receipt.input.return_id} attempt={attempt} receipt={receipt}/>)}
    {conflicts.length > 0 && <div className="block">
      <h4>Conflicting returns</h4><p>The original return remains effective. Corrected content needs a new return ID.</p>
      {conflicts.map((conflict, i) => <details key={i}><summary>Conflicting content · {conflict.return_id}</summary><pre>{conflict.original_text}</pre></details>)}
    </div>}
    <JsonDetails title="Preserved input snapshot" value={attempt.snapshot}/>
    {attempt.execution_refs.length > 0 && <JsonDetails title="Execution references" value={attempt.execution_refs}/>}
  </article>
}

export function HandoffsPage() {
  const { workspace } = useWorkspace()
  const requested = useSearch({ from: '/handoffs', select: search => search.attempt })
  const attempts = [...workspace.attempts].reverse()
  const selected = attempts.find(attempt => attempt.id === requested)
  const parentScroll = useParentScroll('/handoffs', requested === undefined)
  useDrillTarget(selected?.id)
  const attemptLabel = selected ? selected.kind === 'publish_package' ? 'Publication package' :
    selected.kind === 'research' ? 'Opportunity research task' : 'Experiment preparation task' : ''
  return <>
    {requested && selected && <SubpageNav
      back={<Link to="/handoffs" search={{}} onClick={parentScroll.restoreFromLink} className="button back-button subpage-back"><Icon name="arrow"/> Back to Handoffs</Link>}
      breadcrumb={<><li><Link to="/handoffs" search={{}} onClick={parentScroll.restoreFromLink}>Handoffs</Link></li>
        <li><Link to="/handoffs" search={{ attempt: selected.id }} aria-current="page">{attemptLabel}</Link></li></>}
    />}
    <PageHeading title="Handoffs">Review original task briefs, agent returns, and external effects.</PageHeading>
    {requested && !selected && <p role="status">This item was resolved</p>}
    {attempts.length === 0 ? <Empty title="No handoffs yet">Agent research and preparation tasks appear here as they are created.</Empty> :
      <div className="card-grid">{attempts.map(attempt => <AttemptCard key={attempt.id} attempt={attempt} target={attempt === selected}
        linkTitle={requested === undefined ? title => <Link to="/handoffs" search={{ attempt: attempt.id }}
          state={parentScroll.detailState} onClick={parentScroll.saveFromLink}>{title}</Link> : undefined}/>)}</div>}
  </>
}
