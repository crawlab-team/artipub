import { clsx, type ClassValue } from 'clsx'
import { twMerge } from 'tailwind-merge'
export function cn(...inputs: ClassValue[]) { return twMerge(clsx(inputs)) }

export function externalHttpsUrl(value: string | null | undefined) {
  if (!value || !/^https:\/\/[^/\s\\]/.test(value) || /[\s\\]/.test(value)) return null
  try {
    const parsed = new URL(value)
    return parsed.protocol === 'https:' && parsed.hostname && !parsed.username && !parsed.password ? value : null
  } catch {
    return null
  }
}
