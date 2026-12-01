import { createContext, useContext, useRef, useState, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'

export type Credential = {
  id: string
  provider: string
  account_label: string
  status: 'valid' | 'expiring' | 'failed' | 'revoked'
  current_version: number | null
  expires_at: string | null
  last_used_at: string | null
  last_error_summary: string | null
}

export class OwnerApiError extends Error {
  constructor(readonly status: number) {
    super('Owner request failed')
  }
}

export function ownerRequestError(error: unknown, fallback: string) {
  if (error instanceof OwnerApiError) {
    switch (error.status) {
      case 400: return 'Check the credential fields and try again.'
      case 401:
      case 403: return 'The owner token was rejected.'
      case 409: return 'The credential changed. Check its current status before trying again.'
      case 422: return 'The provider could not verify the credential or its target.'
      case 503: return 'The credential store is unavailable.'
    }
  }
  return fallback
}

export const credentialsPath = '/api/credentials'
export const credentialsKey = ['owner', 'credentials'] as const

function ownerSession(token: string, onUnauthorized: () => void) {
  const controller = new AbortController()
  return {
    signal: controller.signal,
    close() {
      token = ''
      controller.abort()
    },
    async request<T>(path: string, options?: { method: 'POST'; body?: unknown }): Promise<T> {
      controller.signal.throwIfAborted()
      const headers = new Headers({ Authorization: `Bearer ${token}` })
      if (options?.body !== undefined) headers.set('Content-Type', 'application/json')
      const response = await fetch(path, {
        method: options?.method,
        headers,
        body: options?.body === undefined ? undefined : JSON.stringify(options.body),
        cache: 'no-store',
        credentials: 'omit',
        redirect: 'error',
        signal: controller.signal,
      })
      if (response.status === 401) onUnauthorized()
      if (!response.ok) throw new OwnerApiError(response.status)
      const data: T = await response.json()
      controller.signal.throwIfAborted()
      return data
    },
  }
}

export type OwnerSession = ReturnType<typeof ownerSession>

const OwnerAuth = createContext<{
  session: OwnerSession | null
  unlock: (token: string) => Promise<void>
  lock: () => void
} | null>(null)

export function OwnerAuthProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<OwnerSession | null>(null)
  const active = useRef<OwnerSession | null>(null)
  const client = useQueryClient()

  function endSession(target: OwnerSession) {
    if (active.current !== target) return
    active.current = null
    target.close()
    setSession(null)
    client.removeQueries({ queryKey: ['owner'] })
  }

  function lock() {
    if (active.current) endSession(active.current)
  }

  async function unlock(token: string) {
    if (!/^kz_owner_[A-Za-z0-9_-]+$/.test(token)) throw new OwnerApiError(401)
    const next = ownerSession(token, () => endSession(next))
    try {
      const credentials = await next.request<Credential[]>(credentialsPath)
      lock()
      active.current = next
      client.setQueryData(credentialsKey, credentials)
      setSession(next)
    } catch (error) {
      next.close()
      throw error
    }
  }

  return <OwnerAuth.Provider value={{ session, unlock, lock }}>{children}</OwnerAuth.Provider>
}

export function useOwnerAuth() {
  const auth = useContext(OwnerAuth)
  if (!auth) throw new Error('OwnerAuthProvider is required')
  return auth
}
