import { useEffect, useState } from 'react'
import { Link, Outlet, useChildMatches, useLocation } from '@tanstack/react-router'
import { WorkspaceProvider } from '../store'
import { BrandSetupNotice, QueueHeading, QueueLoading, QueueSummary } from '../pages/exception-queue'
import { useOwnerAuth } from '../lib/owner-auth'
import { Icon } from './icons'
import { Button } from './ui/button'

const publishing = [
  { to: '/campaigns', label: 'Campaigns', icon: 'campaigns' },
  { to: '/', label: 'Queue', icon: 'queue' },
  { to: '/articles', label: 'Radar', icon: 'radar' },
  { to: '/monitoring', label: 'Monitoring', icon: 'monitoring' },
  { to: '/credentials', label: 'Credentials', icon: 'credentials' },
] as const

const businessLoop = [
  { to: '/brief', label: 'Brief' },
  { to: '/opportunities', label: 'Opportunities' },
  { to: '/experiments', label: 'Experiments' },
  { to: '/results', label: 'Results' },
  { to: '/handoffs', label: 'Handoffs' },
  { to: '/platforms', label: 'Platforms' },
  { to: '/settings', label: 'Settings' },
] as const

const themeKey = 'kirzner-theme'
const colorScheme = '(prefers-color-scheme: dark)'
const themeColors = { light: '#F2F2F7', dark: '#000000' }

function setDocumentTheme(preference: string | null, dark: boolean) {
  const root = document.documentElement
  if (preference === null) delete root.dataset.theme
  else root.dataset.theme = preference
  root.classList.toggle('dark', dark)
  root.classList.toggle('light', preference === 'light')
  for (const meta of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) {
    const systemScheme = meta.media === colorScheme ? 'dark' : 'light'
    meta.content = themeColors[preference === null ? systemScheme : dark ? 'dark' : 'light']
  }
}

export function applyStoredTheme() {
  try {
    const preference = localStorage.getItem(themeKey)
    if (preference === 'dark' || preference === 'light') {
      setDocumentTheme(preference, preference === 'dark')
    }
  } catch {}
}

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
    setDocumentTheme(preference, dark)
  }, [dark, preference])

  const label = dark ? 'Switch to light mode' : 'Switch to dark mode'
  return <Button type="button" variant="outline" className="theme-button" aria-label={label} title={label}
    onClick={() => {
      const next = dark ? 'light' : 'dark'
      localStorage.setItem(themeKey, next)
      document.documentElement.dataset.theme = next
      setPreference(next)
    }}><Icon name={dark ? 'sun' : 'moon'}/></Button>
}

export function Shell() {
  const { session, lock } = useOwnerAuth()
  const pathname = useLocation({ select: location => location.pathname })
  // The URL can change before Outlet switches to the next route.
  const childRouteId = useChildMatches({ select: matches => matches[0]?.routeId })
  const isQueue = childRouteId === '/'

  function links(items: typeof publishing | typeof businessLoop, mobile = false) {
    return items.map(item => {
      const active = pathname === item.to || (item.to === '/articles' && pathname.startsWith('/articles/'))
      return <Link key={item.to} to={item.to} activeOptions={{ exact: true }}
        search={pathname === item.to && (item.to === '/' || item.to === '/campaigns' || item.to === '/articles' || item.to === '/monitoring') ? true : undefined}
        onClick={event => { if (event.detail > 0) event.currentTarget.blur() }}
        className={`nav-item${mobile ? ' mobile-nav-item' : ''}`} aria-label={mobile ? item.label : undefined}
        aria-current={active ? 'page' : undefined}>{mobile && 'icon' in item ? <><Icon name={item.icon} width="18" height="18" strokeWidth="1.5"/><span>{item.label}</span></> : item.label}</Link>
    })
  }

  return <>
    <header className="mast">
      <div className="wrap mast-inner">
        <Link to="/" className="brand" aria-label="Kirzner home"><span className="brand-mark" aria-hidden="true"/> Kirzner</Link>
        <nav aria-label="Publishing" className="primary-nav">{links(publishing)}</nav>
        <div className="header-controls">
          {session ? <Button type="button" variant="outline" className="owner-pill" onClick={lock}
            aria-label="Lock owner session" title="Signed in as owner. Click to sign out."><Icon name="unlock"/> Signed in as owner</Button> :
            <Link to={pathname === '/credentials' ? '/credentials' : '/monitoring'} hash="owner-token"
              className="button button-outline owner-pill" aria-label="Unlock owner session" title="Sign in with your owner token to manage credentials and publishing actions"><Icon name="lock"/> Owner sign-in</Link>}
          <ThemeToggle/>
        </div>
      </div>
    </header>
    <nav aria-label="Publishing" className="primary-nav mobile-nav">{links(publishing, true)}</nav>
    <main className="wrap page">
      {isQueue && <QueueHeading/>}
      {childRouteId === '/campaigns' ? <Outlet/> :
        <WorkspaceProvider pending={isQueue ? <><QueueSummary/><BrandSetupNotice/><QueueLoading workspace/></> : undefined}
          unavailable={isQueue ? <QueueSummary/> : undefined}><Outlet/></WorkspaceProvider>}
    </main>
    <footer className="wrap workspace-links">
      <details><summary>Workspace tools</summary>
        <nav className="inline" aria-label="Workspace tools">{links(businessLoop)}</nav>
      </details>
    </footer>
  </>
}
