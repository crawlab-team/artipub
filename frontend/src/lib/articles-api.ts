import type { Action } from '../types'

export type ArticleInput = {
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
  supervised_draft: boolean
  mode: PlatformMode
  notes: string
}

export type PackagedPlatform = {
  platform: string
  attempt_id: string
  package_digest: string
  supervised_draft: boolean
  editor_url: string | null
  files: string[]
}

type PackageResult = {
  article_id: string
  experiment_id: string
  workspace_revision: number
  packages: PackagedPlatform[]
}

export type ArticleBundle = {
  article_id: string
  platform: string
  attempt_id: string
  proposal_version: number
  package_digest: string
  manifest: {
    schema_version: number
    article_id: string
    platform: string
    title: string
    summary: string | null
    tags: string[]
    topic_suggestions?: string[]
    category: string | null
    cover: string | null
    source_sha256: string
    normalized_body_sha256: string
    assets: { path: string; media_type: string; bytes: number; order: number; sha256: string }[]
  }
  article_md: string
  article_html: string | null
  checklist_md: string
  supervised_draft: {
    platform: string
    editor_url: string
    proposal_version: number
    package_digest: string
    expected_title: string
    overwrite_policy: 'refuse_populated_conflict'
    lifecycle_states: ['prepared_in_editor', 'verified_draft', 'unknown', 'confirmed_public']
    auto_submit: false
    scheduling_supported: false
    confirmed_public_requires_operator: true
    browser_boundary: 'operator_visible_session_no_stealth'
    readback_checks: string[]
  } | null
}

export type PublishState = 'packaged' | 'prepared_in_editor' | 'verified_draft' | 'unknown' | 'reconciled' | 'confirmed_public'

export type PublishStatusItem = {
  attempt_id: string
  experiment_id: string | null
  platform: string | null
  article_id: string | null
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

async function request<T>(path: string, method = 'GET', data?: ArticleInput | { platforms: string[] } | PublicationInput): Promise<T> {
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
export const getArticle = (id: string) => request<Article>(articlePath(id))
export const createArticle = (input: ArticleInput) => request<Article>(articlesPath, 'POST', input)
export const updateArticle = (id: string, input: ArticleInput) => request<Article>(articlePath(id), 'PUT', input)
export const deleteArticle = (id: string) => request<{ deleted: true; id: string }>(articlePath(id), 'DELETE')
export const listPlatforms = () => request<{ platforms: Platform[] }>('/api/platforms')
export const packageArticle = (id: string, platforms: string[]) => request<PackageResult>(`${articlePath(id)}/package`, 'POST', { platforms })
export const getArticlePackage = (id: string, platform: string) => request<ArticleBundle>(`${articlePath(id)}/packages/${encodeURIComponent(platform)}`)
export const getPublishStatus = () => request<{ workspace_revision: number; items: PublishStatusItem[] }>('/api/publish/status')
export const recordPublication = (input: PublicationInput) => request<{ action: Action; workspace_revision: number }>('/api/publish/record', 'POST', input)
