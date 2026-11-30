import { useEffect, useState } from 'react'
import { Link, Outlet, useLocation } from '@tanstack/react-router'
import { useWorkspace } from '../store'
import { Icon } from './icons'
import { Button } from './ui/button'

const publishing = [
  { to: '/', label: 'Exception queue' },
  { to: '/articles', label: 'Articles' },
  { to: '/platforms', label: 'Platforms' },
  { to: '/credentials', label: 'Credentials' },
] as const

const businessLoop = [
  { to: '/brief', label: 'Brief' },
  { to: '/opportunities', label: 'Opportunities' },
  { to: '/experiments', label: 'Experiments' },
  { to: '/results', label: 'Results' },
  { to: '/handoffs', label: 'Handoffs' },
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
  const { workspace } = useWorkspace()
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
        <div className="inline"><span className="local-label">Local · rev {workspace.revision}</span><ThemeToggle/></div>
        <nav aria-label="Publishing" className="primary-nav inline">{links(publishing)}</nav>
      </div>
    </header>
    <div className="business-bar">
      <nav className="wrap inline" aria-label="Business loop"><strong>Business loop</strong>{links(businessLoop)}</nav>
    </div>
    <main className="wrap page"><Outlet/></main>
  </>
}
