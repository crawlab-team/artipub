import type { ReactNode } from 'react'

function safeLink(target: string) {
  try {
    const url = new URL(target, window.location.href)
    return ['http:', 'https:', 'mailto:'].includes(url.protocol) ? url.href : undefined
  } catch {
    return undefined
  }
}

function inline(text: string): ReactNode[] {
  const tokens = /\x60([^\x60\n]+)\x60|\[([^\[\]\n]+)\]\(([^\s()]+)\)|\*\*([^*\n]+)\*\*|__([^_\n]+)__|\*([^*\n]+)\*|_([^_\n]+)_/gu
  const parts: ReactNode[] = []
  let end = 0
  for (const token of text.matchAll(tokens)) {
    const [raw, code, label, target, strong, strongAlt, emphasis, emphasisAlt] = token
    const start = token.index
    if (start > end) parts.push(text.slice(end, start))
    if (code) {
      parts.push(<code key={start}>{code}</code>)
    } else if (label) {
      const href = safeLink(target)
      parts.push(href ? <a key={start} href={href} target="_blank" rel="noreferrer">{label}</a> : raw)
    } else if (strong || strongAlt) {
      parts.push(<strong key={start}>{inline(strong || strongAlt)}</strong>)
    } else {
      parts.push(<em key={start}>{inline(emphasis || emphasisAlt)}</em>)
    }
    end = start + raw.length
  }
  if (end < text.length) parts.push(text.slice(end))
  return parts
}

const fence = /^ {0,3}(\x60{3,}|~{3,})\s*([^\s]*)/u
const heading = /^ {0,3}(#{1,6})\s+(.+)$/u
const rule = /^ {0,3}(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/u
const listItem = /^ {0,3}([-*+]|\d{1,9}[.)])\s+(.+)$/u
const quote = /^ {0,3}> ?(.*)$/u
const headings = ['h1', 'h2', 'h3', 'h4', 'h5', 'h6'] as const

function startsBlock(line: string) {
  return !line.trim() || fence.test(line) || heading.test(line) || rule.test(line) || listItem.test(line) || quote.test(line)
}

export function MarkdownPreview({ markdown, label = 'Markdown preview' }: { markdown: string; label?: string }) {
  const lines = markdown.split(/\r\n?|\n/u)
  const blocks: ReactNode[] = []
  let i = 0
  while (i < lines.length) {
    const line = lines[i]
    const index = i++
    if (!line.trim()) continue
    const opening = line.match(fence)
    const title = line.match(heading)
    const firstItem = line.match(listItem)
    const firstQuote = line.match(quote)

    if (opening) {
      const [markers, language] = opening.slice(1)
      const closing = new RegExp(`^ {0,3}${markers[0]}{${markers.length},}\\s*$`, 'u')
      const body: string[] = []
      while (i < lines.length && !closing.test(lines[i])) body.push(lines[i++])
      if (i < lines.length) i++
      blocks.push(<div className="markdown-code" key={index}>
        {language && <span className="code-language">{language}</span>}
        <pre><code>{body.join('\n')}</code></pre>
      </div>)
    } else if (title) {
      const Heading = headings[title[1].length - 1]
      blocks.push(<Heading key={index}>{inline(title[2].replace(/\s+#+\s*$/u, ''))}</Heading>)
    } else if (rule.test(line)) {
      blocks.push(<hr key={index}/>)
    } else if (firstItem) {
      const ordered = /^\d/u.test(firstItem[1])
      const List = ordered ? 'ol' : 'ul'
      const items = [firstItem[2]]
      while (i < lines.length) {
        const item = lines[i].match(listItem)
        if (!item || /^\d/u.test(item[1]) !== ordered || rule.test(lines[i])) break
        items.push(item[2])
        i++
      }
      blocks.push(<List key={index} start={ordered ? Number.parseInt(firstItem[1], 10) : undefined}>
        {items.map((item, n) => <li key={n}>{inline(item)}</li>)}
      </List>)
    } else if (firstQuote) {
      const body = [firstQuote[1]]
      while (i < lines.length) {
        const next = lines[i].match(quote)
        if (!next) break
        body.push(next[1])
        i++
      }
      blocks.push(<blockquote key={index}>{body.map((part, n) => <p key={n}>{inline(part)}</p>)}</blockquote>)
    } else {
      const paragraph = [line]
      while (i < lines.length && !startsBlock(lines[i])) paragraph.push(lines[i++])
      blocks.push(<p key={index}>{inline(paragraph.join(' '))}</p>)
    }
  }
  return <div className="markdown-preview" role="region" aria-label={label}>
    {blocks.length > 0 ? blocks : <p className="muted-copy">Markdown will appear here as you write.</p>}
  </div>
}
