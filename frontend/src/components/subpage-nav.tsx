import { useRef, type ReactNode } from 'react'

export function MobileFold({ label, children, className = '' }: { label: string; children: ReactNode; className?: string }) {
  const fold = useRef<HTMLDetailsElement>(null)
  return <details ref={fold} className={`mobile-fold ${className}`}>
    <summary className="button button-outline mobile-fold-trigger">{label}</summary>
    <div className="mobile-fold-menu"
      onClick={event => {
        if ((event.target as HTMLElement).closest('button, a') && fold.current) fold.current.open = false
      }}
      onChange={() => { if (fold.current) fold.current.open = false }}>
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
