import { useEffect, useState } from 'react'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { Empty, OwnerChoices, PageHeading, Status, type OwnerChoice } from '../components/forms'
import { ProposalFacts } from '../components/proposal'
import { MobileFold, SubpageNav, useDrillTarget } from '../components/subpage-nav'
import { readSelection, storeSelection } from '../lib/selection'
import { Button } from '../components/ui/button'
import { Icon } from '../components/icons'
import { AttemptCard } from './handoffs'
import { ResultCard } from './results'
import { useWorkspace } from '../store'
import { isArticlePackageExperiment } from '../lib/publishing-view'
import type { Experiment } from '../types'

export function proposalChoices(experimentId: string, version: number, shortcuts = false): OwnerChoice[] {
  return [true, false].map(approved => ({
    label: approved ? 'Approve' : 'Decline',
    primary: approved,
    shortcut: shortcuts ? approved ? 'a' : 'h' : undefined,
    command: note => ({
      type: 'decide_proposal', experiment_id: experimentId, version, approved,
      reason: note || `Founder ${approved ? 'approved' : 'declined'} proposal v${version}.`,
    }),
  }))
}

function ExperimentOverview({ experiment, target }: { experiment: Experiment; target: boolean }) {
  const { workspace } = useWorkspace()
  const current = experiment.proposals.at(-1)!
  const decision = experiment.decisions.filter(item => item.version === current.version).at(-1)
  const source = workspace.opportunities.find(opportunity => opportunity.id === experiment.opportunity_id)
  const attempts = workspace.attempts.filter(attempt => attempt.experiment_id === experiment.id || attempt.id === source?.attempt_id)
  return <>
    <section className={target ? "card drill-target" : "card"} id={target ? experiment.id : undefined} aria-label={current.content.action}>
      <h2>{current.content.action}</h2>
      <div className="inline"><Status tone={decision?.approved ? 'good' : 'warning'}>
        {decision ? decision.approved ? 'Approved' : 'Declined' : 'Needs your decision'}</Status>
        <span className="muted">Proposal v{current.version}</span></div>
      {source && <p>Source opportunity · <Link to="/opportunities" hash={source.id}>{source.evidence.title}</Link></p>}
      <ProposalFacts proposal={current.content}/>
      {decision && <p>{decision.reason}</p>}
      <OwnerChoices choices={proposalChoices(experiment.id, current.version).map(choice => ({
        ...choice, disabled: decision !== undefined && Boolean(choice.primary) === decision.approved,
      }))}/>
      {experiment.decisions.length > 0 && <details><summary>Decision history</summary>
        {experiment.decisions.map((entry, i) => <p key={i}><strong>Proposal v{entry.version} · {entry.approved ? 'Approved' : 'Declined'}</strong> · {entry.reason}</p>)}
      </details>}
      {experiment.proposals.slice(0, -1).map(proposal => <details key={proposal.version}>
        <summary>Original proposal v{proposal.version}</summary><ProposalFacts proposal={proposal.content}/>
      </details>)}
    </section>
    {attempts.length > 0 && <section aria-labelledby="linked-handoffs"><h2 id="linked-handoffs">Linked handoffs and returns</h2>
      <div className="card-grid">{attempts.map(attempt => <AttemptCard key={attempt.id} attempt={attempt}/>)}</div>
    </section>}
    <ResultCard experiment={experiment}/>
  </>
}

export function ExperimentsPage() {
  const { workspace } = useWorkspace()
  const requested = useSearch({ from: '/experiments', select: search => search.experiment })
  const navigate = useNavigate({ from: '/experiments' })
  const experiments = workspace.experiments.filter(experiment => !isArticlePackageExperiment(experiment)).reverse()
  const selectionKey = `kirzner:selected-experiment:${workspace.id}`
  const [saved, setSaved] = useState(() => readSelection(selectionKey))
  const selected = experiments.find(experiment => experiment.id === requested) ??
    experiments.find(experiment => experiment.id === saved) ??
    experiments[0]
  const selectedId = selected?.id
  const target = requested !== undefined && selectedId === requested
  useDrillTarget(target ? selectedId : undefined)
  useEffect(() => {
    if (target && selectedId) {
      storeSelection(selectionKey, selectedId)
      setSaved(selectedId)
    }
  }, [selectionKey, selectedId, target])
  const reset = selectedId !== experiments[0]?.id && <Button variant="outline" onClick={() => {
    storeSelection(selectionKey, null)
    setSaved(null)
    void navigate({ search: {}, replace: true, resetScroll: false })
  }}>Reset</Button>
  const selector = <label className="field">Select experiment
    <select value={selectedId} onChange={event => void navigate({ search: { experiment: event.target.value } })}>
      {experiments.map(experiment => <option key={experiment.id} value={experiment.id}>
        {experiment.proposals.at(-1)?.content.action} · {experiment.id}
      </option>)}
    </select>
  </label>

  return <>
    {requested && selected?.id === requested && <SubpageNav
      back={<Link to="/experiments" search={{}} className="button back-button subpage-back"><Icon name="arrow"/> Back to Experiments</Link>}
      breadcrumb={<><li><Link to="/experiments" search={{}}>Experiments</Link></li>
        <li><Link to="/experiments" search={{ experiment: selected.id }} aria-current="page">{selected.proposals.at(-1)?.content.action ?? selected.id}</Link></li></>}
    />}
    <PageHeading title="Experiments" actions={selected && <MobileFold className="mobile-filter-fold" label="Switch">
      {selector}{reset}
    </MobileFold>}>Review agent proposals and decisions for each version.</PageHeading>
    {requested && !target && <p role="status">This item was resolved</p>}
    {!selected ? <Empty title="No experiments yet">Agents can submit a proposal, or you can use a draft from Opportunities.</Empty> : <>
      <div className="inline experiment-selector">{selector}{reset}</div>
      <ExperimentOverview key={selected.id} experiment={selected} target={target}/>
    </>}
  </>
}
