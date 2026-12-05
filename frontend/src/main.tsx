import React from 'react'
import ReactDOM from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createRootRoute, createRoute, createRouter, redirect, RouterProvider } from '@tanstack/react-router'
import { OwnerAuthProvider } from './lib/owner-auth'
import { applyStoredTheme, Shell } from './components/shell'
import { ArticlesPage, validateRadarSearch } from './pages/articles'
import { ExceptionQueue, validateQueueSearch } from './pages/exception-queue'
import { CredentialsPage } from './pages/credentials'
import { CampaignsPage, validateCampaignSearch } from './pages/campaigns'
import { MonitoringPage, validateMonitoringSearch } from './pages/monitoring'
import { PlatformsPage } from './pages/platforms'
import { BriefPage } from './pages/brief'
import { OpportunitiesPage } from './pages/opportunities'
import { ExperimentsPage } from './pages/experiments'
import { HandoffsPage } from './pages/handoffs'
import { ResultsPage } from './pages/results'
import { SettingsPage } from './pages/settings'
import '../brand/tokens.css'
import './styles.css'

applyStoredTheme()

function markPointerInput() {
  document.documentElement.dataset.inputModality = 'pointer'
}
window.addEventListener('pointerdown', markPointerInput, true)
window.addEventListener('touchstart', markPointerInput, true)
window.addEventListener('keydown', event => {
  if (/^(Tab|Arrow(Up|Down|Left|Right)|Enter| |Escape|Home|End|PageUp|PageDown)$/.test(event.key)) {
    delete document.documentElement.dataset.inputModality
  }
}, true)

const rootRoute = createRootRoute({ component: Shell })
const getParentRoute = () => rootRoute
const home = createRoute({ getParentRoute, path: '/', validateSearch: validateQueueSearch, component: ExceptionQueue })
const articles = createRoute({ getParentRoute, path: '/articles', validateSearch: validateRadarSearch, component: () => <ArticlesPage/> })
const newArticle = createRoute({ getParentRoute, path: '/articles/new', beforeLoad: () => { throw redirect({ to: '/articles' }) } })
const article = createRoute({
  getParentRoute,
  path: '/articles/$id',
  validateSearch: validateRadarSearch,
  component: function ArticleDetail(): React.JSX.Element {
    const { id } = article.useParams()
    return <ArticlesPage id={id}/>
  },
})
const routes = [
  home, articles, newArticle, article,
  createRoute({ getParentRoute, path: '/publishing', beforeLoad: () => { throw redirect({ to: '/' }) } }),
  createRoute({ getParentRoute, path: '/platforms', component: PlatformsPage }),
  createRoute({ getParentRoute, path: '/campaigns', validateSearch: validateCampaignSearch, component: CampaignsPage }),
  createRoute({ getParentRoute, path: '/monitoring', validateSearch: validateMonitoringSearch, component: MonitoringPage }),
  createRoute({ getParentRoute, path: '/credentials', component: CredentialsPage }),
  createRoute({ getParentRoute, path: '/brief', component: BriefPage }),
  createRoute({ getParentRoute, path: '/opportunities', component: OpportunitiesPage }),
  createRoute({ getParentRoute, path: '/experiments', validateSearch: (search: Record<string, unknown>): { experiment?: string } => ({
    experiment: typeof search.experiment === 'string' ? search.experiment : undefined,
  }), component: ExperimentsPage }),
  createRoute({ getParentRoute, path: '/handoffs', validateSearch: (search: Record<string, unknown>): { attempt?: string } => ({
    attempt: typeof search.attempt === 'string' ? search.attempt : undefined,
  }), component: HandoffsPage }),
  createRoute({ getParentRoute, path: '/results', component: ResultsPage }),
  createRoute({ getParentRoute, path: '/settings', component: SettingsPage }),
]
const router = createRouter({ routeTree: rootRoute.addChildren(routes), scrollRestoration: true })

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}

const queryClient = new QueryClient({ defaultOptions: { queries: { staleTime: 5000 } } })
ReactDOM.createRoot(document.getElementById('root')!).render(<React.StrictMode><QueryClientProvider client={queryClient}><OwnerAuthProvider><RouterProvider router={router}/></OwnerAuthProvider></QueryClientProvider></React.StrictMode>)
