import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { diffArrays } from 'diff'
import { PageHeading } from '../components/forms'
import { DestinationBadge } from '../components/publishing'
import { MobileFold } from '../components/subpage-nav'
import { Button } from '../components/ui/button'
import {
  campaignAssetPath, campaignPath, campaignRequest, campaignsPath, channels,
  type Campaign, type CampaignChannel, type CampaignItem, type CampaignOverview,
} from '../lib/campaigns-api'
import { OwnerApiError, useOwnerAuth } from '../lib/owner-auth'
import { readSelection, storeSelection } from '../lib/selection'
import { inFlight, live, usePublishingView } from '../lib/publishing-view'
import { externalHttpUrl, externalHttpsUrl } from '../lib/utils'
import { WorkspaceProvider } from '../store'

const campaignKey = ['campaigns'] as const
const selectionKey = 'kirzner-campaigns-selection'
type CampaignSearch = { campaign?: string; post?: string; channel?: string; view?: 'copy' | 'diff' }

export function validateCampaignSearch(search: Record<string, unknown>): CampaignSearch {
  return {
    campaign: typeof search.campaign === 'string' ? search.campaign : undefined,
    post: typeof search.post === 'string' ? search.post : undefined,
    channel: typeof search.channel === 'string' ? search.channel : undefined,
    view: search.view === 'copy' || search.view === 'diff' ? search.view : undefined,
  }
}

function hasSelection(selection: CampaignSearch) {
  return Object.values(selection).some(value => value !== undefined)
}

function savedSelection(): CampaignSearch {
  try {
    const saved: unknown = JSON.parse(readSelection(selectionKey) ?? 'null')
    return saved && typeof saved === 'object' ? validateCampaignSearch(saved as Record<string, unknown>) : {}
  } catch { return {} }
}

function defaultView(item: CampaignItem) {
  return item.draft_version > 1 && item.status === 'draft' &&
    (item.approved_copy_text ?? item.previous_copy_text) !== null ? 'diff' : 'copy'
}

const modes = { auto: 'Automated', prefill: 'Browser prefill', pack: 'Pack', manual_only: 'Manual only' }
const statuses = { approved: 'Approved', draft: 'Needs review', failed: 'Failed', posted: 'Posted · Tracking' }
const tones = { approved: 'good', draft: undefined, failed: 'error', posted: 'good' }
const browserChannels = new Set<CampaignChannel>(['zhihu', 'juejin', 'xiaohongshu', 'wechat_oa'])
const invalidLiveUrl = 'Campaign links must be HTTPS URLs without credentials'
const holdReasons = ['Timing', 'Wording', 'Waiting on launch', 'Platform gate']
const revisionChips = ['Trim under 280 chars', 'Less hype', 'Add release link']
const wordSegmenter = new Intl.Segmenter(undefined, { granularity: 'word' })

type ReviewAction = { action: 'clear-hold' }
  | { action: 'approve'; body: { draft_version: number } }
  | { action: 'hold'; body: { reason: string } }
  | { action: 'request-revision'; body: { note: string; chips: string[] } }
type PublicationAction = { action: 'reopen' } | { action: 'mark-posted'; body: { posted_url?: string } }
type Change = (ReviewAction | PublicationAction) & { post: string; channel: CampaignChannel }

function reviewLabel(item: CampaignItem) {
  if (item.status !== 'posted') {
    if (item.hold_reason) return `Hold: ${item.hold_reason}`
    if (item.revision_note) return 'Revision requested'
  }
  return statuses[item.status]
}

function ReviewBadge({ item }: { item: CampaignItem }) {
  const tone = item.status !== 'posted' && (item.hold_reason || item.revision_note) ? 'warning' : tones[item.status]
  return <span className="badge" data-tone={tone}>{reviewLabel(item)}</span>
}

function quoteShellValue(value: string) {
  return value === '' || /[^A-Za-z0-9_.-]/.test(value)
    ? `'${value.replaceAll("'", "'\"'\"'")}'`
    : value
}

export function CampaignsPage() {
  const requested = useSearch({ from: '/campaigns' })
  const navigate = useNavigate({ from: '/campaigns' })
  const [saved, setSaved] = useState(savedSelection)
  const fromUrl = hasSelection(requested)
  const selection = fromUrl ? requested : saved
  useEffect(() => {
    if (fromUrl) {
      storeSelection(selectionKey, JSON.stringify(requested))
      setSaved(requested)
    }
  }, [fromUrl, requested])
  useEffect(() => {
    if (!fromUrl && hasSelection(saved)) {
      void navigate({ search: saved, replace: true, resetScroll: false })
    }
  }, [fromUrl, saved, navigate])

  const list = useQuery({
    queryKey: campaignKey,
    queryFn: () => campaignRequest<{ campaigns: CampaignOverview[] }>(campaignsPath),
  })
  const campaigns = list.data?.campaigns ?? []
  const id = campaigns.find(campaign => campaign.id === selection.campaign)?.id ?? campaigns[0]?.id
  const detail = useQuery({
    queryKey: [...campaignKey, id],
    queryFn: () => campaignRequest<Campaign>(campaignPath(id!)),
    enabled: id !== undefined,
    placeholderData: keepPreviousData,
  })
  const campaign = detail.data
  const lastSelection = useRef(selection)
  useEffect(() => {
    if (!detail.isPlaceholderData) lastSelection.current = selection
  }, [detail.isPlaceholderData, selection])
  const shown = detail.isPlaceholderData ? lastSelection.current : selection
  const validCampaign = shown.campaign === undefined || shown.campaign === campaign?.id
  const post = campaign?.posts.find(post => validCampaign && post.id === shown.post) ?? campaign?.posts[0]
  const validPost = validCampaign && (shown.post === undefined || shown.post === post?.id)
  const item = post?.channels.find(item => validPost && item.channel === shown.channel) ?? post?.channels[0]
  const validChannel = validPost && (shown.channel === undefined || shown.channel === item?.channel)
  const view = item && ((validChannel && shown.view) || defaultView(item))
  const nonDefault = Boolean(campaign && (campaign.id !== campaigns[0]?.id || post !== campaign.posts[0] ||
    item !== post?.channels[0] || (item && view !== defaultView(item))))

  function select(next: CampaignSearch) {
    storeSelection(selectionKey, hasSelection(next) ? JSON.stringify(next) : null)
    setSaved(next)
    void navigate({ search: next, replace: true, resetScroll: false })
  }
  const reset = nonDefault && <Button variant="outline" onClick={() => select({})}>Reset</Button>
  const options = campaigns.map(campaign => <option key={campaign.id} value={campaign.id}>{campaign.title}</option>)
  const changeCampaign = (campaign: string) => select(campaign === campaigns[0]?.id ? {} : { campaign })

  return <>
    <PageHeading title="Campaigns" actions={<>
      {list.isPending ? <Button disabled variant="outline" className="mobile-fold mobile-filter-fold mobile-fold-trigger">Campaign</Button> :
      (campaigns.length > 1 || nonDefault) && <MobileFold className="mobile-filter-fold" label={campaigns.length > 1 ? 'Campaign' : 'Selection'}>
        {campaigns.length > 1 && <label className="field">Campaign<select value={id} onChange={event => changeCampaign(event.target.value)}>
          {options}
        </select></label>}
        {reset}
      </MobileFold>}
      {(list.isPending || campaigns.length > 1 || nonDefault) && <div className="inline campaign-selector">
        {(list.isPending || campaigns.length > 1) && <select id="campaign-selector" className="campaign-select" aria-label="Campaign"
          disabled={list.isPending} value={id ?? ''} onChange={event => changeCampaign(event.target.value)}>
          {list.isPending ? <option value="">Campaign</option> : options}
        </select>}
        {reset}
      </div>}
    </>}/>
    {(list.isPending || (id && detail.isPending)) && <section className="card campaign-overview loading-placeholder">
      <p role="status">{list.isPending ? 'Loading campaigns…' : 'Loading campaign…'}</p>
    </section>}
    {list.isError && <p role="alert" className="error">{list.error.message}</p>}
    {list.isSuccess && !id && <section className="card empty loading-placeholder">
      <h2>No campaigns imported yet</h2>
      <p className="muted">Import an approved manifest with <code>kirzner campaign-track import</code>.</p>
    </section>}
    {detail.isError && <p role="alert" className="error">{detail.error.message}</p>}
    {detail.isPlaceholderData && <p role="status" className="sr-only">Loading campaign…</p>}
    {campaign && post && item && view && <div className="campaign-details" inert={detail.isPlaceholderData}>
        <CampaignView key={campaign.id} campaign={campaign} post={post} item={item} view={view}
          setPostId={postId => {
            const nextPost = campaign.posts.find(candidate => candidate.id === postId)
            const channel = nextPost?.channels.find(candidate => candidate.channel === item.channel)?.channel
            select({ campaign: campaign.id, post: postId, channel })
          }}
          setSelectedChannel={channel => select({ campaign: campaign.id, post: post.id, channel })}
          setView={view => select({ campaign: campaign.id, post: post.id, channel: item.channel, view })}/>
    </div>}
    {list.isSuccess && (!id || campaign || detail.isError) && <WorkspaceProvider pending={<></>}><ArticlePublishingStatus/></WorkspaceProvider>}
  </>
}

function CampaignView({ campaign, post, item, view, setPostId, setSelectedChannel, setView }: {
  campaign: Campaign; post: Campaign['posts'][number]; item: CampaignItem; view: 'copy' | 'diff'
  setPostId: (id: string) => void; setSelectedChannel: (channel: CampaignChannel) => void; setView: (view: 'copy' | 'diff') => void
}) {
  const id = campaign.id
  const publicationStatusId = useId()
  const [packChannel, setPackChannel] = useState<CampaignChannel>()
  const [liveUrls, setLiveUrls] = useState(() => new Map<string, string>())
  const client = useQueryClient()
  const { session } = useOwnerAuth()
  const detailKey = [...campaignKey, id] as const
  const change = useMutation({
    mutationFn: async (change: Change) => {
      const { post, channel, action } = change
      const path = `${campaignPath(id)}/posts/${encodeURIComponent(post)}/channels/${channel}/${action}`
      const body = 'body' in change ? change.body : undefined
      if (!session) return campaignRequest<CampaignItem>(path, 'POST', body)
      try {
        return await session.request<CampaignItem>(path, { method: 'POST', body })
      } catch (error) {
        if (change.action === 'mark-posted' && change.body.posted_url &&
            error instanceof OwnerApiError && error.status === 422) {
          throw new Error(invalidLiveUrl)
        }
        if (change.action === 'approve' && error instanceof OwnerApiError && error.status === 409) {
          throw new Error('Channel changed. Review the latest draft before approving.')
        }
        throw error
      }
    },
    onError: (_, { action }) => {
      if (action === 'approve') return client.invalidateQueries({ queryKey: detailKey })
    },
    onSuccess: (updated, { post, channel, action }) => {
      client.setQueryData<Campaign>(detailKey, current => current && {
        ...current,
        posts: current.posts.map(item => item.id === post ? {
          ...item,
          channels: item.channels.map(previous => previous.channel === channel ? updated : previous),
        } : item),
      })
      if (action === 'mark-posted') {
        setLiveUrls(urls => {
          const next = new Map(urls)
          next.delete(JSON.stringify([post, channel]))
          return next
        })
      }
      return client.invalidateQueries({ queryKey: campaignKey })
    },
  })
  const readiness = Object.entries(modes).map(([mode, label]) => ({
    label,
    names: post.channels.filter(item => item.mode === mode).map(item => channels[item.channel].name),
  })).filter(group => group.names.length > 0)
  const statusCounts = new Map<string, number>()
  for (const channel of post.channels) {
    const label = reviewLabel(channel)
    statusCounts.set(label, (statusCounts.get(label) ?? 0) + 1)
  }
  const pack = post.channels.find(item => item.channel === packChannel)
  const prefillCommand = pack && pack.status !== 'posted' && browserChannels.has(pack.channel)
    ? `kirzner browser prefill --campaign ${quoteShellValue(campaign.slug)} --post ${quoteShellValue(post.slug)} --channel ${quoteShellValue(pack.channel)}`
    : undefined

  function publicationAction(item: CampaignItem, inPack = false) {
    const posted = item.status === 'posted'
    if (!posted && (item.mode === 'auto' || item.status === 'draft')) return null
    const key = JSON.stringify([post.id, item.channel])
    const url = liveUrls.get(key) ?? ''
    const action = posted ? 'reopen' : 'mark-posted'
    const error = inPack === Boolean(pack) && change.isError && change.variables?.action === action &&
      change.variables.post === post.id && change.variables.channel === item.channel
      ? change.error.message : undefined
    const invalid = error === invalidLiveUrl
    const statusId = inPack ? `${publicationStatusId}-pack` : publicationStatusId
    const button = <Button variant={posted ? 'outline' : 'default'} disabled={change.isPending}
      aria-describedby={change.isPending ? statusId : undefined}
      onClick={() => {
        const target = { post: post.id, channel: item.channel }
        change.mutate(posted ? { ...target, action: 'reopen' } :
          { ...target, action: 'mark-posted', body: url.trim() ? { posted_url: url.trim() } : {} })
      }}>
      {posted ? 'Undo posted' : 'Mark Posted'}
    </Button>
    if (posted && !error && !change.isPending) return button
    return <div className="inline campaign-publication">
      {!posted && <label className="field">Live URL (optional)
        <input type="url" inputMode="url" placeholder="https://..." value={url}
          aria-invalid={invalid || undefined}
          disabled={change.isPending}
          onChange={event => {
            const value = event.target.value
            if (invalid) change.reset()
            setLiveUrls(urls => new Map(urls).set(key, value))
          }}/>
      </label>}
      {button}
      {change.isPending && <p id={statusId} role="status" className="muted">Saving tracking update…</p>}
      {error && <p role="alert" className="error">{error}</p>}
    </div>
  }

  return <>
    <section className="card campaign-overview" aria-labelledby="campaign-title">
      <h2 id="campaign-title">{campaign.title}</h2>
      {campaign.description && <p className="muted">{campaign.description}</p>}
      <div className="row">
        <span>Published / Tracked</span>
        <strong className="campaign-total">{campaign.posts_published} / {campaign.posts_tracked}</strong>
      </div>
      <progress aria-label="Published and tracked posts" value={campaign.posts_published} max={campaign.posts_tracked}/>
      <div className="inline campaign-metrics">
        <span>Avg owner steps / post <strong>{Number(campaign.avg_owner_steps_per_post.toFixed(1))}</strong></span>
        <span>Automated <strong>{campaign.automated_channels_count}</strong></span>
        <span>Browser prefill <strong>{campaign.prefill_channels_count}</strong></span>
      </div>
    </section>
    <section className="card campaign-post" aria-labelledby="campaign-post-title">
      <div className="row campaign-post-heading">
        <h2 id="campaign-post-title">{post.title}</h2>
        <MobileFold className="mobile-post-fold" label="Post">
          <div className="mobile-fold-options" role="group" aria-label="Campaign post">
            {campaign.posts.map(candidate => <Button key={candidate.id} variant="outline"
              aria-pressed={candidate.id === post.id} onClick={() => setPostId(candidate.id)}>{candidate.slug}</Button>)}
          </div>
        </MobileFold>
      </div>
      <div className="inline campaign-post-list" role="group" aria-label="Campaign post">
        {campaign.posts.map(candidate => <Button key={candidate.id} variant="outline"
          aria-pressed={candidate.id === post.id} onClick={() => setPostId(candidate.id)}>{candidate.slug}</Button>)}
      </div>
      <p className="muted"><time dateTime={post.target_date}>{post.target_date}</time> · {post.owner_steps} owner steps</p>
      <p className="muted">{Array.from(statusCounts, ([label, count]) => `${count} ${label}`).join(' · ')}</p>
      <details className="campaign-readiness">
        <summary>Channel readiness</summary>
        <dl>
          {readiness.map(({ label, names }) => <div key={label}>
            <dt>{label}</dt><dd className="muted">{names.join(' · ')}</dd>
          </div>)}
        </dl>
      </details>
    </section>
    <div className="campaign-workspace">
      <section className="card campaign-channel-list" aria-labelledby="campaign-channels-title">
        <h2 id="campaign-channels-title">Post channels</h2>
        <ul className="campaign-channels" role="list">
          {post.channels.map(candidate => <li key={candidate.channel}>
            <button type="button" aria-pressed={candidate.channel === item.channel}
              onClick={() => setSelectedChannel(candidate.channel)}>
              <strong>{channels[candidate.channel].name}</strong><ReviewBadge item={candidate}/>
            </button>
          </li>)}
        </ul>
      </section>
      <div className="field campaign-channel-picker">
        <label htmlFor="campaign-channel-picker">Post channel</label>
        <select id="campaign-channel-picker" value={item.channel} onChange={event => setSelectedChannel(event.target.value as CampaignChannel)}>
          {post.channels.map(candidate => <option key={candidate.channel} value={candidate.channel}>
            {channels[candidate.channel].name} · {reviewLabel(candidate)}
          </option>)}
        </select>
      </div>
      <ChannelReview key={JSON.stringify([post.id, item.channel, item.draft_version])} campaign={id}
        item={item} pending={change.isPending} diff={view === 'diff'} setView={setView} channelPicker={<MobileFold className="mobile-channel-fold" label="Channel">
          <div className="field"><label htmlFor="campaign-channel-picker-mobile">Post channel</label>
            <select id="campaign-channel-picker-mobile" value={item.channel} onChange={event => setSelectedChannel(event.target.value as CampaignChannel)}>
              {post.channels.map(candidate => <option key={candidate.channel} value={candidate.channel}>
                {channels[candidate.channel].name} · {reviewLabel(candidate)}
              </option>)}
            </select>
          </div>
        </MobileFold>} review={(action, onSuccess) =>
          change.mutate({ ...action, post: post.id, channel: item.channel }, { onSuccess })}
        error={change.isError && change.variables?.post === post.id && change.variables.channel === item.channel &&
          change.variables.action !== 'mark-posted' && change.variables.action !== 'reopen' ? change.error.message : undefined}
        delivery={<>
          <div className="inline">
            {(item.mode !== 'auto' || (item.status !== 'posted' && browserChannels.has(item.channel))) &&
              <Button variant="outline" onClick={() => setPackChannel(item.channel)}>Handoff Pack</Button>}
            <Button asChild variant="outline">
              <a href={channels[item.channel].editor} target="_blank" rel="noopener noreferrer">Open {channels[item.channel].name}</a>
            </Button>
            <PostedLink item={item}/>
          </div>
          {publicationAction(item)}
        </>}/>
    </div>
    {pack && <HandoffPack campaign={id} item={pack} close={() => setPackChannel(undefined)}
      action={publicationAction(pack, true)} prefillCommand={prefillCommand}/>}
  </>
}

function CopyDiff({ saved, copy }: { saved: string | null; copy: string }) {
  if (saved === null || saved === copy) return 'No changes since the saved copy.'
  const words = (text: string) => Array.from(wordSegmenter.segment(text), part => part.segment)
  const diff = diffArrays(words(saved), words(copy), { timeout: 50 })
  if (!diff) return <><del>{saved}</del><ins>{copy}</ins></>
  return diff.map((part, index) => {
    const text = part.value.join('')
    if (part.removed) return <del key={index}>{text}</del>
    if (part.added) return <ins key={index}>{text}</ins>
    return text
  })
}

function ChannelReview({ campaign, item, review, pending, error, delivery, channelPicker, diff, setView }: {
  campaign: string; item: CampaignItem; pending: boolean; error?: string; delivery: ReactNode
  channelPicker?: ReactNode; diff: boolean; setView: (view: 'copy' | 'diff') => void
  review: (action: ReviewAction, onSuccess?: () => void) => void
}) {
  const statusId = useId()
  const approveStatusId = `${statusId}-approve`
  const savingStatusId = `${statusId}-saving`
  const revisionStatusId = `${statusId}-revision`
  const saved = item.approved_copy_text ?? item.previous_copy_text
  const [panel, setPanel] = useState<'hold' | 'revision'>()
  const [chips, setChips] = useState<string[]>([])
  const [note, setNote] = useState('')
  const count = Array.from(item.copy_text).length
  const limit = item.channel === 'bluesky' ? 300 : item.channel === 'x' ? 280 : undefined
  const over = limit !== undefined && count > limit
  const posted = item.status === 'posted'
  const approved = item.status === 'approved'
  const held = Boolean(item.hold_reason)
  const revisionLength = Array.from([...chips, note.trim()].filter(Boolean).join(' · ')).length
  const approveHelp = pending ? 'Saving your review…'
    : held ? 'Clear the hold to enable Approve.'
    : over ? 'Shorten copy to the channel limit (280 chars for X, 300 for Bluesky) to enable Approve.'
    : approved ? 'Already approved — switch to another channel tab or click Ask for revision to change it.'
    : undefined
  const revisionHelp = pending ? 'Sending revision request…'
    : !revisionLength ? 'Choose a suggestion or enter a note to enable sending.'
    : revisionLength > 300 ? 'Use at most 300 characters including suggestions.'
    : undefined
  const deliveryNote = posted ? 'Publication is recorded and tracking is active.'
    : held ? 'Clear the hold before delivery.'
    : over ? 'Request shorter copy before delivery.'
    : item.revision_note ? 'Waiting for a revised draft.'
    : approved ? `Ready for delivery · ${modes[item.mode]}.`
    : 'Approve the draft before delivery.'

  return <section className="card campaign-review" aria-labelledby="campaign-review-title">
    <header className="campaign-review-heading">
      <div className="campaign-review-title-row"><h2 id="campaign-review-title">{channels[item.channel].name} review</h2>
        <div className="campaign-review-controls">{channelPicker}
          <MobileFold className="campaign-copy-view-mobile" label="Copy view">
            <div className="mobile-fold-options" role="group" aria-label="Copy view">
              <Button variant="outline" aria-pressed={!diff} onClick={() => setView('copy')}>View copy</Button>
              <Button variant="outline" aria-pressed={diff} onClick={() => setView('diff')}>Diff vs saved</Button>
            </div>
          </MobileFold>
        </div>
      </div>
      <div className="row"><p className="muted">{modes[item.mode]}</p>
        <div aria-live="polite"><ReviewBadge item={item}/></div>
      </div>
    </header>
    <div className="inline campaign-copy-view-desktop" role="group" aria-label="Copy view">
      <Button variant="outline" aria-pressed={!diff} onClick={() => setView('copy')}>View copy</Button>
      <Button variant="outline" aria-pressed={diff} onClick={() => setView('diff')}>Diff vs saved</Button>
    </div>
    <div className="row">
      <h3 id="campaign-draft">Agent draft{item.draft_version > 1 ? ` · v${item.draft_version}` : ''}</h3>
      <div className="inline campaign-count muted">
        {limit !== undefined ? `${count} / ${limit}` : `${count} characters`}
        {over && <span className="badge" data-tone="warning">Over limit</span>}
      </div>
    </div>
    <p className="campaign-copy">{diff ? <CopyDiff saved={saved} copy={item.copy_text}/> : item.copy_text}</p>
    {item.tags.length > 0 && <ul className="inline campaign-tags" aria-label="Tags">
      {item.tags.map((tag, index) => <li key={index}>{tag}</li>)}
    </ul>}
    {item.assets.length > 0 && <ul className="campaign-images" aria-label="Draft images">
      {item.assets.map((asset, index) => <li key={`${asset.id}-${index}`}>
        <img src={campaignAssetPath(campaign, asset.id)} alt={asset.alt_text || item.alt_text}
          width={asset.width} height={asset.height} loading="lazy"/>
      </li>)}
    </ul>}
    {!posted && <>
      <div className="inline" role="group" aria-label="Review actions">
        <Button disabled={Boolean(approveHelp)} aria-describedby={approveHelp ? approveStatusId : undefined}
          onClick={() => review({ action: 'approve', body: { draft_version: item.draft_version } },
            () => setPanel(undefined))}>Approve</Button>
        {held ? <Button variant="outline" disabled={pending} aria-describedby={pending ? savingStatusId : undefined}
          onClick={() => review({ action: 'clear-hold' })}>Clear hold</Button>
          : <Button variant="outline" disabled={pending} aria-describedby={pending ? savingStatusId : undefined} aria-expanded={panel === 'hold'}
            onClick={() => setPanel(panel === 'hold' ? undefined : 'hold')}>Hold</Button>}
        <Button variant="outline" disabled={pending} aria-describedby={pending ? savingStatusId : undefined} aria-expanded={panel === 'revision'}
          onClick={() => setPanel(panel === 'revision' ? undefined : 'revision')}>Ask for revision</Button>
      </div>
      {approveHelp && <p id={approveStatusId} role="status" className="muted">{approveHelp}</p>}
      {pending && <p id={savingStatusId} role="status" className="muted">Saving…</p>}
      {panel === 'hold' && !held && <div className="inline campaign-review-panel" role="group" aria-label="Hold reason">
        {holdReasons.map(reason => <Button variant="outline" key={reason} disabled={pending} aria-describedby={pending ? savingStatusId : undefined}
          onClick={() => review({ action: 'hold', body: { reason } }, () => setPanel(undefined))}>{reason}</Button>)}
      </div>}
      {panel === 'revision' && <form className="campaign-review-panel" onSubmit={event => {
        event.preventDefault()
        if (revisionHelp) return
        review({ action: 'request-revision', body: { chips, note } }, () => {
          setPanel(undefined)
          setChips([])
          setNote('')
        })
      }}>
        <div className="inline" role="group" aria-label="Revision suggestions">
          {revisionChips.map(chip => <Button type="button" key={chip} variant="outline" disabled={pending}
            aria-describedby={pending ? savingStatusId : undefined}
            aria-pressed={chips.includes(chip)} onClick={() => setChips(current =>
              current.includes(chip) ? current.filter(value => value !== chip) : [...current, chip])}>{chip}</Button>)}
        </div>
        <label className="field">Note to the agent
          <input value={note} onChange={event => setNote(event.target.value)} disabled={pending}/>
        </label>
        <Button type="submit" disabled={Boolean(revisionHelp)}
          aria-describedby={revisionHelp ? revisionStatusId : undefined}>Send to agent</Button>
        {revisionHelp && <p id={revisionStatusId} role="status" className="muted">{revisionHelp}</p>}
      </form>}
      {item.revision_note && <p className="campaign-revision-note"><strong>Revision requested:</strong> {item.revision_note}</p>}
    </>}
    {error && <p role="alert" className="error">{error}</p>}
    <section className="campaign-delivery" aria-labelledby="campaign-delivery-title">
      <h3 id="campaign-delivery-title">Delivery &amp; handoff</h3>
      <p className="muted">{deliveryNote}</p>
      {delivery}
    </section>
  </section>
}

function PostedLink({ item }: { item: CampaignItem }) {
  const url = item.status === 'posted' ? externalHttpUrl(item.posted_url) : null
  return url && <a href={url} target="_blank" rel="noopener noreferrer">Open live</a>
}

function HandoffPack({ campaign, item, close, action, prefillCommand }: {
  campaign: string; item: CampaignItem; close: () => void; action: ReactNode; prefillCommand?: string
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [feedback, setFeedback] = useState('')
  const platform = channels[item.channel]
  const canShareFiles = typeof navigator.share === 'function' && typeof navigator.canShare === 'function'
  const images = useQuery({
    queryKey: ['campaign-share-files', campaign, item.assets.map(asset => asset.id)],
    enabled: canShareFiles && item.assets.length > 0,
    queryFn: ({ signal }) => Promise.all(item.assets.map(async (asset, index) => {
      const response = await fetch(campaignAssetPath(campaign, asset.id), { signal })
      if (!response.ok) throw new Error('Could not prepare images to share.')
      const blob = await response.blob()
      return new File([blob], `${String(index + 1).padStart(2, '0')}-${asset.filename}`, { type: blob.type })
    })),
  })
  const shareData = images.data ? { files: images.data } : null
  const tags = item.tags.join(' ')
  const link = externalHttpsUrl(item.target_url)

  useEffect(() => {
    if (dialog.current && !dialog.current.open) dialog.current.showModal()
  }, [])

  async function copy(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text)
      setFeedback(`${label} copied.`)
    } catch {
      setFeedback(`Could not copy ${label.toLowerCase()}. Select it in the pack to copy it manually.`)
    }
  }

  async function share(data: ShareData) {
    try {
      await navigator.share(data)
    } catch (error) {
      if (!(error instanceof DOMException && error.name === 'AbortError')) {
        setFeedback('Could not share images. Use the download links.')
      }
    }
  }

  return <dialog ref={dialog} className="campaign-pack card" aria-labelledby="campaign-pack-title" onClose={close}>
    <div className="row">
      <h2 id="campaign-pack-title">{platform.name} Handoff Pack</h2>
      <Button variant="outline" onClick={event => {
        if (event.detail > 0) event.currentTarget.blur()
        dialog.current?.close()
      }}>Close</Button>
    </div>
    {item.notes && <p className="muted">{item.notes}</p>}
    {item.copy_text && <pre>{item.copy_text}</pre>}
    {tags && <p>{tags}</p>}
    {link && <p><a href={link} target="_blank" rel="noopener noreferrer">{link}</a></p>}
    <div className="inline">
      {item.copy_text && <Button variant="outline" onClick={() => copy(item.copy_text, 'Copy')}>Copy Copy</Button>}
      {tags && <Button variant="outline" onClick={() => copy(tags, 'Tags')}>Copy Tags</Button>}
      {link && <Button variant="outline" onClick={() => copy(link, 'Link')}>Copy Link</Button>}
    </div>
    {prefillCommand && <>
      <pre><code>{prefillCommand}</code></pre>
      <Button variant="outline" onClick={() => copy(prefillCommand, 'Prefill command')}>Copy prefill command</Button>
    </>}
    {item.assets.length > 0 && <section aria-label="Pack images">
      <div className="row">
        <h3>Images</h3>
        {shareData && navigator.canShare(shareData) && <Button variant="outline" onClick={() => share(shareData)}>
          Save / Share {item.assets.length === 1 ? 'Image' : 'Images'}
        </Button>}
      </div>
      <ol className="campaign-images">
        {item.assets.map((asset, index) => {
          const src = campaignAssetPath(campaign, asset.id)
          return <li key={`${asset.id}-${index}`}>
            <img src={src} width={asset.width} height={asset.height} alt={asset.alt_text || item.alt_text}/>
            <a href={asset.download_url} download={asset.filename}>Download image {index + 1}</a>
          </li>
        })}
      </ol>
    </section>}
    {feedback && <p role="status">{feedback}</p>}
    <div className="inline campaign-pack-actions">
      <Button asChild variant="outline"><a href={platform.editor} target="_blank" rel="noopener noreferrer">Open {platform.name}</a></Button>
      <PostedLink item={item}/>
      {action}
    </div>
  </dialog>
}

function ArticlePublishingStatus() {
  const view = usePublishingView()
  const titles = new Map(view.articles.map(article => [article.id, article.title]))
  const destinations = view.destinations.filter(destination => inFlight(destination) || live(destination))
  if (!destinations.length) return null
  return <section className="card" aria-labelledby="campaign-status">
    <h2 id="campaign-status">Publishing status</h2>
    <ul className="compact-list">
      {destinations.map(destination => {
        const { item } = destination
        const url = externalHttpsUrl(item.public_url)
        const title = item.article_id ? titles.get(item.article_id) ?? item.article_id :
          item.video_id ? 'Video · ' + item.video_id : destination.name
        return <li className="row" key={item.attempt_id}>
          {item.article_id ? <Link to="/articles/$id" params={{ id: item.article_id }}>{title}</Link> : <span>{title}</span>}
          <div className="inline"><DestinationBadge destination={destination} named/>
            {url && <a href={url} target="_blank" rel="noopener noreferrer">Open live</a>}</div>
        </li>
      })}
    </ul>
  </section>
}
