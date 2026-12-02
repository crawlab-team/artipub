import { clsx, type ClassValue } from 'clsx'
import { twMerge } from 'tailwind-merge'
export function cn(...inputs: ClassValue[]) { return twMerge(clsx(inputs)) }

const utcTimestamp = new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'short', timeZone: 'UTC' })

export function formatUtcTimestamp(value: string) {
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? value : `${utcTimestamp.format(date)} UTC`
}

export function externalHttpsUrl(value: string | null | undefined) {
  if (!value || !/^https:\/\/[^/\s\\]/.test(value) || /[\s\\]/.test(value)) return null
  try {
    const parsed = new URL(value)
    return parsed.protocol === 'https:' && parsed.hostname && !parsed.username && !parsed.password ? value : null
  } catch {
    return null
  }
}

export function externalHttpUrl(value: string | null | undefined) {
  if (!value || !/^https?:\/\/[^/\s\\]/i.test(value) || /[\s\\]/.test(value)) return null
  try {
    const url = new URL(value)
    return url.hostname && !url.username && !url.password ? url.href : null
  } catch {
    return null
  }
}
