import { useEffect, useRef, type ReactNode } from 'react'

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
