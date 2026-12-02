import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { useOwnerAuth } from '../lib/owner-auth'
import { externalHttpUrl } from '../lib/utils'
import { showNumber as show } from './kpis'
import type { Destination } from '../lib/publishing-view'

type Account = {
  platform: string
  actor_id: string
  label: string
  handle: string
  followers: number | null
  wow: { followers: number | null } | null
}

type Post = {
  platform: string
  uri: string
  label: string | null
  title: string | null
  url: string
  views: number | null
  likes: number | null
  replies: number | null
  reposts: number | null
  quotes: number | null
}

type PageMetrics = {
  pageviews_day: number | null
  visitors_day: number | null
  pageviews_7d: number | null
  visitors_7d: number | null
}

type PageView = PageMetrics & {
  platform: string
  project_slug: string
  project_name: string
  request_path: string
  window_7d_end: string
  wow: PageMetrics | null
}

export type Attention = { id: string; kind: string; post_url: string }

export type DailyActivity = {
  date: string
  blog_views: number | null
  bluesky_interactions: number | null
  tracked_posts: number | null
}

export type PublicationEvent = {
  id: string
  campaign_id: string
  campaign_slug: string
  post_id: string
  post_slug: string
  title: string
  channel: string
  lang: string
  mode: string
  status: string
  target_url: string | null
  posted_url: string | null
  posted_at: string | null
}

type MonitoringSummary = {
  collected_at: string | null
  accounts: Account[]
  posts: Post[]
  page_views: PageView[]
  attention: Attention[]
  daily_series: DailyActivity[]
  publications: PublicationEvent[]
}

export function useMonitoring() {
  const { session } = useOwnerAuth()
  const query = useQuery<MonitoringSummary>({
    queryKey: session ? ['owner', 'monitoring'] : ['monitoring-locked'],
    queryFn: session ? () => session.request<MonitoringSummary>('/api/monitoring/summary') : undefined,
    enabled: session !== null,
    retry: false,
  })
  return {
    data: session ? query.data : undefined,
    state: !session ? 'locked' : query.isError ? 'error' : query.isPending ? 'loading' :
      query.data?.collected_at ? 'collected' : 'empty',
  } as const
}

export function MonitoringNote({ state }: { state: ReturnType<typeof useMonitoring>['state'] }) {
  switch (state) {
    case 'locked': return <p className="muted">— Monitoring is locked. <Link to="/monitoring">Unlock monitoring</Link></p>
    case 'loading': return <p className="muted" role="status">Loading monitoring…</p>
    case 'error': return <p className="muted">— Could not load monitoring data.</p>
    case 'empty': return <p className="muted">— No monitoring snapshots collected yet.</p>
    case 'collected': return null
  }
}

const platformName = (platform: string) => platform === 'bluesky' ? 'Bluesky' : platform === 'vercel' ? 'Vercel' : platform

export function MonitoringLink({ url, children }: { url: string | null; children: string }) {
  const href = externalHttpUrl(url)
  return href ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a> : null
}

export function PostActivity({ post, destination }: { post?: Post; destination?: Destination }) {
  const platform = destination?.name ?? (post && platformName(post.platform))
  return <div className="result">
    <div className="row"><strong>{platform}</strong>
      <MonitoringLink url={post?.url ?? destination?.item.public_url ?? null}>Open live</MonitoringLink>
    </div>
    <div className="inline metrics">
      <span>Views <strong>{show(post?.views)}</strong></span>
      <span>Likes <strong>{show(post?.likes)}</strong></span>
      <span>Comments / replies <strong>{show(post?.replies)}</strong></span>
      <span>Reposts <strong>{show(post?.reposts)}</strong></span>
      <span>Quotes <strong>{show(post?.quotes)}</strong></span>
    </div>
  </div>
}

function lookupUrl(value: string | null | undefined) {
  const href = externalHttpUrl(value)
  if (!href) return null
  const url = new URL(href)
  url.hash = ''
  return url.href
}

export function monitoringPostMatches(destination: Destination, url: string) {
  const href = lookupUrl(destination.item.public_url)
  return href !== null && href === lookupUrl(url)
}

export function unrepliedComments(summary?: MonitoringSummary) {
  return summary?.attention.filter(item => item.kind === 'unreplied_comment') ?? []
}

export function ReplyAttention({ items, collected }: { items: Attention[]; collected: boolean }) {
  if (!items.length) return <p className="muted">{collected ? 'No unreplied comments in the collected data.' : '—'}</p>
  return <ul className="compact-list">{items.map(item => <li className="row" key={item.id}>
    <span>A comment is awaiting a reply.</span>
    <MonitoringLink url={item.post_url}>Open thread</MonitoringLink>
  </li>)}</ul>
}
