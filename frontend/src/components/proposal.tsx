import type { ProposalInput } from '../types'
import { Facts } from './forms'

const proposalFields: [keyof ProposalInput, string][] = [
  ['audience', 'Target audience'],
  ['action', 'Proposed action'],
  ['expected_deliverables', 'Expected deliverables'],
  ['observation_window', 'Observation window'],
  ['success_criteria', 'Success criteria'],
  ['failure_criteria', 'Failure criteria'],
  ['inconclusive_criteria', 'Inconclusive criteria'],
  ['resource_limits', 'Resource limits'],
  ['authorization_scope', 'Preparation authorization scope'],
]

export function ProposalFacts({ proposal }: { proposal: ProposalInput }) {
  return <Facts items={proposalFields.map(([key, label]) => [label, proposal[key]])}/>
}
