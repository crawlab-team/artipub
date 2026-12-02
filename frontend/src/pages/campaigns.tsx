import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { PageHeading } from '../components/forms'
import { DestinationBadge } from '../components/publishing'
import { Button } from '../components/ui/button'
import {
  campaignAssetPath, campaignPath, campaignRequest, campaignsPath, channels,
  type Campaign, type CampaignChannel, type CampaignItem, type CampaignOverview,
} from '../lib/campaigns-api'
import { OwnerApiError, useOwnerAuth } from '../lib/owner-auth'
import { inFlight, live, usePublishingView } from '../lib/publishing-view'
import { externalHttpUrl, externalHttpsUrl } from '../lib/utils'

const campaignKey = ['campaigns'] as const
const modes = { auto: 'Automated', prefill: 'Browser prefill', pack: 'Pack', manual_only: 'Manual only' }
const statuses = { approved: 'Ready', draft: 'Draft', failed: 'Failed', posted: 'Posted · Tracking' }
const tones = { approved: undefined, draft: undefined, failed: 'error', posted: 'good' }
const browserChannels = new Set<CampaignChannel>(['zhihu', 'juejin', 'xiaohongshu', 'wechat_oa'])
const invalidLiveUrl = 'Campaign links must be HTTPS URLs without credentials'

function quoteShellValue(value: string) {
  return value === '' || /[^A-Za-z0-9_.-]/.test(value)
    ? `'${value.replaceAll("'", "'\"'\"'")}'`
    : value
}

export function CampaignsPage() {
  const [selected, setSelected] = useState<string>()
  const list = useQuery({
    queryKey: campaignKey,
    queryFn: () => campaignRequest<{ campaigns: CampaignOverview[] }>(campaignsPath),
  })
  const campaigns = list.data?.campaigns ?? []
  const id = campaigns.find(campaign => campaign.id === selected)?.id ?? campaigns[0]?.id
  return <>
    <PageHeading title="Campaigns"/>
    {list.isPending && <p role="status">Loading campaigns…</p>}
    {list.isError && <p role="alert" className="error">{list.error.message}</p>}
    {list.isSuccess && !id && <section className="card empty">
      <h2>No campaigns imported yet</h2>
      <p className="muted">Import an approved manifest with <code>kirzner campaign-track import</code>.</p>
    </section>}
    {campaigns.length > 1 && <div className="inline filters" role="group" aria-label="Campaigns">
      {campaigns.map(campaign => <Button key={campaign.id} variant="outline" aria-pressed={campaign.id === id}
        onClick={() => setSelected(campaign.id)}>{campaign.title}</Button>)}
    </div>}
    {id && <CampaignView key={id} id={id}/>}
    <ArticlePublishingStatus/>
  </>
}

function CampaignView({ id }: { id: string }) {
  const [postId, setPostId] = useState<string>()
  const [language, setLanguage] = useState<'EN' | 'ZH'>('EN')
  const [packChannel, setPackChannel] = useState<CampaignChannel>()
  const [liveUrls, setLiveUrls] = useState(() => new Map<string, string>())
  const client = useQueryClient()
  const { session } = useOwnerAuth()
  const detailKey = [...campaignKey, id] as const
  const detail = useQuery({
    queryKey: detailKey,
    queryFn: () => campaignRequest<Campaign>(campaignPath(id)),
  })
  const change = useMutation({
    mutationFn: async ({ post, channel, action, url }: {
      post: string; channel: CampaignChannel; key: string; action: 'mark-posted' | 'reopen'; url?: string
    }) => {
      const path = `${campaignPath(id)}/posts/${encodeURIComponent(post)}/channels/${channel}/${action}`
      const body = action === 'mark-posted' ? (url ? { posted_url: url } : {}) : undefined
      if (!session) return campaignRequest<CampaignItem>(path, 'POST', body)
      try {
        return await session.request<CampaignItem>(path, { method: 'POST', body })
      } catch (error) {
        if (body?.posted_url && error instanceof OwnerApiError && error.status === 422) {
          throw new Error(invalidLiveUrl)
        }
        throw error
      }
    },
    onSuccess: (updated, { key, post, channel, action }) => {
      if (action === 'mark-posted') {
        client.setQueryData<Campaign>(detailKey, current => current && {
          ...current,
          posts: current.posts.map(item => item.id === post ? {
            ...item,
            channels: item.channels.map(previous => previous.channel === channel ? updated : previous),
          } : item),
        })
        setLiveUrls(urls => {
          const next = new Map(urls)
          next.delete(key)
          return next
        })
      }
      return client.invalidateQueries({ queryKey: campaignKey })
    },
  })
  const campaign = detail.data
  if (!campaign) return detail.isError
    ? <p role="alert" className="error">{detail.error.message}</p>
    : <p role="status">Loading campaign…</p>

  const post = campaign.posts.find(post => post.id === postId) ?? campaign.posts[0]
  const pack = post.channels.find(item => item.channel === packChannel)
  const prefillCommand = pack && pack.status !== 'posted' && browserChannels.has(pack.channel)
    ? `kirzner browser prefill --campaign ${quoteShellValue(campaign.slug)} --post ${quoteShellValue(post.slug)} --channel ${quoteShellValue(pack.channel)}`
    : undefined

  function publicationAction(item: CampaignItem, inPack = false) {
    const posted = item.status === 'posted'
    if (!posted && (item.mode === 'auto' || item.status === 'draft')) return null
    const key = JSON.stringify([post.id, item.channel])
    const url = liveUrls.get(key) ?? ''
    const error = inPack === Boolean(pack) && change.isError && change.variables?.key === key
      ? change.error.message : undefined
    const invalid = error === invalidLiveUrl
    const button = <Button variant={posted ? 'outline' : 'default'} disabled={change.isPending}
      onClick={() => change.mutate({
        post: post.id, channel: item.channel, key, action: posted ? 'reopen' : 'mark-posted', url: url.trim(),
      })}>
      {posted ? 'Undo posted' : 'Mark Posted'}
    </Button>
    if (posted && !error) return button
    return <div className="inline campaign-publication">
      {!posted && <label className="field">Live URL (optional)
        <input type="url" inputMode="url" placeholder="https://..." value={url}
          aria-invalid={invalid || undefined}
          disabled={change.isPending && change.variables?.key === key}
          onChange={event => {
            const value = event.target.value
            if (invalid) change.reset()
            setLiveUrls(urls => new Map(urls).set(key, value))
          }}/>
      </label>}
      {button}
      {error && <p role="alert" className="error">{error}</p>}
    </div>
  }

  return <>
    <section className="card campaign-overview" aria-labelledby="campaign-title">
      <h2 id="campaign-title">{campaign.title}</h2>
      {campaign.description && <p className="muted">{campaign.description}</p>}
      <div className="row">
        <span>Published / Tracked</span>
        <strong>{campaign.posts_published} / {campaign.posts_tracked}</strong>
      </div>
      <progress aria-label="Published and tracked posts" value={campaign.posts_published} max={campaign.posts_tracked}/>
      <div className="inline campaign-metrics">
        <span>Avg owner steps / post <strong>{Number(campaign.avg_owner_steps_per_post.toFixed(1))}</strong></span>
        <span>Automated channels <strong>{campaign.automated_channels_count} / {Object.keys(channels).length}</strong></span>
      </div>
    </section>
    <section className="card queue-list" aria-label="Post channels">
      <div className="list-heading">
        <div className="inline filters" role="group" aria-label="Campaign post">
          {campaign.posts.map(candidate => <Button key={candidate.id} variant="outline"
            aria-pressed={candidate.id === post.id} onClick={() => setPostId(candidate.id)}>Post {candidate.seq}</Button>)}
        </div>
        <div className="row campaign-toolbar">
          <div>
            <h2>{post.title}</h2>
            <p className="muted"><time dateTime={post.target_date}>{post.target_date}</time> · {post.owner_steps} owner steps</p>
          </div>
          <div className="inline" role="group" aria-label="Channels by language">
            {(['EN', 'ZH'] as const).map(option => <Button key={option} variant="outline"
              aria-pressed={language === option} onClick={() => setLanguage(option)}>{option}</Button>)}
          </div>
        </div>
      </div>
      <ul className="campaign-channels" role="list">
        {post.channels.filter(item => item.lang === language).map(item => {
          const name = channels[item.channel].name
          return <li className="campaign-line" key={item.channel} aria-label={name}>
            <div><strong>{name}</strong><span className="muted">{modes[item.mode]}</span></div>
            <span className="badge" data-tone={tones[item.status]}>{statuses[item.status]}</span>
            <div className="inline">
              {(item.mode !== 'auto' || (item.status !== 'posted' && browserChannels.has(item.channel))) &&
                <Button variant="outline" onClick={() => setPackChannel(item.channel)}>Handoff Pack</Button>}
              <PostedLink item={item}/>
              {publicationAction(item)}
            </div>
          </li>
        })}
      </ul>
    </section>
    {pack && <HandoffPack campaign={id} item={pack} close={() => setPackChannel(undefined)}
      action={publicationAction(pack, true)} prefillCommand={prefillCommand}/>}
  </>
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
      <Button variant="outline" onClick={() => dialog.current?.close()}>Close</Button>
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
