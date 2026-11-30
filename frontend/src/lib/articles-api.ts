import type { Action } from '../types'

type ArticleInput = {
  title: string
  summary: string | null
  body_markdown: string
  tags: string[]
  category: string | null
  cover: string | null
}

export type Article = ArticleInput & {
  id: string
  created_at: string
  updated_at: string
}

export type PlatformMode = 'supervised_draft' | 'manual_only'

export type Platform = {
  id: string
  name: string
  editor_url: string | null
  content_kind: 'article' | 'video'
  supervised_draft: boolean
  mode: PlatformMode
  notes: string
}

export type ArticleBundle = {
  article_id: string
  platform: string
  attempt_id: string
  proposal_version: number
  package_digest: string
  manifest: { title: string }
  article_md: string
  checklist_md: string
}

export type PublishState = 'packaged' | 'prepared_in_editor' | 'verified_draft' | 'unknown' | 'reconciled' | 'confirmed_public'

export type PublishStatusItem = {
  attempt_id: string
  experiment_id: string | null
  platform: string | null
  article_id: string | null
  video_id?: string
  proposal_version: number | null
  current_proposal_version: number | null
  stale: boolean
  package_digest: string | null
  state: PublishState
  unresolved_unknown: boolean
  event_count: number
  draft_id: string | null
  draft_url: string | null
  public_url: string | null
}

type PublicationInput = {
  experiment_id: string
  version: number
  package_digest: string
  url: string
}

async function request<T>(path: string, method = 'GET', data?: PublicationInput): Promise<T> {
  const response = await fetch(path, {
    method,
    ...(data !== undefined && {
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(data),
    }),
  })
  if (!response.ok) {
    const body = await response.json().catch(() => null) as { error?: string } | null
    throw new Error(body?.error ?? `Request failed (${response.status} ${response.statusText})`)
  }
  return response.json() as Promise<T>
}

const articlesPath = '/api/articles'
const articlePath = (id: string) => `${articlesPath}/${encodeURIComponent(id)}`

export const listArticles = () => request<{ articles: Article[] }>(articlesPath)
export const listPlatforms = () => request<{ platforms: Platform[] }>('/api/platforms?content_kind=all')
export const getArticlePackage = (id: string, platform: string, attempt: string) =>
  request<ArticleBundle>(`${articlePath(id)}/packages/${encodeURIComponent(platform)}?attempt=${encodeURIComponent(attempt)}`)
export const getPublishStatus = () => request<{ workspace_revision: number; items: PublishStatusItem[] }>('/api/publish/status')
export const recordPublication = (input: PublicationInput) => request<{ action: Action; workspace_revision: number }>('/api/publish/record', 'POST', input)
