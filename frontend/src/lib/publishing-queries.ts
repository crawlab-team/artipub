import { queryOptions } from '@tanstack/react-query'
import { getArticle, getPublishStatus, listArticles, listPlatforms, type PlatformMode, type PublishState } from './articles-api'

export const articlesQuery = queryOptions({ queryKey: ['articles'], queryFn: listArticles })
export const articleQuery = (id: string) => queryOptions({
  queryKey: ['article', id],
  queryFn: () => getArticle(id),
  retry: false,
})
export const platformsQuery = queryOptions({ queryKey: ['platforms'], queryFn: listPlatforms })
export const publishStatusQuery = queryOptions({ queryKey: ['publish-status'], queryFn: getPublishStatus })

export const platformGroups = [
  { mode: 'supervised_draft', label: 'Supervised Draft Platforms' },
  { mode: 'manual_only', label: 'Manual Only' },
] as const

export const modeLabels: Record<PlatformMode, string> = {
  supervised_draft: 'Draft-first',
  manual_only: 'Manual only',
}

export const publishStateLabels: Record<PublishState, string> = {
  packaged: 'Packaged',
  prepared_in_editor: 'Prepared in editor',
  verified_draft: 'Verified draft',
  unknown: 'Unknown outcome',
  reconciled: 'Reconciled',
  confirmed_public: 'Confirmed public',
}
