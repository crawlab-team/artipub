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
  last_checked_at: string | null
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
    async request<T>(path: string, options?: { method: 'POST'; body?: unknown; credentials?: RequestCredentials }): Promise<T> {
      controller.signal.throwIfAborted()
      const headers = new Headers({ Authorization: `Bearer ${token}` })
      if (options?.body !== undefined) headers.set('Content-Type', 'application/json')
      const response = await fetch(path, {
        method: options?.method,
        headers,
        body: options?.body === undefined ? undefined : JSON.stringify(options.body),
        cache: 'no-store',
        credentials: options?.credentials ?? 'omit',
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
  unlocking: boolean
  unlockError: string
  unlock: (token: string) => Promise<void>
  lock: () => void
} | null>(null)

export function OwnerAuthProvider({ children }: { children: ReactNode }) {
  const [session, setSession] = useState<OwnerSession | null>(null)
  const [unlocking, setUnlocking] = useState(false)
  const [unlockError, setUnlockError] = useState('')
  const active = useRef<OwnerSession | null>(null)
  const pending = useRef<OwnerSession | null>(null)
  const generation = useRef(0)
  const client = useQueryClient()

  function invalidateVerification() {
    generation.current += 1
    pending.current?.close()
    pending.current = null
    return generation.current
  }

  function replaceSession(next: OwnerSession | null) {
    active.current?.close()
    active.current = next
    client.removeQueries({ queryKey: ['owner'] })
    setSession(next)
  }

  function lock() {
    invalidateVerification()
    replaceSession(null)
    setUnlocking(false)
    setUnlockError('')
  }

  async function unlock(token: string) {
    const attempt = invalidateVerification()
    setUnlockError('')
    if (!/^kz_owner_[A-Za-z0-9_-]+$/.test(token)) {
      setUnlocking(false)
      setUnlockError('The owner token was rejected.')
      return
    }
    const next = ownerSession(token, () => {
      if (active.current === next) lock()
    })
    pending.current = next
    setUnlocking(true)
    try {
      const credentials = await next.request<Credential[]>(credentialsPath)
      if (attempt !== generation.current) return
      replaceSession(next)
      client.setQueryData(credentialsKey, credentials)
    } catch (error) {
      if (attempt !== generation.current) return
      if (error instanceof OwnerApiError && error.status === 401) lock()
      else next.close()
      setUnlockError(ownerRequestError(error, 'Could not unlock the owner session.'))
    } finally {
      if (attempt === generation.current) {
        pending.current = null
        setUnlocking(false)
      }
    }
  }

  return <OwnerAuth.Provider value={{ session, unlocking, unlockError, unlock, lock }}>{children}</OwnerAuth.Provider>
}

export function useOwnerAuth() {
  const auth = useContext(OwnerAuth)
  if (!auth) throw new Error('OwnerAuthProvider is required')
  return auth
}
