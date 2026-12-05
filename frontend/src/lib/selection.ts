import { useEffect, useState } from 'react'

export function readSelection(key: string) {
  try { return localStorage.getItem(key) } catch { return null }
}

export function storeSelection(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key)
    else localStorage.setItem(key, value)
  } catch {}
}

export function parseFilter<F extends string>(filters: readonly F[], value: unknown) {
  return filters.find(filter => filter === value)
}

export function parseSelectionList<F extends string>(options: readonly F[], value: unknown) {
  if (typeof value !== 'string') return undefined
  const values = value.split(',')
  return options.filter(option => values.includes(option)).join(',') || undefined
}

export function useSavedFilter<F extends string>(key: string, filters: readonly F[], url: F | undefined, defaultFilter: F) {
  const [saved, setSaved] = useState(() => parseFilter(filters, readSelection(key)) ?? defaultFilter)
  useEffect(() => {
    if (url !== undefined) {
      storeSelection(key, url === defaultFilter ? null : url)
      setSaved(url)
    }
  }, [key, url, defaultFilter])

  const remember = (filter: F) => {
    storeSelection(key, filter === defaultFilter ? null : filter)
    setSaved(filter)
  }
  return [url ?? saved, remember] as const
}
