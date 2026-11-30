import { Link } from '@tanstack/react-router'
import { Empty, Facts, OwnerChoices, PageHeading, Panel, Status } from '../components/forms'
import { externalHttpUrl } from '../lib/utils'
import { isArticlePackageExperiment } from '../lib/publishing-view'
import { useWorkspace } from '../store'
import type { Experiment } from '../types'

export function ResultCard({ experiment }: { experiment: Experiment }) {
  const { workspace } = useWorkspace()
  const latest = experiment.proposals.at(-1)
  return <Panel title="Actions and observations">
    <p>{isArticlePackageExperiment(experiment) ?
      <Link to="/articles/$id" params={{ id: experiment.id.slice('exp-article-'.length) }}>{latest?.content.action}</Link> :
      <Link to="/experiments" search={{ experiment: experiment.id }}>{latest?.content.action}</Link>}</p>
    {experiment.actions.length === 0 && <p className="muted">No actions reported by the executor yet.</p>}
    {experiment.actions.map(action => {
      const href = externalHttpUrl(action.reference)
      return <article className="result" key={action.id}>
        <div className="inline"><Status tone="info">{action.historical ? 'Historical action' : 'Recorded action'}</Status><span>Proposal v{action.version}</span></div>
        <p>{href ? <a href={href} target="_blank" rel="noopener noreferrer">{action.reference}</a> : <strong>{action.reference}</strong>}</p>
        <p>{action.note}</p>
        <p className="muted">{action.self_prepared ? 'Founder-prepared materials' : 'Accepted agent materials'}
          {action.completed_at && ` · Completed ${new Date(action.completed_at * 1000).toLocaleString()}`}
        </p>
      </article>
    })}
    {experiment.actions.length > 0 && experiment.observations.length === 0 && <p className="muted">No observations reported yet.</p>}
    {experiment.observations.map(observation => {
      const original = experiment.proposals.find(proposal => proposal.version === observation.version)
      const action = experiment.actions.find(action => action.id === observation.action_id)
      const decisions = experiment.next_steps.filter(step => step.observation_id === observation.id)
      const adopted = workspace.adopted_learning.some(entry =>
        entry.experiment_id === experiment.id && entry.observation_id === observation.id)
      return <article className="result" key={observation.id} aria-label={`Observation for proposal v${observation.version}`}>
        <div className="row"><h3>Observation for proposal v{observation.version}</h3><Status>{observation.outcome}</Status></div>
        <Facts items={[
          ['Observed action', action?.reference], ['Evidence', observation.evidence],
          ['Criteria comparison', observation.comparison], ['Proposed learning', observation.learning],
        ]}/>
        {original && <details><summary>Original proposal criteria · v{original.version}</summary>
          <Facts items={[
            ['Observation window', original.content.observation_window], ['Expected deliverables', original.content.expected_deliverables],
            ['Success', original.content.success_criteria], ['Failure', original.content.failure_criteria],
            ['Inconclusive', original.content.inconclusive_criteria],
          ]}/>
        </details>}
        {decisions.map((entry, i) => <p key={i}><strong>Next decision · {entry.choice}</strong> · {entry.reason}</p>)}
        {decisions.length === 0 && <OwnerChoices choices={[
          ...(['Continue', 'Adjust', 'Stop'] as const).map(label => ({
            label, command: (note: string) => ({
              type: 'decide_next', experiment_id: experiment.id, observation_id: observation.id, choice: label.toLowerCase(),
              reason: note || `Founder chose to ${label.toLowerCase()} after reviewing the observation.`,
            }),
          })),
        ]}/>}
        {adopted ? <p><Status tone="good">Learning adopted</Status></p> : <OwnerChoices withNote={false} choices={[{
          label: 'Adopt learning',
          command: () => ({ type: 'adopt_learning', experiment_id: experiment.id, observation_id: observation.id }),
        }]}/>}
      </article>
    })}
  </Panel>
}

export function ResultsPage() {
  const { workspace } = useWorkspace()
  const experiments = [...workspace.experiments].reverse().filter(experiment => experiment.actions.length > 0)
  return <>
    <PageHeading title="Results">Review recorded actions and observations against the original proposal.</PageHeading>
    {experiments.length === 0 ? <Empty title="No experiment results yet">Actions and observations appear when agents submit evidence.</Empty> :
      <div className="card-grid">{experiments.map(experiment => <ResultCard key={experiment.id} experiment={experiment}/>)}</div>}
  </>
}
