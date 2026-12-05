import { useState, type ReactNode } from 'react'
import type { Source } from '../types'
import { useWorkspace } from '../store'
import { externalHttpUrl } from '../lib/utils'
import { Button } from './ui/button'

export function PageHeading({ title, children, actions }: { title: string; children?: ReactNode; actions?: ReactNode }) {
  return <header className="page-heading">
    <div className="page-heading-row"><h1>{title}</h1>{actions}</div>
    {children && <p className="muted">{children}</p>}
  </header>
}

export function Panel({ title, children }: { title: string; children: ReactNode }) {
  return <section className="card" aria-label={title}><h2>{title}</h2>{children}</section>
}

export function Empty({ title, children }: { title: string; children: ReactNode }) {
  return <div className="card empty"><h3>{title}</h3><p>{children}</p></div>
}

export function Status({ children, tone = 'neutral' }: { children: ReactNode; tone?: string }) {
  return <span className="badge" data-tone={tone}>{children}</span>
}

export function Facts({ items }: { items: readonly (readonly [string, ReactNode])[] }) {
  return <dl className="facts">{items.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value || 'Unknown'}</dd></div>)}</dl>
}

export function Sources({ sources }: { sources: Source[] }) {
  if (sources.length === 0) return null
  return <ul className="sources">{sources.map((source, i) => {
    const url = externalHttpUrl(source.url)
    return <li key={i}>{url ? <a href={url} target="_blank" rel="noopener noreferrer">{source.title}</a> : <strong>{source.title}</strong>}<p>{source.evidence}</p></li>
  })}</ul>
}

export function JsonDetails({ title, value }: { title: string; value: unknown }) {
  return <details><summary>{title}</summary><pre>{JSON.stringify(value, null, 2)}</pre></details>
}

export function NoteInput({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  return <details className="disclosure"><summary>Add a decision note</summary>
    <label className="field">Optional rationale<input value={value} onChange={event => onChange(event.target.value)} maxLength={180}/></label>
  </details>
}

export type OwnerChoice = {
  label: string
  command: (note: string) => Record<string, unknown>
  primary?: boolean
  disabled?: boolean
  shortcut?: string
}

export function OwnerChoices({ choices, withNote = true }: { choices: OwnerChoice[]; withNote?: boolean }) {
  const { save, busy } = useWorkspace()
  const [note, setNote] = useState('')
  async function choose(choice: OwnerChoice) {
    if (await save(choice.command(note.trim()))) setNote('')
  }
  return <div className="owner-choices">
    <div className="inline">
      {choices.map(choice => <Button key={choice.label} variant={choice.primary ? 'default' : 'outline'}
        type="button" disabled={busy || choice.disabled} data-shortcut={choice.shortcut}
        aria-keyshortcuts={choice.shortcut?.toUpperCase()} onClick={() => void choose(choice)}>
        {choice.label} {choice.shortcut && <kbd>{choice.shortcut.toUpperCase()}</kbd>}
      </Button>)}
    </div>
    {withNote && <NoteInput value={note} onChange={setNote}/>}
  </div>
}
