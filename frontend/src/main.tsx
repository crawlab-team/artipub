import React from 'react'
import ReactDOM from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createRootRoute, createRoute, createRouter, RouterProvider } from '@tanstack/react-router'
import { WorkspaceProvider } from './store'
import { Shell } from './components/shell'
import { ArticlesPage } from './pages/articles'
import { ArticleEditorPage } from './pages/article-editor'
import { PublishingPage } from './pages/publishing'
import { PlatformsPage } from './pages/platforms'
import { BriefPage } from './pages/brief'
import { OpportunitiesPage } from './pages/opportunities'
import { ExperimentsPage } from './pages/experiments'
import { HandoffsPage } from './pages/handoffs'
import { ResultsPage } from './pages/results'
import './styles.css'
import './workspace.css'
import './publishing.css'

const rootRoute = createRootRoute({ component: () => <WorkspaceProvider><Shell/></WorkspaceProvider> })
const getParentRoute = () => rootRoute
const home = createRoute({ getParentRoute, path: '/', component: ArticlesPage })
const articles = createRoute({ getParentRoute, path: '/articles', component: ArticlesPage })
const newArticle = createRoute({ getParentRoute, path: '/articles/new', component: () => <ArticleEditorPage/> })
const article = createRoute({
  getParentRoute,
  path: '/articles/$id',
  component: function EditArticle(): React.JSX.Element {
    const { id } = article.useParams()
    return <ArticleEditorPage key={id} id={id}/>
  },
})
const routes = [
  home, articles, newArticle, article,
  createRoute({ getParentRoute, path: '/publishing', component: PublishingPage }),
  createRoute({ getParentRoute, path: '/platforms', component: PlatformsPage }),
  createRoute({ getParentRoute, path: '/brief', component: BriefPage }),
  createRoute({ getParentRoute, path: '/opportunities', component: OpportunitiesPage }),
  createRoute({ getParentRoute, path: '/experiments', component: ExperimentsPage }),
  createRoute({ getParentRoute, path: '/handoffs', component: HandoffsPage }),
  createRoute({ getParentRoute, path: '/results', component: ResultsPage }),
]
const router = createRouter({ routeTree: rootRoute.addChildren(routes), scrollRestoration: true })

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}

const queryClient = new QueryClient({ defaultOptions: { queries: { staleTime: 5000, refetchOnWindowFocus: false } } })
ReactDOM.createRoot(document.getElementById('root')!).render(<React.StrictMode><QueryClientProvider client={queryClient}><RouterProvider router={router}/></QueryClientProvider></React.StrictMode>)
