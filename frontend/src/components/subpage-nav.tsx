import { useRef, type ReactNode } from 'react'

export function MobileFold({ label, children, className = '' }: { label: string; children: ReactNode; className?: string }) {
  const fold = useRef<HTMLDetailsElement>(null)
  const trigger = useRef<HTMLSummaryElement>(null)
  const close = () => {
    if (!fold.current) return
    fold.current.open = false
    trigger.current?.focus()
  }
  return <details ref={fold} className={`mobile-fold ${className}`} onKeyDown={event => {
    if (event.key === 'Escape' && fold.current?.open) {
      event.preventDefault()
      close()
    }
  }}>
    <summary ref={trigger} className="button button-outline mobile-fold-trigger">{label}</summary>
    <div className="mobile-fold-menu"
      onClick={event => {
        if ((event.target as HTMLElement).closest('button, a')) close()
      }}
      onChange={close}>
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
