import { useEffect, useState } from 'react'
import { Link, Outlet, useLocation } from '@tanstack/react-router'
import { useOwnerAuth } from '../lib/owner-auth'
import { Icon } from './icons'
import { Button } from './ui/button'

const publishing = [
  { to: '/campaigns', label: 'Campaigns' },
  { to: '/', label: 'Queue' },
  { to: '/articles', label: 'Article Radar' },
  { to: '/monitoring', label: 'Monitoring' },
  { to: '/credentials', label: 'Credentials' },
] as const

const businessLoop = [
  { to: '/brief', label: 'Brief' },
  { to: '/opportunities', label: 'Opportunities' },
  { to: '/experiments', label: 'Experiments' },
  { to: '/results', label: 'Results' },
  { to: '/handoffs', label: 'Handoffs' },
  { to: '/platforms', label: 'Platforms' },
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
  return <Button type="button" variant="outline" className="theme-button" aria-label={label} title={label}
    onClick={() => {
      const next = dark ? 'light' : 'dark'
      localStorage.setItem(themeKey, next)
      setPreference(next)
    }}><Icon name={dark ? 'sun' : 'moon'}/></Button>
}

export function Shell() {
  const { session, lock } = useOwnerAuth()
  const pathname = useLocation({ select: location => location.pathname })

  function links(items: typeof publishing | typeof businessLoop) {
    return items.map(item => {
      const active = pathname === item.to || (item.to === '/articles' && pathname.startsWith('/articles/'))
      return <Link key={item.to} to={item.to} activeOptions={{ exact: true }}
        className="nav-item" aria-current={active ? 'page' : undefined}>{item.label}</Link>
    })
  }

  return <>
    <header className="mast">
      <div className="wrap mast-inner">
        <Link to="/" className="brand" aria-label="Kirzner home"><span aria-hidden="true">K</span> Kirzner</Link>
        <nav aria-label="Publishing" className="primary-nav">{links(publishing)}</nav>
        <div className="header-controls">
          {session ? <Button type="button" variant="outline" className="owner-pill" onClick={lock}
            aria-label="Lock owner session"><Icon name="unlock"/> Owner unlocked</Button> :
            <Link to={pathname === '/credentials' ? '/credentials' : '/monitoring'} hash="owner-token"
              className="button button-outline owner-pill" aria-label="Unlock owner session"><Icon name="lock"/> Owner locked</Link>}
          <ThemeToggle/>
        </div>
      </div>
    </header>
    <main className="wrap page"><Outlet/></main>
    <footer className="wrap workspace-links">
      <details><summary>Workspace tools</summary>
        <nav className="inline" aria-label="Workspace tools">{links(businessLoop)}</nav>
      </details>
    </footer>
  </>
}
