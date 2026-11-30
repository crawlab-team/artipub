import { useId, useState, type KeyboardEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Button } from './ui/button'
import { MarkdownPreview } from './markdown-preview'
import { Facts, OwnerChoices, Status } from './forms'
import { recordPublication } from '../lib/articles-api'
import { bundleQuery } from '../lib/publishing-queries'
import {
  canRecordPublication, canReviewDraft, destinationStatus, draftReview, failed,
  type Destination,
} from '../lib/publishing-view'
import { externalHttpUrl, externalHttpsUrl } from '../lib/utils'
import { useWorkspace } from '../store'
import type { DraftReviewChoice } from '../types'

export const collectorNote = 'Daily metrics and reply triage will start when the encrypted credential store and monitoring collector ship.'

export function AgentArticleEmpty() {
  return <div className="card empty">
    <h2>No articles or drafts yet</h2>
    <p>Agents create articles with <code>POST /api/articles</code>. Operators trigger article packaging through the API or use <code>kirzner publish package</code> with an approved experiment. Draft evidence appears here as agents report it.</p>
  </div>
}

export function DestinationBadge({ destination, named = false }: { destination: Destination; named?: boolean }) {
  const [label, tone] = destinationStatus(destination)
  return <Status tone={tone}>{named && `${destination.name} · `}{label}</Status>
}

export function draftShortcuts(event: KeyboardEvent<HTMLElement>) {
  if (event.defaultPrevented || event.repeat || event.nativeEvent.isComposing ||
    event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  if (event.target instanceof HTMLElement && event.target.closest('input, select, textarea, [contenteditable]')) return
  const key = event.key.toLowerCase()
  if (!['a', 'h', 'o'].includes(key)) return
  const control = event.currentTarget.querySelector<HTMLElement>(`[data-shortcut="${key}"]:not(:disabled)`)
  if (control) {
    event.preventDefault()
    control.click()
  }
}

const reviewLabels: Record<DraftReviewChoice, string> = {
  approve: 'Draft approved',
  hold: 'Draft on hold',
  request_changes: 'Changes requested',
  request_readback: 'Read-back requested',
}

export function OpenDraft({ destination, shortcut = false }: { destination: Destination; shortcut?: boolean }) {
  const href = externalHttpUrl(destination.item.draft_url)
  return href && <Button asChild variant="outline">
    <a href={href} target="_blank" rel="noopener noreferrer" data-shortcut={shortcut ? 'o' : undefined}
      aria-keyshortcuts={shortcut ? 'O' : undefined}>Open draft {shortcut && <kbd>O</kbd>}</a>
  </Button>
}

export function DraftDecision({ destination }: { destination: Destination }) {
  const { attempt, item } = destination
  const { busy, save } = useWorkspace()
  const [note, setNote] = useState('')
  const event = attempt?.supervised_draft_history?.at(-1)
  if (!event) return null
  const command = (choice: DraftReviewChoice, note: string) =>
    ({ type: 'review_draft', attempt_id: item.attempt_id, event_id: event.id, choice, note })
  const receipt = draftReview(destination)
  const unknown = failed(destination)
  return <>
    {receipt && <p className="muted"><strong>{reviewLabels[receipt.choice]}</strong>{receipt.note && <> · {receipt.note}</>}</p>}
    {unknown && <>
      {event.note && <p>{event.note}</p>}
      <p>Ask the agent to reopen the existing draft and report what it finds. Keep this attempt blocked until the agent reconciles it with read-back evidence.</p>
      <OwnerChoices withNote={false} choices={[{
        label: 'Request read-back', disabled: receipt?.choice === 'request_readback', command: () => command('request_readback', ''),
      }]}/>
    </>}
    {canReviewDraft(destination) && <>
      <div className="inline">
        <OwnerChoices withNote={false} choices={[
          { label: 'Approve', shortcut: 'a', primary: true, disabled: receipt?.choice === 'approve', command: () => command('approve', '') },
          { label: 'Hold', shortcut: 'h', disabled: receipt?.choice === 'hold', command: () => command('hold', '') },
        ]}/>
        <OpenDraft destination={destination} shortcut/>
      </div>
      <details className="disclosure">
        <summary>Ask agent to change…</summary>
        <label className="field">Optional change note<input maxLength={180} value={note} onChange={event => setNote(event.target.value)}/></label>
        <Button type="button" variant="outline" disabled={busy}
          onClick={async () => { if (await save(command('request_changes', note.trim()))) setNote('') }}>Request changes</Button>
      </details>
    </>}
  </>
}

function hasBrowserPackage(destination: Destination) {
  return destination.current && destination.item.article_id &&
    destination.item.experiment_id === `exp-article-${destination.item.article_id}`
}

function V2exCopy({ destination }: { destination: Destination }) {
  const { item } = destination
  const [feedback, setFeedback] = useState('')
  const browserPackage = hasBrowserPackage(destination)
  const bundle = useQuery({
    ...bundleQuery(item.article_id!, 'v2ex', item.attempt_id, item.package_digest),
    enabled: Boolean(browserPackage),
  })
  async function copy() {
    if (!bundle.data) return
    try {
      await navigator.clipboard.writeText(`${bundle.data.manifest.title}\n\n${bundle.data.article_md}`)
      setFeedback('Prepared V2EX text copied.')
    } catch {
      setFeedback('Clipboard unavailable. Open the prepared text and copy it.')
    }
  }
  return <div>
    <h4>V2EX · Manual only</h4>
    <p>Copy the prepared text, paste it in V2EX, and submit it there.</p>
    {(!browserPackage || bundle.isError) && <p className="muted">The saved package is unavailable here. Use the agent’s exported <code>article.md</code>.</p>}
    <div className="inline">
      <Button type="button" variant="outline" disabled={!bundle.data} onClick={() => void copy()}>Copy V2EX text</Button>
      <a href="https://www.v2ex.com/write" target="_blank" rel="noopener noreferrer">Open V2EX editor</a>
    </div>
    {feedback && <p role="status">{feedback}</p>}
    {bundle.data && <details><summary>Prepared V2EX text</summary><pre>{bundle.data.manifest.title}{'\n\n'}{bundle.data.article_md}</pre></details>}
  </div>
}

export function ManualOverride({ destinations, preferred }: { destinations: Destination[]; preferred?: string }) {
  const [open, setOpen] = useState(false)
  const available = destinations.filter(canRecordPublication)
  const v2ex = destinations.find(destination => destination.current && destination.item.platform === 'v2ex')
  if (!open && !available.length && !v2ex) return null
  return <details className="disclosure" onToggle={event => setOpen(event.currentTarget.open)}>
    <summary>Manual override</summary>
    {open && <div className="drawer">
      {v2ex && <V2exCopy destination={v2ex}/>}
      <PublicationForm destinations={available} preferred={preferred ?? v2ex?.item.attempt_id}/>
    </div>}
  </details>
}

function PublicationForm({ destinations, preferred }: { destinations: Destination[]; preferred?: string }) {
  const selectId = useId()
  const [entry, setEntry] = useState(() => ({
    attemptId: destinations.find(destination => destination.item.attempt_id === preferred)?.item.attempt_id ??
      destinations[0]?.item.attempt_id ?? '',
    url: '',
  }))
  const client = useQueryClient()
  const { busy } = useWorkspace()
  const destination = destinations.find(destination => destination.item.attempt_id === entry.attemptId)
  if (entry.attemptId && !destination) {
    // Discard the entry as soon as its package stops being a valid target.
    setEntry({ attemptId: '', url: '' })
  }
  const record = useMutation({
    mutationFn: async ({ item, url }: { item: Destination['item']; url: string }) => {
      const publicUrl = externalHttpsUrl(url.trim())
      if (!publicUrl) throw new Error('Enter an absolute HTTPS URL.')
      return recordPublication({
        experiment_id: item.experiment_id!, version: item.proposal_version!,
        package_digest: item.package_digest!, url: publicUrl,
      })
    },
    onSuccess: async () => {
      setEntry({ attemptId: '', url: '' })
      await Promise.all([
        client.invalidateQueries({ queryKey: ['workspace'] }),
        client.invalidateQueries({ queryKey: ['publish-status'] }),
      ])
    },
  })
  return <form onSubmit={event => {
    event.preventDefault()
    if (destination && !busy && !record.isPending) record.mutate({ item: destination.item, url: entry.url })
  }}>
    <div className="field">
      <label htmlFor={selectId}>Platform to record</label>
      <select id={selectId} value={destination ? entry.attemptId : ''} disabled={record.isPending || !destinations.length} onChange={event => {
        setEntry({ attemptId: event.target.value, url: '' })
        record.reset()
      }}>
        <option value="" disabled>Choose a package</option>
        {destinations.map(({ item, name }) => <option key={item.attempt_id} value={item.attempt_id}>{name} · proposal v{item.proposal_version}</option>)}
      </select>
    </div>
    {!destination && <p role="status" className="muted">
      {record.isSuccess ? 'Publication recorded.' : destinations.length ?
        'The previous target is unavailable. Select an available package before recording a URL.' : 'No packages are available for manual recording.'}
    </p>}
    <label className="field">Live HTTPS URL after manual publication
      <input type="url" required placeholder="https://" disabled={!destination || record.isPending}
        value={destination ? entry.url : ''} onChange={event => setEntry({ ...entry, url: event.target.value })}/>
    </label>
    <Button type="submit" disabled={!destination || busy || record.isPending}>Record as published</Button>
    {record.error && <p role="alert" className="error">{record.error.message}</p>}
  </form>
}

function BundleEvidence({ destination }: { destination: Destination }) {
  const { item } = destination
  const query = useQuery({
    ...bundleQuery(item.article_id ?? '', item.platform ?? '', item.attempt_id, item.package_digest),
    enabled: Boolean(hasBrowserPackage(destination) && item.platform),
  })
  if (!hasBrowserPackage(destination) || !item.platform) return <p className="muted">Checklist and adapted content are in the agent’s exported package.</p>
  if (query.isPending) return <p role="status">Loading package checklist…</p>
  if (query.isError) return <p role="alert">{query.error.message}</p>
  return <>
    <MarkdownPreview markdown={query.data.checklist_md} label={`${destination.name} publishing checklist`}/>
    <details><summary>Preview exact packaged content</summary>
      <MarkdownPreview markdown={query.data.article_md} label={`${destination.name} packaged preview`}/>
    </details>
  </>
}

export function PlatformResult({ destination }: { destination: Destination }) {
  const { item, attempt, name } = destination
  const [showEvidence, setShowEvidence] = useState(false)
  const verification = attempt?.supervised_draft_history?.filter(event => event.state === 'verified_draft').at(-1)
  const draftUrl = externalHttpUrl(item.draft_url ?? verification?.draft_url)
  const publicUrl = externalHttpsUrl(item.public_url)
  const hasMatch = Boolean(verification && verification.readback_evidence === item.package_digest)
  return <article className="result" aria-label={name} data-state={item.state}>
    <div className="inline">
      <h4>{name}</h4><DestinationBadge destination={destination}/>
      {item.proposal_version !== null && <span className="muted">Proposal v{item.proposal_version}</span>}
      {!destination.current && <span className="muted">Earlier package</span>}
    </div>
    {verification && <Facts items={[
      ['Saved draft ID', <code>{verification.draft_id}</code>],
      ['Read-back SHA-256', hasMatch ? <Status tone="good">Digest match</Status> : <Status tone="warning">Match unavailable</Status>],
      ['Evidence', verification.evidence_kind === 'synthetic' ? 'Synthetic' : 'Operator live'],
    ]}/>}
    {verification?.note && <p>{verification.note}</p>}
    <div className="inline">
      {draftUrl && <a href={draftUrl} target="_blank" rel="noopener noreferrer">Draft URL</a>}
      {publicUrl && <a href={publicUrl} target="_blank" rel="noopener noreferrer">Live URL · confirmed_public</a>}
    </div>
    <details onToggle={event => setShowEvidence(event.currentTarget.open)}>
      <summary>Publishing checklist and evidence</summary>
      {showEvidence && <BundleEvidence destination={destination}/>}
      <Facts items={[
        ['Attempt', <code>{item.attempt_id}</code>],
        ['Package SHA-256', <code>{item.package_digest}</code>],
      ]}/>
      {attempt?.supervised_draft_history?.map(event => <p key={event.id}>
        <strong>{event.reconciliation_of ? 'Reconciled' : event.state.replaceAll('_', ' ')}</strong>
        {' · '}{event.evidence_kind === 'synthetic' ? 'Synthetic' : 'Operator live'}
        {event.note && <> · {event.note}</>}
        {event.reconciliation_of && event.readback_evidence && <> · {event.readback_evidence}</>}
      </p>)}
      {destination.reviews.map((review, i) => <p key={i}>
        <strong>{reviewLabels[review.choice]}</strong>{review.note && <> · {review.note}</>}
      </p>)}
    </details>
  </article>
}

export function PostActivity({ destination }: { destination: Destination }) {
  const href = externalHttpsUrl(destination.item.public_url)
  return <div className="result">
    <div className="row"><strong>{destination.name}</strong>{href && <a href={href} target="_blank" rel="noopener noreferrer">Open live</a>}</div>
    <div className="inline metrics">{['Views', 'Likes', 'Comments', 'Reposts', 'Account follower delta'].map(metric =>
      <span key={metric}>{metric} <strong>—</strong></span>)}</div>
  </div>
}
