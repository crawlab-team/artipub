import { useState, type FormEvent } from 'react'
import { ownerRequestError, useOwnerAuth } from '../lib/owner-auth'
import { Status } from './forms'
import { Button } from './ui/button'

export function OwnerUnlock() {
  const { unlock } = useOwnerAuth()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const token = String(new FormData(form).get('owner-token')).trim()
    form.reset()
    setError('')
    setBusy(true)
    try {
      await unlock(token)
    } catch (error) {
      setError(ownerRequestError(error, 'Could not unlock the owner session.'))
    } finally {
      setBusy(false)
    }
  }

  return <section className="card owner-locked" aria-labelledby="unlock-heading">
    <Status tone="warning">Owner session locked</Status>
    <h2 id="unlock-heading">Unlock credentials and monitoring</h2>
    <p>Issue an owner token with <code>kirzner credentials issue-token --scope owner --actor owner</code>. Unlock lasts until you lock the session or reload this tab.</p>
    <form className="credential-form" method="post" autoComplete="off" onSubmit={event => void submit(event)}>
      <label className="field">Owner token<input id="owner-token" type="password" name="owner-token" autoComplete="new-password" required disabled={busy}/></label>
      <Button type="submit" disabled={busy}>{busy ? 'Unlocking…' : 'Unlock session'}</Button>
    </form>
    {error && <p role="alert" className="error">{error}</p>}
  </section>
}
