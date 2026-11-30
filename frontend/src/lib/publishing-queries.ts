import { queryOptions } from '@tanstack/react-query'
import { getArticlePackage, getPublishStatus, listArticles, listPlatforms } from './articles-api'

export const articlesQuery = queryOptions({ queryKey: ['articles'], queryFn: listArticles })
export const platformsQuery = queryOptions({ queryKey: ['platforms'], queryFn: listPlatforms })
export const publishStatusQuery = queryOptions({ queryKey: ['publish-status'], queryFn: getPublishStatus })
export const bundleQuery = (articleId: string, platform: string, attemptId: string, digest: string | null) => queryOptions({
  queryKey: ['article-package', articleId, platform, attemptId],
  queryFn: async () => {
    const bundle = await getArticlePackage(articleId, platform, attemptId)
    if (bundle.attempt_id !== attemptId || bundle.package_digest !== digest) {
      throw new Error('Package evidence did not match this attempt.')
    }
    return bundle
  },
  retry: false,
})
