import { useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useLocation, useNavigate } from '@tanstack/react-router'
import { Icon } from '../components/icons'
import { MarkdownPreview } from '../components/markdown-preview'
import { Button } from '../components/ui/button'
import { Card } from '../components/ui/card'
import { createArticle, getArticlePackage, packageArticle, updateArticle, type Article, type ArticleInput, type PackagedPlatform, type Platform } from '../lib/articles-api'
import { articleQuery, articlesQuery, modeLabels, platformGroups, platformsQuery, publishStatusQuery } from '../lib/publishing-queries'

const emptyArticle: ArticleInput = { title: '', summary: null, body_markdown: '', tags: [], category: null, cover: null }
const editorViews = ['Write', 'Split', 'Preview'] as const

type SaveFeedback = {
  notice: string
  error: string
  packages: PackagedPlatform[]
}

type EditorTransition = { feedback: SaveFeedback; selected: string[] }

function articleInput(article?: Article): ArticleInput {
  if (!article) return emptyArticle
  const { title, summary, body_markdown, tags, category, cover } = article
  return { title, summary, body_markdown, tags, category, cover }
}

export function ArticleEditorPage({ id }: { id?: string }) {
  return id ? <SavedArticleEditor id={id}/> : <ArticleEditor/>
}

function SavedArticleEditor({ id }: { id: string }) {
  const article = useQuery(articleQuery(id))
  if (article.isPending) return <p role="status">Loading article…</p>
  if (!article.data) return <div className="publishing-page">
    <Link to="/articles">Back to articles</Link>
    <p role="alert" className="error">{article.error?.message}</p>
  </div>
  return <ArticleEditor article={article.data}/>
}

function ArticleEditor({ article }: { article?: Article }) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const location = useLocation()
  const carried = (location.state as typeof location.state & { articleEditor?: EditorTransition }).articleEditor
  const catalog = useQuery(platformsQuery)
  const [saved, setSaved] = useState(() => articleInput(article))
  const [draft, setDraft] = useState(saved)
  const [tagText, setTagText] = useState(saved.tags.join(', '))
  const [view, setView] = useState<(typeof editorViews)[number]>('Write')
  const [selected, setSelected] = useState<string[]>(() => carried?.selected ?? [])
  const [feedback, setFeedback] = useState<SaveFeedback>(() => carried?.feedback ?? { notice: '', error: '', packages: [] })
  const [busy, setBusy] = useState(false)
  const [inspection, setInspection] = useState<string | null>(null)
  const mounted = useRef(false)
  const packaging = useRef<HTMLElement>(null)
  useEffect(() => {
    mounted.current = true
    return () => { mounted.current = false }
  }, [])
  useEffect(() => {
    if (location.hash === 'packaging') packaging.current?.scrollIntoView()
  }, [location.hash])

  const platforms = catalog.data?.platforms
  const names = new Map(platforms?.map(platform => [platform.id, platform.name] as const))

  async function save(withPackages: boolean) {
    const input = { ...draft, tags: tagText === saved.tags.join(', ') ? saved.tags : tagText.split(',').map(tag => tag.trim()).filter(Boolean) }
    const next: SaveFeedback = { notice: '', error: '', packages: [] }
    let id = article?.id
    setBusy(true)
    try {
      if (!id || !withPackages || JSON.stringify(saved) !== JSON.stringify(input)) {
        const updated = id ? await updateArticle(id, input) : await createArticle(input)
        id = updated.id
        const values = articleInput(updated)
        setSaved(values)
        setDraft(values)
        setTagText(values.tags.join(', '))
        client.setQueryData(articleQuery(id).queryKey, updated)
        void client.invalidateQueries({ queryKey: articlesQuery.queryKey })
        next.notice = 'Article saved.'
      }
      if (withPackages) {
        const result = await packageArticle(id, selected)
        next.packages = result.packages
        next.notice = next.notice ? 'Article saved. Packages prepared.' : 'Packages prepared.'
        void client.invalidateQueries({ queryKey: publishStatusQuery.queryKey })
        void client.invalidateQueries({ queryKey: ['workspace'] })
      }
    } catch (error) {
      next.error = error instanceof Error ? error.message : String(error)
    } finally {
      setBusy(false)
      setInspection(null)
      setFeedback(next)
    }
    if (!article && id && mounted.current) {
      await navigate({
        to: '/articles/$id',
        params: { id },
        replace: true,
        hash: withPackages ? 'packaging' : '',
        state: previous => ({ ...previous, articleEditor: { feedback: next, selected } }),
      })
    }
  }

  return <div className="publishing-page">
    <div className="publishing-heading">
      <div><h1>{article ? 'Edit Article' : 'New Article'}</h1><p>Write once in Markdown and prepare a local bundle for each selected platform.</p></div>
      <Button asChild size="sm" variant="outline"><Link to="/articles"><Icon name="arrow"/>Back to articles</Link></Button>
    </div>

    <form onSubmit={event => { event.preventDefault(); void save(false) }}>
      <fieldset className="article-editor-layout" disabled={busy}>
        <div className="editor-main">
          <Card className="article-details">
            <h2>Article details</h2>
            <label>Title<input required value={draft.title} onChange={event => setDraft({ ...draft, title: event.target.value })} placeholder="Enter an article title"/></label>
            <label>Summary<textarea rows={2} value={draft.summary ?? ''} onChange={event => setDraft({ ...draft, summary: event.target.value || null })} placeholder="What is this article about?"/></label>
            <div className="article-metadata">
              <label>Category<input value={draft.category ?? ''} onChange={event => setDraft({ ...draft, category: event.target.value || null })}/></label>
              <label>Tags<input value={tagText} onChange={event => setTagText(event.target.value)} placeholder="Separate tags with commas"/></label>
            </div>
            <label>Cover path or label<input value={draft.cover ?? ''} onChange={event => setDraft({ ...draft, cover: event.target.value || null })} placeholder="Optional"/></label>
          </Card>

          <Card className="markdown-card">
            <div className="markdown-toolbar">
              <h2>Markdown</h2>
              <div role="group" aria-label="Markdown view" className="view-switch">
                {editorViews.map(option => <button key={option} type="button" aria-pressed={view === option}
                  onClick={() => setView(option)}>{option}</button>)}
              </div>
            </div>
            <div className="markdown-panes" data-split={view === 'Split'}>
              {view !== 'Preview' && <textarea aria-label="Markdown body" className="markdown-input" spellCheck={false}
                value={draft.body_markdown} onChange={event => setDraft({ ...draft, body_markdown: event.target.value })}
                placeholder="Start writing in Markdown…"/>}
              {view !== 'Write' && <MarkdownPreview markdown={draft.body_markdown}/>}
            </div>
          </Card>
        </div>

        <Card ref={packaging} id="packaging" className="package-panel">
          <h2>Multi-Platform Draft Packaging</h2>
          <p className="policy-note">Draft-first only: packaging prepares local bundles and draft contracts. Live editor persistence is unverified until an owner-approved check; final publication always stays operator-controlled.</p>
          {catalog.isPending && <p role="status">Loading platforms…</p>}
          {catalog.error && <p className="error" role="alert">{catalog.error.message}</p>}
          {platforms && platformGroups.map(group => {
            const groupPlatforms = platforms.filter(platform => platform.mode === group.mode)
            return <fieldset className="platform-group" key={group.mode}>
              <legend>{group.label} ({groupPlatforms.length}{group.mode === 'supervised_draft' && ' CN'})</legend>
              <div className="platform-options">
                {groupPlatforms.map(platform => <PlatformOption key={platform.id} platform={platform} checked={selected.includes(platform.id)}
                  onToggle={() => setSelected(current => current.includes(platform.id) ? current.filter(id => id !== platform.id) : [...current, platform.id])}/>)}
              </div>
            </fieldset>
          })}
          <div className="package-actions">
            <Button type="submit" variant="outline">Save Article</Button>
            <Button type="button" disabled={selected.length === 0} onClick={event => {
              if (event.currentTarget.form?.reportValidity()) void save(true)
            }}><Icon name="package"/>Package Selected Platforms</Button>
          </div>
          {busy && <p role="status">Working…</p>}
          {feedback.notice && <p role="status" className="save-notice">{feedback.notice}</p>}
          {feedback.error && <p className="error" role="alert">{feedback.error}</p>}
          {article && feedback.packages.length > 0 && <section className="package-results" aria-label="Packaged results">
            <h3>Packaged results</h3>
            {feedback.packages.map(item => {
              const mode = item.supervised_draft ? 'supervised_draft' : 'manual_only'
              const expanded = inspection === item.attempt_id
              return <article className="package-result" key={item.attempt_id} aria-label={names.get(item.platform) ?? item.platform}>
                <div className="platform-title">
                  <strong>{names.get(item.platform) ?? item.platform}</strong>
                  <span className="studio-badge" data-mode={mode}>{modeLabels[mode]}</span>
                </div>
                <dl>
                  <dt>Attempt ID</dt><dd><code>{item.attempt_id}</code></dd>
                  <dt>Package digest</dt><dd><code>{item.package_digest}</code></dd>
                </dl>
                <div className="button-group">
                  {item.editor_url && <Button asChild size="sm" variant="outline"><a href={item.editor_url} target="_blank" rel="noreferrer">
                    Open editor<Icon name="external"/>
                  </a></Button>}
                  <Button type="button" size="sm" variant="outline" aria-expanded={expanded}
                    onClick={() => setInspection(expanded ? null : item.attempt_id)}>{expanded ? 'Close Bundle' : 'Inspect Bundle'}</Button>
                </div>
                {expanded && <BundleInspector articleId={article.id} item={item}/>}
              </article>
            })}
          </section>}
        </Card>
      </fieldset>
    </form>
  </div>
}

function PlatformOption({ platform, checked, onToggle }: { platform: Platform; checked: boolean; onToggle: () => void }) {
  return <div className="platform-option" data-selected={checked}>
    <div className="platform-title">
      <label><input type="checkbox" aria-label={platform.name} checked={checked} onChange={onToggle}/><span>{platform.name}</span></label>
      <span className="studio-badge" data-mode={platform.mode}>{modeLabels[platform.mode]}</span>
    </div>
    {platform.editor_url && <a className="platform-editor-link" href={platform.editor_url} target="_blank" rel="noreferrer"
      aria-label={`Open ${platform.name} editor`}>Editor <Icon name="external" width="13" height="13"/></a>}
    {!platform.supervised_draft && <p>{platform.id === 'v2ex' ? 'Manual only — never automated' : platform.notes}</p>}
  </div>
}

function BundleInspector({ articleId, item }: { articleId: string; item: PackagedPlatform }) {
  const [view, setView] = useState<'Markdown' | 'Checklist'>('Markdown')
  const [copyNotice, setCopyNotice] = useState('')
  const bundle = useQuery({
    queryKey: ['article-package', articleId, item.platform, item.attempt_id],
    queryFn: async () => {
      const result = await getArticlePackage(articleId, item.platform)
      if (result.attempt_id !== item.attempt_id || result.package_digest !== item.package_digest) {
        throw new Error('A newer bundle exists for this platform. Package again to inspect the current bundle.')
      }
      return result
    },
    retry: false,
  })

  const contents = bundle.data

  async function copy(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text)
      setCopyNotice(`${label} copied.`)
    } catch {
      setCopyNotice(`Could not copy ${label}. Check your browser’s clipboard permissions.`)
    }
  }

  return <div className="bundle-inspector" role="region" aria-label="Bundle preview">
    {bundle.isPending && <p role="status">Reading bundle…</p>}
    {bundle.error && <p className="error" role="alert">{bundle.error.message}</p>}
    {contents && <>
      <div className="button-group">
        <Button type="button" size="sm" variant="outline" onClick={() => void copy(contents.article_md, 'Markdown')}><Icon name="copy"/>Copy Markdown</Button>
        {contents.article_html !== null && <Button type="button" size="sm" variant="outline"
          onClick={() => void copy(contents.article_html ?? '', 'WeChat HTML')}><Icon name="copy"/>Copy WeChat HTML</Button>}
      </div>
      {copyNotice && <p role="status">{copyNotice}</p>}
      <div role="group" aria-label="Bundle view" className="view-switch">
        {(['Markdown', 'Checklist'] as const).map(option => <button key={option} type="button" aria-pressed={view === option}
          onClick={() => setView(option)}>{option}</button>)}
      </div>
      <MarkdownPreview label={view === 'Markdown' ? 'Packaged Markdown' : 'Publishing checklist'}
        markdown={view === 'Markdown' ? contents.article_md : contents.checklist_md}/>
    </>}
  </div>
}
