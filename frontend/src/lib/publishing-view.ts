import { useQuery } from '@tanstack/react-query'
import type { Article, Platform, PublishStatusItem } from './articles-api'
import { articlesQuery, platformsQuery, publishStatusQuery } from './publishing-queries'
import { useWorkspace } from '../store'
import type { Attempt, DraftReview, Experiment, ImportedArticle } from '../types'

type RadarArticle = ImportedArticle & Partial<Pick<Article, 'body_markdown'>>

export type Destination = {
  item: PublishStatusItem
  attempt?: Attempt
  reviews: DraftReview[]
  platform?: Platform
  name: string
  current: boolean
  preparationApproved: boolean
}

export const draftReview = ({ attempt, reviews }: Destination) => {
  const event = attempt?.supervised_draft_history?.at(-1)
  return reviews.filter(review => review.event_id === event?.id).at(-1)
}

export function canReviewDraft(destination: Destination) {
  const { current, preparationApproved, item, attempt } = destination
  return current && preparationApproved && item.state === 'verified_draft' &&
    attempt?.supervised_draft_history?.at(-1)?.state === 'verified_draft'
}

export const waiting = (destination: Destination) => canReviewDraft(destination) && !draftReview(destination)
export const failed = ({ item }: Destination) => item.unresolved_unknown
export const live = ({ item }: Destination) => item.state === 'confirmed_public'

export function inFlight(destination: Destination) {
  const { current, item, platform, preparationApproved } = destination
  if (!current || !preparationApproved || failed(destination) || live(destination)) return false
  if (item.state === 'verified_draft') return draftReview(destination)?.choice === 'approve'
  return platform?.mode !== 'manual_only' &&
    (item.state === 'packaged' || item.state === 'prepared_in_editor' || item.state === 'reconciled')
}

export function canRecordPublication(destination: Destination) {
  const { item, current, preparationApproved } = destination
  return current && preparationApproved && !item.unresolved_unknown && !live(destination) &&
    item.experiment_id !== null && item.proposal_version !== null && item.package_digest !== null &&
    (!item.video_id || item.state === 'verified_draft')
}

export function destinationStatus(destination: Destination): [label: string, tone: string] {
  const { item, attempt, platform } = destination
  const event = attempt?.supervised_draft_history?.at(-1)
  if (live(destination)) return ['Live', 'good']
  if (failed(destination)) return [event?.overwrite_check === 'populated_conflict' ||
    /conflict|digest mismatch/i.test(event?.note ?? '') ? 'Conflict' : 'Unknown', 'error']
  if (item.state === 'verified_draft') {
    return [item.platform === 'wechat_oa' || item.platform === 'wechat_channels' ? 'Draft Box' : 'Verified', 'good']
  }
  if (platform?.mode === 'manual_only') return ['Manual', 'neutral']
  if (item.state === 'reconciled') return ['Reconciled', 'neutral']
  return [inFlight(destination) ? 'In flight' : 'Packaged', 'info']
}

export function isArticlePackageExperiment(experiment: Experiment) {
  return experiment.id.startsWith('exp-article-')
}

export function pendingProposal(experiment: Experiment) {
  if (isArticlePackageExperiment(experiment)) return undefined
  const proposal = experiment.proposals.at(-1)
  return proposal && !experiment.decisions.some(decision => decision.version === proposal.version) ? proposal : undefined
}

export function usePublishingView() {
  const { workspace } = useWorkspace()
  const articles = useQuery(articlesQuery)
  const status = useQuery(publishStatusQuery)
  const catalog = useQuery(platformsQuery)
  const attempts = new Map(workspace.attempts.map(attempt => [attempt.id, attempt]))
  const reviews = new Map<string, DraftReview[]>()
  for (const review of workspace.draft_reviews ?? []) {
    const existing = reviews.get(review.attempt_id)
    if (existing) existing.push(review)
    else reviews.set(review.attempt_id, [review])
  }
  const experiments = new Map(workspace.experiments.map(experiment => [experiment.id, experiment]))
  const platforms = new Map(catalog.data?.platforms.map(platform => [platform.id, platform]))
  const items = status.data?.items ?? []
  const key = (item: PublishStatusItem) => JSON.stringify([item.experiment_id, item.article_id, item.video_id, item.platform])
  const latest = new Map(items.map(item => [key(item), item.attempt_id]))
  const destinations: Destination[] = items.map(item => {
    const platform = item.platform ? platforms.get(item.platform) : undefined
    const experiment = item.experiment_id ? experiments.get(item.experiment_id) : undefined
    const decision = experiment?.decisions.filter(decision => decision.version === item.proposal_version).at(-1)
    return {
      item, platform, attempt: attempts.get(item.attempt_id), reviews: reviews.get(item.attempt_id) ?? [],
      name: platform?.name ?? item.platform ?? 'Publication',
      current: !item.stale && latest.get(key(item)) === item.attempt_id,
      preparationApproved: decision?.approved === true,
    }
  })

  const radar = new Map<string, RadarArticle>()
  for (const article of articles.data?.articles ?? []) radar.set(article.id, article)
  for (const article of workspace.articles ?? []) {
    if (!radar.has(article.id)) radar.set(article.id, article)
  }
  const byArticle = new Map<string, Destination[]>()
  for (const destination of destinations) {
    const id = destination.item.article_id
    if (!id) continue
    const existing = byArticle.get(id)
    if (existing) existing.push(destination)
    else byArticle.set(id, [destination])
  }

  return {
    articles: [...radar.values()],
    destinations,
    byArticle,
    loading: articles.isPending || status.isPending || catalog.isPending,
    error: articles.error ?? status.error ?? catalog.error,
  }
}
