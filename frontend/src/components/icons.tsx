import type { SVGProps } from 'react'

const paths = {
  campaigns: <><path d="m3 11 18-5-5 18-4-8-9-5Z"/><path d="m12 16 4-4M3 11l3 9 4-4"/></>,
  queue: <><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 11h4l2 3h6l2-3h4M8 7h8"/></>,
  radar: <><circle cx="12" cy="12" r="9"/><path d="M12 3v9l6.4 6.4M12 12l5-5"/></>,
  monitoring: <path d="M3 12h4l3-8 4 16 3-8h4"/>,
  credentials: <><circle cx="8" cy="15" r="4"/><path d="m11 12 8-8 2 2-2 2 2 2-3 3-2-2-2 2"/></>,
  brand: <><path d="m13 2-9 12h7l-1 8 10-12h-7l1-8Z"/></>,
  articles: <><path d="M6 22h12a2 2 0 0 0 2-2V7l-5-5H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2Z"/><path d="M14 2v6h6M8 13h8m-8 4h8"/></>,
  plus: <path d="M12 5v14M5 12h14"/>,
  publishing: <><path d="M3 3v18h18M8 16v-3m5 3V8m5 8V5"/></>,
  platforms: <><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></>,
  brief: <><rect x="3" y="7" width="18" height="14" rx="2"/><path d="M8 7V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2M3 12h18m-11 0v3h4v-3"/></>,
  opportunities: <><circle cx="12" cy="12" r="9"/><path d="m16 8-2.5 5.5L8 16l2.5-5.5L16 8Z"/></>,
  experiments: <path d="M9 3h6m-5 0v7l-5.5 9a1.3 1.3 0 0 0 1.1 2h12.8a1.3 1.3 0 0 0 1.1-2L14 10V3M7 15h10"/>,
  handoffs: <><path d="M3 4h18v16H3zM3 14h5l2 3h4l2-3h5"/></>,
  results: <><circle cx="12" cy="12" r="9"/><path d="m8 12 3 3 5-6"/></>,
  panel: <><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></>,
  menu: <path d="M4 6h16M4 12h16M4 18h16"/>,
  moon: <path d="M20.9 13.3A9 9 0 0 1 10.7 3.1a9 9 0 1 0 10.2 10.2Z"/>,
  sun: <><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M4.9 4.9l1.4 1.4m11.4 11.4 1.4 1.4m0-14.2-1.4 1.4M6.3 17.7l-1.4 1.4"/></>,
  lock: <><rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/></>,
  unlock: <><rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 7.5-2"/></>,
  search: <><circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 4 4"/></>,
  edit: <path d="m13.5 6.5 4 4M4 20l4.5-1 11-11a2.8 2.8 0 0 0-4-4l-11 11L4 20Z"/>,
  package: <><path d="m12 3 9 5v8l-9 5-9-5V8l9-5Zm0 10 9-5m-9 5L3 8m9 5v8M7.5 5.5l9 5"/></>,
  trash: <path d="M4 7h16M6 7l1 13h10l1-13M9 7V4h6v3m-5 4v5m4-5v5"/>,
  external: <path d="M14 4h6v6m0-6-9 9m7 0v6H5V6h6"/>,
  arrow: <path d="m12 5-7 7 7 7m-7-7h14"/>,
  copy: <><rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/></>,
}

export type IconName = keyof typeof paths

export function Icon({ name, ...props }: SVGProps<SVGSVGElement> & { name: IconName }) {
  return <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" {...props}>{paths[name]}</svg>
}
