import type { ReactNode } from 'react'

export function SubpageNav({ back, breadcrumb }: { back: ReactNode; breadcrumb: ReactNode }) {
  return <div className="subpage-nav">
    {back}
    <nav aria-label="Breadcrumb" className="subpage-breadcrumb"><ol>{breadcrumb}</ol></nav>
  </div>
}
