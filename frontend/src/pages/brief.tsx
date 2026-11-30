import { Empty, Facts, PageHeading, Panel, Sources } from '../components/forms'
import { useWorkspace } from '../store'
import type { Brief } from '../types'

export function BriefFacts({ brief }: { brief: Brief }) {
  return <>
    <Facts items={[
      ['Product', brief.product], ['Target customer', brief.customer],
      ['Verified capabilities', brief.capabilities], ['Current business objective', brief.objective],
      ['Available time', brief.time_budget], ['Available budget', brief.money_budget],
      ['Channels', brief.channels], ['Constraints', brief.constraints],
    ]}/>
    <Sources sources={brief.materials}/>
  </>
}

export function BriefPage() {
  const { workspace } = useWorkspace()
  return <>
    <PageHeading title="Business brief">The product, objective, and limits agents use to prepare work.</PageHeading>
    {workspace.brief ? <Panel title="Current brief"><BriefFacts brief={workspace.brief}/></Panel> :
      <Empty title="No business brief yet">The research agent supplies the brief with <code>save_brief</code>.</Empty>}
    {workspace.brief_history.length > 0 && <details className="card">
      <summary>Previous briefs</summary>
      {[...workspace.brief_history].reverse().map((brief, i) => <div className="block" key={i}><BriefFacts brief={brief}/></div>)}
    </details>}
  </>
}
