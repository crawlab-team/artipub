import { useEffect, useRef, type MouseEvent, type ReactNode } from 'react'
import { useLocation } from '@tanstack/react-router'

export function MobileFold({ label, children, className = '' }: { label: string; children: ReactNode; className?: string }) {
  const fold = useRef<HTMLDetailsElement>(null)
  const trigger = useRef<HTMLElement>(null)
  const close = (keyboard: boolean) => {
    if (!fold.current) return
    fold.current.open = false
    if (keyboard) trigger.current?.focus({ preventScroll: true })
  }
  return <details ref={fold} className={`mobile-fold ${className}`} onKeyDown={event => {
    if (event.key === 'Escape' && fold.current?.open) {
      event.preventDefault()
      close(true)
    }
  }}>
    <summary ref={trigger} className="button button-outline mobile-fold-trigger">{label}</summary>
    <div className="mobile-fold-menu"
      onClick={event => {
        if ((event.target as HTMLElement).closest('button, a')) close(event.detail === 0)
      }}
      onChange={event => close((event.target as HTMLElement).matches(':focus-visible'))}>
      {children}
    </div>
  </details>
}

export function SubpageNav({ back, breadcrumb }: { back: ReactNode; breadcrumb: ReactNode }) {
  return <div className="subpage-nav">
    {back}
    <nav aria-label="Breadcrumb" className="subpage-breadcrumb"><ol>{breadcrumb}</ol></nav>
  </div>
}

export function useParentScroll(path: string, ready: boolean) {
  const scrollKey = 'kirzner-parent-scroll:' + path
  const restoreKey = 'kirzner-restore-scroll:' + path
  const fromList = useLocation({ select: location =>
    'parentScroll' in location.state && location.state.parentScroll === path,
  })

  useEffect(() => {
    if (!ready || sessionStorage.getItem(restoreKey) !== '1') return
    const frame = requestAnimationFrame(() => {
      const saved = sessionStorage.getItem(scrollKey)
      sessionStorage.removeItem(restoreKey)
      sessionStorage.removeItem(scrollKey)
      if (saved !== null) window.scrollTo({ top: Number(saved), behavior: 'instant' })
    })
    return () => cancelAnimationFrame(frame)
  }, [ready, restoreKey, scrollKey])

  function save() {
    sessionStorage.setItem(scrollKey, String(window.scrollY))
  }
  function onLinkClick(event: MouseEvent) {
    return !event.defaultPrevented && event.button === 0 && !event.ctrlKey &&
      !event.metaKey && !event.shiftKey && !event.altKey
  }
  return {
    save,
    detailState: <T extends object>(previous: T) => ({ ...previous, parentScroll: path }),
    saveFromLink(event: MouseEvent) {
      if (onLinkClick(event)) save()
    },
    restoreFromLink(event: MouseEvent) {
      if (fromList && onLinkClick(event) && sessionStorage.getItem(scrollKey) !== null) {
        sessionStorage.setItem(restoreKey, '1')
      }
    },
  }
}

export function useDrillTarget(id: string | undefined) {
  useEffect(() => {
    if (!id) return
    const target = document.getElementById(id)
    if (!target) return

    let timer: number
    const frame = requestAnimationFrame(() => {
      target.scrollIntoView({ block: 'start', behavior: 'instant' })
      target.setAttribute('data-drill-highlight', '')
      timer = window.setTimeout(() => target.removeAttribute('data-drill-highlight'), 1500)
    })
    return () => {
      cancelAnimationFrame(frame)
      clearTimeout(timer)
      target.removeAttribute('data-drill-highlight')
    }
  }, [id])
}
