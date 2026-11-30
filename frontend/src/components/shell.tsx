import { useEffect, useState } from 'react'
import { Link, Outlet, useLocation } from '@tanstack/react-router'
import { useWorkspace } from '../store'
import { Icon } from './icons'
import { Button } from './ui/button'

const publishing = [
  { to: '/articles', label: 'Articles', icon: 'articles' },
  { to: '/articles/new', label: 'New Article', icon: 'plus' },
  { to: '/publishing', label: 'Publishing', icon: 'publishing' },
  { to: '/platforms', label: 'Platforms', icon: 'platforms' },
] as const

const businessLoop = [
  { to: '/brief', label: 'Business brief', icon: 'brief' },
  { to: '/opportunities', label: 'Opportunities', icon: 'opportunities' },
  { to: '/experiments', label: 'Experiment workspace', icon: 'experiments' },
  { to: '/handoffs', label: 'Handoffs', icon: 'handoffs' },
  { to: '/results', label: 'Results & learning', icon: 'results' },
] as const

const themeKey = 'kirzner-theme'
const colorScheme = '(prefers-color-scheme: dark)'

function ThemeToggle() {
  const [preference, setPreference] = useState(() => localStorage.getItem(themeKey))
  const [systemDark, setSystemDark] = useState(() => matchMedia(colorScheme).matches)
  const dark = preference === null ? systemDark : preference === 'dark'
  useEffect(() => {
    const media = matchMedia(colorScheme)
    const changed = (event: MediaQueryListEvent) => setSystemDark(event.matches)
    media.addEventListener('change', changed)
    return () => media.removeEventListener('change', changed)
  }, [])
  useEffect(() => {
    document.documentElement.classList.toggle('dark', dark)
  }, [dark])

  const label = dark ? 'Switch to light mode' : 'Switch to dark mode'
  return <Button type="button" variant="outline" className="icon-button" aria-label={label} title={label}
    onClick={() => {
      const next = dark ? 'light' : 'dark'
      localStorage.setItem(themeKey, next)
      setPreference(next)
    }}><Icon name={dark ? 'sun' : 'moon'}/></Button>
}

export function Shell() {
  const { workspace } = useWorkspace()
  const pathname = useLocation({ select: location => location.pathname })
  const [collapsed, setCollapsed] = useState(false)
  const [mobileOpen, setMobileOpen] = useState(false)
  const isArticle = pathname === '/' || pathname.startsWith('/articles/')
  const editing = pathname.startsWith('/articles/') && pathname !== '/articles/new'
  const section = [...publishing, ...businessLoop].find(item => item.to === pathname)
  const title = editing ? 'Edit Article' : section?.label ?? 'Articles'
  const pending = workspace.attempts.filter(attempt => attempt.returns.length === 0).length

  function links(items: typeof publishing | typeof businessLoop) {
    return items.map(item => {
      const active = pathname === item.to || (item.to === '/articles' && isArticle && pathname !== '/articles/new')
      return <Link key={item.to} to={item.to} className={`nav-item${active ? ' active' : ''}`}
        activeProps={{}} inactiveProps={{}} activeOptions={{ exact: true }} aria-current={active ? 'page' : undefined}
        aria-label={item.label} title={item.label} onClick={() => setMobileOpen(false)}>
        <Icon name={item.icon}/><span className="nav-text">{item.label}</span>
        {item.to === '/handoffs' && pending > 0 && <b aria-hidden="true">{pending}</b>}
      </Link>
    })
  }

  return <div className="studio" data-rail={collapsed}>
    <header className="studio-topbar">
      <div className="topbar-section">
        <Button type="button" variant="ghost" className="icon-button mobile-menu" aria-label="Toggle navigation"
          aria-expanded={mobileOpen} aria-controls="studio-sidebar" onClick={() => setMobileOpen(!mobileOpen)}>
          <Icon name="menu"/>
        </Button>
        <Button type="button" variant="ghost" className="icon-button desktop-menu"
          aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} title={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
          aria-expanded={!collapsed} aria-controls="studio-sidebar" onClick={() => setCollapsed(!collapsed)}>
          <Icon name="panel"/>
        </Button>
        <span className="section-title">{title}</span>
      </div>
      <div className="topbar-actions">
        <span className="local-label" title="Local SQLite workspace"><span className="green-dot"/>Local · rev {workspace.revision}</span>
        <Button asChild size="sm" className="quick-new"><Link to="/articles/new" aria-label="New Article" onClick={() => setMobileOpen(false)}>
          <Icon name="plus"/><span>New Article</span>
        </Link></Button>
        <ThemeToggle/>
      </div>
    </header>
    <aside id="studio-sidebar" className="studio-sidebar" data-open={mobileOpen}>
      <Link to="/" className="studio-brand" aria-label="Kirzner home" onClick={() => setMobileOpen(false)}>
        <span className="brand-icon"><Icon name="brand" width="20" height="20"/></span>
        <span className="nav-text"><strong>Kirzner</strong><small>Draft-first publishing</small></span>
      </Link>
      <nav aria-label="Publishing"><span className="nav-heading">Publishing</span>{links(publishing)}</nav>
      <nav aria-label="Business loop"><span className="nav-heading">Business loop</span>{links(businessLoop)}</nav>
    </aside>
    <main className={`studio-content${section && businessLoop.some(item => item.to === section.to) ? ' founder-content' : ''}`}><Outlet/></main>
  </div>
}
