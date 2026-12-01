import type { FormEvent } from 'react'
import { useOwnerAuth } from '../lib/owner-auth'
import { Status } from './forms'
import { Button } from './ui/button'

export function OwnerUnlock() {
  const { unlock, lock, unlocking, unlockError } = useOwnerAuth()

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const token = String(new FormData(form).get('owner-token')).trim()
    form.reset()
    void unlock(token)
  }

  return <section className="card owner-locked" aria-labelledby="unlock-heading">
    <Status tone="warning">Owner session locked</Status>
    <h2 id="unlock-heading">Unlock credentials and monitoring</h2>
    <p>Issue an owner token with <code>kirzner credentials issue-token --scope owner --actor owner</code>. Unlock lasts until you lock the session or reload this tab.</p>
    <form className="credential-form" method="post" autoComplete="off" onSubmit={submit}>
      <label className="field">Owner token<input id="owner-token" type="password" name="owner-token" autoComplete="new-password" required/></label>
      <div className="inline">
        <Button type="submit">Unlock session</Button>
        {unlocking && <Button type="button" variant="outline" onClick={lock}>Cancel verification</Button>}
      </div>
    </form>
    {unlocking && <p role="status" className="muted">Verifying owner token…</p>}
    {unlockError && <p role="alert" className="error">{unlockError}</p>}
  </section>
}
