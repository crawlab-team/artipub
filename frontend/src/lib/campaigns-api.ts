export const channels = {
  bluesky: { name: 'Bluesky', editor: 'https://bsky.app/' },
  x: { name: 'X', editor: 'https://x.com/compose/post' },
  linkedin: { name: 'LinkedIn', editor: 'https://www.linkedin.com/feed/' },
  wechat_oa: { name: 'WeChat', editor: 'https://mp.weixin.qq.com/' },
  v2ex: { name: 'V2EX', editor: 'https://www.v2ex.com/new/create' },
  juejin: { name: '掘金', editor: 'https://juejin.cn/editor/drafts/new' },
  zhihu: { name: '知乎', editor: 'https://zhuanlan.zhihu.com/write' },
  xiaohongshu: { name: '小红书', editor: 'https://creator.xiaohongshu.com/publish/publish' },
}

export type CampaignChannel = keyof typeof channels
export type CampaignAsset = {
  id: string; filename: string; width: number; height: number; alt_text: string; download_url: string
}
export type CampaignItem = {
  channel: CampaignChannel
  lang: 'EN' | 'ZH'
  mode: 'auto' | 'prefill' | 'pack' | 'manual_only'
  status: 'draft' | 'approved' | 'posted' | 'failed'
  copy_text: string
  previous_copy_text: string | null
  approved_copy_text: string | null
  draft_version: number
  hold_reason: string | null
  hold_at: string | null
  revision_note: string | null
  revision_requested_at: string | null
  tags: string[]
  target_url: string | null
  alt_text: string
  assets: CampaignAsset[]
  posted_url: string | null
  owner_steps: number
  notes: string
}
type CampaignPost = { id: string; slug: string; seq: number; title: string; target_date: string; owner_steps: number; channels: CampaignItem[] }
export type CampaignOverview = { id: string; title: string }
export type Campaign = CampaignOverview & {
  slug: string
  description: string
  posts_published: number
  posts_tracked: number
  avg_owner_steps_per_post: number
  automated_channels_count: number
  prefill_channels_count: number
  non_manual_channels_count: number
  posts: CampaignPost[]
}

export const campaignsPath = '/api/campaigns'
export const campaignPath = (id: string) => `${campaignsPath}/${encodeURIComponent(id)}`
export const campaignAssetPath = (campaign: string, id: string) => `${campaignPath(campaign)}/assets/${encodeURIComponent(id)}`

export async function campaignRequest<T>(path: string, method = 'GET', body?: object): Promise<T> {
  const response = await fetch(path, {
    method,
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!response.ok) {
    const error = await response.json().catch(() => null) as { error?: string } | null
    throw new Error(error?.error ?? `Campaign request failed (${response.status})`)
  }
  return response.json() as Promise<T>
}
