import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Field, Form, JsonDetails, Select, text } from '../components/forms'
import { Icon } from '../components/icons'
import { MarkdownPreview } from '../components/markdown-preview'
import { Button } from '../components/ui/button'
import { Card } from '../components/ui/card'
import { recordPublication, type Platform, type PublishStatusItem, type PublishState } from '../lib/articles-api'
import { articlesQuery, bundleQuery, modeLabels, platformsQuery, publishStateLabels, publishStatusQuery } from '../lib/publishing-queries'
import { externalHttpsUrl } from '../lib/utils'
import { useWorkspace } from '../store'

const stateFilters = ['all', 'packaged', 'prepared_in_editor', 'verified_draft', 'unknown', 'confirmed_public'] as const
const evidenceKinds = [
  { value: '', label: 'Choose evidence kind' },
  { value: 'operator_live', label: 'Observed in a live editor' },
  { value: 'synthetic', label: 'Synthetic test evidence' },
]

function publicationKey(item: PublishStatusItem) {
  return JSON.stringify([item.experiment_id, item.proposal_version, item.package_digest])
}

export function PublishingPage() {
  const status = useQuery(publishStatusQuery)
  const platforms = useQuery(platformsQuery)
  const articles = useQuery(articlesQuery)
  const [search, setSearch] = useState('')
  const [platformFilter, setPlatformFilter] = useState('')
  const [stateFilter, setStateFilter] = useState<(typeof stateFilters)[number]>('all')
  const [expanded, setExpanded] = useState<string | null>(null)

  const catalog = platforms.data?.platforms ?? []
  const platformById = new Map(catalog.map(platform => [platform.id, platform]))
  const titles = new Map(articles.data?.articles.map(article => [article.id, article.title]))
  const items = status.data?.items ?? []
  const revision = status.data?.workspace_revision ?? 0
  const latestByPackage = new Map(items.map(item => [publicationKey(item), item.attempt_id]))
  const query = search.trim().toLowerCase()
  const visible = items.filter(item => (
    (!platformFilter || item.platform === platformFilter)
    && (stateFilter === 'all' || item.state === stateFilter)
    && [item.article_id, item.attempt_id, item.article_id && titles.get(item.article_id)]
      .some(value => value?.toLowerCase().includes(query))
  )).reverse()
  const count = (state: PublishState) => items.filter(item => item.state === state).length
  const stats = [
    { label: 'Total Packages', value: items.length, state: 'packaged' },
    { label: 'Prepared in Editor', value: count('prepared_in_editor'), state: 'prepared_in_editor' },
    { label: 'Verified Drafts', value: count('verified_draft'), state: 'verified_draft' },
    { label: 'Confirmed Public', value: count('confirmed_public'), state: 'confirmed_public' },
    { label: 'Unresolved Unknowns', value: items.filter(item => item.unresolved_unknown).length, state: 'unknown' },
  ]
  const error = status.error ?? platforms.error ?? articles.error

  return <div className="publishing-page">
    <header className="publishing-heading">
      <div><h1>Publishing Dashboard</h1><p>Inspect packages, track drafts, and record public URLs.</p></div>
      <Button asChild variant="outline"><Link to="/platforms"><Icon name="platforms"/>View Platforms</Link></Button>
    </header>

    {(status.isPending || platforms.isPending || articles.isPending) && <p role="status">Loading publishing dashboard…</p>}
    {error && <p role="alert" className="error">{error.message}</p>}
    {status.data && <>
      <section className="article-stats dashboard-stats" aria-label="Publishing summary">
        {stats.map(({ label, value, state }) => <Card key={label} className="dashboard-stat" data-state={state}>
          <dl><dt className="stat-label">{label}</dt><dd><strong>{value}</strong></dd></dl>
        </Card>)}
      </section>

      {items.length === 0 ? <Card className="dashboard-empty">
        <Icon name="package" width={28} height={28}/>
        <h2>No publication packages</h2>
        <p>Write an article and choose where to package it.</p>
        <Button asChild><Link to="/articles/new"><Icon name="plus"/>Write &amp; Package</Link></Button>
      </Card> : <>
        <Card className="dashboard-filters">
          <div className="dashboard-filter-fields">
            <label className="field">
              <span>Search packages</span>
              <input type="search" placeholder="Article title, ID, or attempt" value={search} onChange={event => setSearch(event.target.value)}/>
            </label>
            <label className="field">
              <span>Platform</span>
              <select aria-label="Platform" value={platformFilter} onChange={event => setPlatformFilter(event.target.value)}>
                <option value="">All platforms</option>
                {catalog.map(platform => <option key={platform.id} value={platform.id}>{platform.name}</option>)}
              </select>
            </label>
          </div>
          <div className="dashboard-state-filters" role="group" aria-label="Lifecycle state">
            {stateFilters.map(state => <button type="button" key={state} aria-pressed={stateFilter === state}
              onClick={() => setStateFilter(state)}>{state === 'all' ? 'All' : publishStateLabels[state]}</button>)}
          </div>
        </Card>

        <section aria-labelledby="publication-attempts">
          <div className="dashboard-list-heading">
            <h2 id="publication-attempts">Publication attempts</h2>
            <span>{visible.length} of {items.length}</span>
          </div>
          <div className="publication-list">
            {visible.length === 0 && <Card><p className="muted-copy">No packages match these filters.</p></Card>}
            {visible.map(item => <PublicationRow key={item.attempt_id} item={item}
              title={(item.article_id && titles.get(item.article_id)) || item.article_id || item.attempt_id}
              platform={item.platform ? platformById.get(item.platform) : undefined}
              latest={latestByPackage.get(publicationKey(item)) === item.attempt_id}
              revision={revision}
              expanded={expanded === item.attempt_id}
              toggle={() => setExpanded(expanded === item.attempt_id ? null : item.attempt_id)}/>)}
          </div>
        </section>
      </>}
    </>}
  </div>
}

function PublicationRow({ item, title, platform, latest, revision, expanded, toggle }: {
  item: PublishStatusItem
  title: string
  platform: Platform | undefined
  latest: boolean
  revision: number
  expanded: boolean
  toggle: () => void
}) {
  const platformName = platform?.name ?? item.platform ?? 'Platform unavailable'
  const publicUrl = externalHttpsUrl(item.public_url)
  const draftUrl = externalHttpsUrl(item.draft_url)
  const editorUrl = externalHttpsUrl(platform?.editor_url)

  return <article className="publication-row" aria-label={`${title} · ${platformName} · ${item.attempt_id}`}>
    <div className="publication-row-summary">
      <div>
        <h3>{item.article_id ? <Link to="/articles/$id" params={{ id: item.article_id }}>{title}</Link> : title}</h3>
        <code className="publication-attempt-id">{item.attempt_id}</code>
      </div>
      <div className="publication-row-stack">
        <strong>{platformName}</strong>
        {platform && <span className="studio-badge" data-mode={platform.mode}>{modeLabels[platform.mode]}</span>}
      </div>
      <div className="publication-row-stack">
        <span className="studio-badge" data-state={item.state}>{publishStateLabels[item.state]}</span>
        {item.unresolved_unknown && item.state !== 'unknown' && <span className="studio-badge" data-state="unknown">Unresolved unknown</span>}
        <span className="publication-version">Proposal {item.proposal_version === null ? 'unavailable' : `v${item.proposal_version}`}
          {item.stale && <span className="studio-badge" data-state="unknown">Stale</span>}
        </span>
      </div>
      <div className="publication-row-stack">
        {publicUrl ? <a href={publicUrl} target="_blank" rel="noopener noreferrer" className="publication-url">Public URL <Icon name="external"/> <span>{publicUrl}</span></a>
          : <>
            {item.draft_id && <span>Draft ID <code>{item.draft_id}</code></span>}
            {draftUrl && <a href={draftUrl} target="_blank" rel="noopener noreferrer" className="publication-url">Draft URL <Icon name="external"/> <span>{draftUrl}</span></a>}
            {!item.draft_id && !draftUrl && <span className="publication-version">No URL recorded</span>}
          </>}
      </div>
      <Button type="button" variant="outline" size="sm" aria-expanded={expanded}
        aria-controls={expanded ? `publication-${item.attempt_id}` : undefined} onClick={toggle}>
        {expanded ? 'Close Actions' : 'Inspect & Actions'}
      </Button>
    </div>
    {expanded && <div id={`publication-${item.attempt_id}`} className="publication-workspace">
      <section className="publication-panel" aria-label="Bundle preview">
        <div className="publication-panel-heading">
          <h4>Publication bundle</h4>
          {editorUrl && <Button asChild variant="outline" size="sm"><a href={editorUrl} target="_blank" rel="noopener noreferrer">
            Open Platform Editor<Icon name="external"/>
          </a></Button>}
        </div>
        {item.article_id && item.platform
          ? <PublicationBundle item={item} articleId={item.article_id} platform={item.platform}/>
          : <p className="muted-copy">This attempt has no browser bundle. For a CLI package, use its export directory.</p>}
      </section>
      {platform?.supervised_draft && <DraftActions item={item} revision={revision}/>}
      <PublicUrlRecord item={item} latest={latest}/>
    </div>}
  </article>
}

function PublicationBundle({ item, articleId, platform }: { item: PublishStatusItem; articleId: string; platform: string }) {
  const bundle = useQuery(bundleQuery(articleId, platform, item.attempt_id, item.package_digest))
  const [copyNotice, setCopyNotice] = useState('')

  async function copy(content: string, label: string) {
    try {
      await navigator.clipboard.writeText(content)
      setCopyNotice(`${label} copied.`)
    } catch {
      setCopyNotice(`Could not copy ${label}. Check your browser’s clipboard permissions.`)
    }
  }

  if (bundle.isPending) return <p role="status">Reading bundle…</p>
  const contents = bundle.data
  if (!contents) return <p className="muted-copy">
    {bundle.error?.message} The browser serves the latest stored bundle. For a CLI package, use its export directory.
  </p>

  return <div className="publication-bundle">
    <div className="button-group">
      <Button type="button" size="sm" variant="outline" onClick={() => void copy(contents.article_md, 'Markdown')}><Icon name="copy"/>Copy Markdown</Button>
      {contents.article_html !== null && <Button type="button" size="sm" variant="outline"
        onClick={() => void copy(contents.article_html ?? '', 'HTML')}><Icon name="copy"/>Copy HTML</Button>}
    </div>
    {copyNotice && <p role="status">{copyNotice}</p>}
    <details><summary>article.md</summary><MarkdownPreview label="Packaged Markdown" markdown={contents.article_md}/></details>
    <details><summary>checklist.md</summary><MarkdownPreview label="Publishing checklist" markdown={contents.checklist_md}/></details>
    {contents.supervised_draft && <JsonDetails title="supervised-draft.json" value={contents.supervised_draft}/>}
  </div>
}

function DraftActions({ item, revision }: { item: PublishStatusItem; revision: number }) {
  const { save, latestWorkspace, busy } = useWorkspace()
  const client = useQueryClient()
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const digest = item.package_digest
  const prepared = item.state === 'prepared_in_editor'
  const canPrepare = item.state === 'packaged' || prepared || item.state === 'reconciled'
  const command = (data: FormData, type: string) => ({
    type,
    attempt_id: item.attempt_id,
    version: item.proposal_version,
    package_digest: digest,
    evidence_kind: text(data, 'evidence_kind'),
  })
  const evidence = <Select name="evidence_kind" label="Evidence kind" options={evidenceKinds}/>

  async function apply(value: Record<string, unknown>) {
    setError('')
    setSaving(true)
    try {
      if (latestWorkspace().revision < revision) await client.refetchQueries({ queryKey: ['workspace'] })
      await save(value)
      await client.invalidateQueries({ queryKey: publishStatusQuery.queryKey })
    } finally {
      setSaving(false)
    }
  }

  return <section className="publication-panel" aria-label="Supervised draft lifecycle">
    <h4>Supervised draft lifecycle</h4>
    <p className="muted-copy">Use your own logged-in editor. Live draft persistence is unverified until an owner check.</p>
    {item.unresolved_unknown ? <>
      <p className="draft-stop">Reconcile the unknown outcome before retrying.</p>
      <Form submit="Reconcile unknown" busy={busy || saving} onSubmit={data => apply({
        type: 'reconcile_draft', attempt_id: item.attempt_id, note: text(data, 'note'),
        readback_evidence: text(data, 'readback_evidence'), evidence_kind: text(data, 'evidence_kind'),
      })}>
        <Field name="note" label="Reconciliation note"/>
        <Field name="readback_evidence" label="Read-back evidence"/>
        {evidence}
      </Form>
    </> : item.stale ? <p className="draft-stop">Use a package for the current approved proposal to record new draft activity.</p>
      : canPrepare && digest && item.proposal_version !== null && <>
        {error && <p role="alert" className="error">{error}</p>}
        {!prepared && <details>
          <summary>Prepare in editor</summary>
          <Form submit="Prepare in editor" busy={busy || saving} onSubmit={data => apply({
            ...command(data, 'prepare_draft'), overwrite_check: text(data, 'overwrite_check'), evidence: text(data, 'evidence'),
          })}>
            <Select name="overwrite_check" label="Overwrite check" options={[
              { value: '', label: 'Choose what you found' },
              { value: 'empty', label: 'Editor was empty' },
              { value: 'matching_digest', label: 'Existing content matched the package digest' },
            ]}/>
            {evidence}
            <Field name="evidence" label="Preparation note"/>
          </Form>
        </details>}
        {prepared && <details>
          <summary>Verify saved draft</summary>
          <p className="muted-copy">{item.platform === 'wechat_oa'
            ? 'Explicitly save and reopen the article from Draft Box. Check the title, summary, body, and images.'
            : 'Reopen the saved draft and check its title and content against the package.'}</p>
          <Form submit="Verify saved draft" busy={busy || saving} onSubmit={data => {
            const readback = text(data, 'readback_digest').trim()
            const url = text(data, 'draft_url').trim()
            if (readback !== digest) return setError('The read-back digest must match the package digest.')
            if (url && !externalHttpsUrl(url)) return setError('Enter an absolute HTTPS draft URL.')
            return apply({
              ...command(data, 'verify_draft'), draft_id: text(data, 'draft_id').trim(), draft_url: url || null,
              readback_digest: readback, note: text(data, 'note').trim() || null,
            })
          }}>
            <Field name="draft_id" label="Saved draft ID" short/>
            <Field name="draft_url" label="Saved draft URL" short required={false}/>
            <Field name="readback_digest" label="Read-back digest" value={digest} short/>
            {evidence}
            <Field name="note" label="Verification note" required={false}/>
          </Form>
        </details>}
        <details>
          <summary>Record unknown or conflict</summary>
          <Form submit="Record unknown outcome" busy={busy || saving} onSubmit={data => apply({
            ...command(data, 'unknown_draft'), reason: `${text(data, 'reason')} — ${text(data, 'note').trim()}`,
          })}>
            <Select name="reason" label="Reason" options={[
              { value: '', label: 'Choose a reason' },
              { value: 'populated_conflict', label: 'Editor contained different content' },
              { value: 'persistence_unclear', label: 'Draft persistence is unclear' },
              { value: 'other', label: 'Other unknown outcome' },
            ]}/>
            {evidence}
            <Field name="note" label="Unknown outcome note"/>
          </Form>
        </details>
      </>}
  </section>
}

function PublicUrlRecord({ item, latest }: { item: PublishStatusItem; latest: boolean }) {
  const client = useQueryClient()
  const { busy } = useWorkspace()
  const { experiment_id, proposal_version, package_digest } = item
  const record = useMutation({
    mutationFn: async (url: string) => {
      if (!externalHttpsUrl(url)) throw new Error('Enter an absolute HTTPS public URL.')
      if (!experiment_id || proposal_version === null || !package_digest) throw new Error('This attempt has no linked publication package.')
      return recordPublication({ experiment_id, version: proposal_version, package_digest, url })
    },
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: ['workspace'] }),
        client.invalidateQueries({ queryKey: publishStatusQuery.queryKey }),
      ])
    },
  })

  return <section className="publication-panel" aria-label="Operator publication record">
    <h4>Operator publication record</h4>
    <p>Kirzner never auto-submits. Record a public URL only after you manually publish.</p>
    {item.state === 'confirmed_public' ? <p className="publication-version">Public URL recorded.</p>
      : item.unresolved_unknown ? <p className="draft-stop">Reconcile the unknown draft outcome before recording publication.</p>
      : item.stale ? <p className="draft-stop">This package belongs to an older proposal. Record historical action evidence in the experiment workspace.</p>
      : !latest ? <p className="draft-stop">A newer attempt has the same package digest and proposal version. Record the URL on that attempt.</p>
      : experiment_id && proposal_version !== null && package_digest && <>
        {record.error && <p role="alert" className="error">{record.error.message}</p>}
        <Form submit="Record confirmed public URL" busy={record.isPending || busy}
          onSubmit={data => record.mutate(text(data, 'public_url').trim())}>
          <label className="field wide"><span>Public HTTPS URL</span><input name="public_url" type="url" placeholder="https://" required/></label>
        </Form>
      </>}
  </section>
}
