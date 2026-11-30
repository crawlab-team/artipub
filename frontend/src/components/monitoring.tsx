import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { useOwnerAuth } from '../lib/owner-auth'
import { externalHttpUrl } from '../lib/utils'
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
  wow: PageMetrics | null
}

type Attention = { id: string; kind: string; post_url: string }

type MonitoringSummary = {
  collected_at: string | null
  accounts: Account[]
  posts: Post[]
  page_views: PageView[]
  attention: Attention[]
}

export function useMonitoring() {
  const { session } = useOwnerAuth()
  const query = useQuery<MonitoringSummary>({
    queryKey: ['owner', 'monitoring'],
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
    case 'locked': return <p className="muted">— Monitoring is locked. <Link to="/credentials">Unlock monitoring</Link></p>
    case 'loading': return <p className="muted" role="status">Loading monitoring…</p>
    case 'error': return <p className="muted">— Could not load monitoring data.</p>
    case 'empty': return <p className="muted">— No monitoring snapshots collected yet.</p>
    case 'collected': return null
  }
}

const number = new Intl.NumberFormat()
const delta = new Intl.NumberFormat(undefined, { signDisplay: 'exceptZero' })
const show = (value?: number | null) => value == null ? '—' : number.format(value)
const change = (value?: number | null) => value == null ? '—' : delta.format(value)
const platformName = (platform: string) => platform === 'bluesky' ? 'Bluesky' : platform === 'vercel' ? 'Vercel' : platform

function MonitoringLink({ url, children }: { url: string | null; children: string }) {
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

export function PlatformMetrics({ data }: { data: MonitoringSummary }) {
  return <div className="card-grid">
    {data.accounts.map(account => <article className="card" key={`${account.platform}:${account.actor_id}`}>
      <h3>{platformName(account.platform)} · {account.label}</h3>
      <p className="muted">{account.handle}</p>
      <div className="inline metrics">
        <span>Followers <strong>{show(account.followers)}</strong></span>
        <span>Followers 7d WoW <strong>{change(account.wow?.followers)}</strong></span>
      </div>
    </article>)}
    {data.posts.map(post => <article className="card" key={`${post.platform}:${post.uri}`}>
      <h3>{post.title ?? post.label ?? `${platformName(post.platform)} post`}</h3>
      <PostActivity post={post}/>
    </article>)}
    {data.page_views.map(page => <article className="card" key={`${page.platform}:${page.project_slug}:${page.request_path}`}>
      <h3>{platformName(page.platform)} · {page.project_name}</h3>
      <p><code>{page.request_path}</code></p>
      <div className="inline metrics">
        <span>1d views <strong>{show(page.pageviews_day)}</strong> (WoW {change(page.wow?.pageviews_day)})</span>
        <span>1d visitors <strong>{show(page.visitors_day)}</strong> (WoW {change(page.wow?.visitors_day)})</span>
        <span>7d views <strong>{show(page.pageviews_7d)}</strong> (WoW {change(page.wow?.pageviews_7d)})</span>
        <span>7d visitors <strong>{show(page.visitors_7d)}</strong> (WoW {change(page.wow?.visitors_7d)})</span>
      </div>
    </article>)}
  </div>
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
