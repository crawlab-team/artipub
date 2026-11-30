import { Link, useNavigate } from '@tanstack/react-router'
import { Empty, Facts, OwnerChoices, PageHeading, Sources, Status } from '../components/forms'
import { ProposalFacts } from '../components/proposal'
import { Button } from '../components/ui/button'
import { useWorkspace } from '../store'
import type { Opportunity, OpportunityInput } from '../types'

export function OpportunityEvidence({ evidence }: { evidence: OpportunityInput }) {
  return <>
    <Facts items={[
      ['Customer relevance', evidence.customer_relevance], ['Why now', evidence.why_now],
      ['Counterevidence', evidence.counterevidence], ['Unknowns', evidence.unknowns],
      ['Validation action', evidence.validation_action],
    ]}/>
    <Sources sources={evidence.sources}/>
    {evidence.experiment_draft && <details>
      <summary>Proposed experiment draft</summary>
      <ProposalFacts proposal={evidence.experiment_draft}/>
    </details>}
  </>
}

const dispositions = [
  ['Choose', 'choose'], ['Research', 'research'], ['Watch', 'watch'], ['Dismiss', 'dismiss'],
] as const

function OpportunityCard({ opportunity }: { opportunity: Opportunity }) {
  const { workspace, busy, save, latestWorkspace } = useWorkspace()
  const navigate = useNavigate()
  const experiment = workspace.experiments.find(item => item.opportunity_id === opportunity.id)
  async function useDraft() {
    if (await save({ type: 'create_draft_experiment', opportunity_id: opportunity.id, proposal: null })) {
      const created = latestWorkspace().experiments.find(item => item.opportunity_id === opportunity.id)
      if (created) void navigate({ to: '/experiments', search: { experiment: created.id } })
    }
  }
  return <article className="card" id={opportunity.id}>
    <div className="row"><h2>{opportunity.evidence.title}</h2><Status>{opportunity.decisions.length ? opportunity.disposition : 'Needs decision'}</Status></div>
    <OpportunityEvidence evidence={opportunity.evidence}/>
    <div className="inline">
      {experiment ? <Link to="/experiments" search={{ experiment: experiment.id }}>View experiment</Link> :
        opportunity.evidence.experiment_draft && <Button type="button" disabled={busy || !workspace.brief} onClick={() => void useDraft()}>Use draft</Button>}
      <Link to="/handoffs" search={{ attempt: opportunity.attempt_id }}>View source return</Link>
    </div>
    {opportunity.evidence.experiment_draft && !workspace.brief && <p className="muted">The agent must supply a business brief before you can use the draft.</p>}
    <OwnerChoices choices={dispositions.map(([label, disposition]) => ({
      label, disabled: opportunity.disposition === disposition,
      command: note => ({ type: 'decide_opportunity', opportunity_id: opportunity.id, disposition, reason: note || `Founder selected ${label.toLowerCase()} for this opportunity.` }),
    }))}/>
    {opportunity.decisions.length > 0 && <details><summary>Decision history</summary>
      {opportunity.decisions.map((decision, i) => <p key={i}><strong>{decision.disposition}</strong> · {decision.reason}</p>)}
    </details>}
  </article>
}

export function OpportunitiesPage() {
  const { workspace } = useWorkspace()
  const research = workspace.attempts.filter(attempt => attempt.kind === 'research')
  return <>
    <PageHeading title="Opportunities">Review the agent’s findings, sources, and proposed experiments.</PageHeading>
    {workspace.opportunities.length === 0 && <Empty title="No opportunities to review">Research findings appear here when an agent submits its return.</Empty>}
    <div className="card-grid">{workspace.opportunities.map(opportunity => <OpportunityCard key={opportunity.id} opportunity={opportunity}/>)}</div>
    {research.length > 0 && <section className="card">
      <h2>Research tasks</h2>
      <ul className="compact-list">{research.map(attempt => <li key={attempt.id}>
        <Link to="/handoffs" search={{ attempt: attempt.id }}>{attempt.id}</Link>
        {' · '}{attempt.returns.length ? `${attempt.returns.length} returns` : 'Awaiting return'}
        {attempt.returns.map(({ input }) => input.no_opportunity_reason && <p key={input.return_id}>{input.no_opportunity_reason}</p>)}
      </li>)}</ul>
    </section>}
  </>
}
