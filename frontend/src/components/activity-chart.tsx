import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { Button } from './ui/button'
import { MobileFold } from './subpage-nav'
import { showNumber } from './kpis'
import type { DailyActivity } from './monitoring'

const series = [
  { key: 'blog_views', label: 'Blog Views', mark: 'bar' },
  { key: 'bluesky_interactions', label: 'Bluesky Interactions', mark: 'line' },
  { key: 'tracked_posts', label: 'Tracked Posts', mark: 'dot' },
] as const
export const seriesKeys = series.map(item => item.key)
export const activityRanges = ['7d', '14d'] as const
export type ActivityRange = typeof activityRanges[number]

const dateLabel = new Intl.DateTimeFormat('en', { month: 'short', day: 'numeric', timeZone: 'UTC' })
const dayLabel = new Intl.DateTimeFormat('en', { day: 'numeric', timeZone: 'UTC' })
const axisNumber = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 })
const dayMs = 86_400_000

function calendarDays(history: DailyActivity[], range: number) {
  const today = Date.parse(new Date().toISOString().slice(0, 10))
  const byDate = new Map(history.map(row => [row.date, row]))
  return Array.from({ length: range }, (_, i) => {
    const date = new Date(today - (range - 1 - i) * dayMs).toISOString().slice(0, 10)
    return byDate.get(date) ?? { date, blog_views: null, bluesky_interactions: null, tracked_posts: null }
  })
}

function axisStep(values: (number | null)[]) {
  const highest = Math.max(0, ...values.map(value => value ?? 0))
  const power = 10 ** Math.floor(Math.log10(Math.max(1, highest / 3)))
  return Math.ceil(highest / (3 * power) || 1) * power
}

function ActivityPlot({ days, enabled }: { days: DailyActivity[]; enabled: boolean[] }) {
  const ref = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  const [active, setActive] = useState<number | null>(null)
  useEffect(() => {
    const element = ref.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) => setWidth(Math.floor(entry.contentRect.width)))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const height = 200
  const top = 16
  const bottom = 168
  const showBlogAxis = enabled[0] && days.some(row => row.blog_views !== null)
  const showBlueskyAxis = enabled[1] && days.some(row => row.bluesky_interactions !== null)
  const left = showBlogAxis ? 49 : 12
  const right = width - (showBlueskyAxis ? 49 : 12)
  const step = (right - left) / days.length
  const barWidth = Math.min(26, step * .62)
  const x = (i: number) => left + step * (i + .5)
  const blogStep = axisStep(days.map(row => row.blog_views))
  const blueskyStep = axisStep(days.map(row => row.bluesky_interactions))
  const y = (value: number, tick: number) => bottom - (bottom - top) * value / (tick * 3)
  const labelStep = Math.ceil(25 / step)
  const selected = active === null ? undefined : days[active]

  function point(event: PointerEvent<SVGSVGElement>) {
    const bounds = event.currentTarget.getBoundingClientRect()
    const position = (event.clientX - bounds.left) * width / bounds.width
    setActive(Math.min(days.length - 1, Math.max(0, Math.floor((position - left) / step))))
  }

  function key(event: KeyboardEvent<SVGSVGElement>) {
    if (event.key === 'Escape') { setActive(null); return }
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
    event.preventDefault()
    if (active === null) setActive(event.key === 'ArrowLeft' ? days.length - 1 : 0)
    else setActive(Math.min(days.length - 1, Math.max(0, active + (event.key === 'ArrowLeft' ? -1 : 1))))
  }

  return <div className="chart-wrap" ref={ref}>
    {step > 0 && <svg className="activity-plot" viewBox={'0 0 ' + width + ' ' + height}
      role="img" aria-label="Daily activity. Use left and right arrow keys to inspect dates."
      tabIndex={0} onKeyDown={key} onBlur={() => setActive(null)}
      onPointerMove={event => { if (event.pointerType === 'mouse') point(event) }}
      onPointerDown={point} onPointerLeave={event => { if (event.pointerType === 'mouse') setActive(null) }}>
      {[0, 1, 2, 3].map(tick => <g key={tick}>
        <line className="chart-gridline" x1={left} x2={right} y1={y(tick, 1)} y2={y(tick, 1)}/>
        {showBlogAxis && <text x={0} y={y(tick, 1) + 5}>{axisNumber.format(tick * blogStep)}</text>}
        {showBlueskyAxis && <text x={width} y={y(tick, 1) + 5} textAnchor="end">{axisNumber.format(tick * blueskyStep)}</text>}
      </g>)}
      {days.map((row, i) => {
        const previous = days[i - 1]?.bluesky_interactions
        const interaction = row.bluesky_interactions
        const views = row.blog_views
        const showDate = i === days.length - 1 || i % labelStep === 0 && i <= days.length - 1 - labelStep
        return <g key={row.date}>
          {enabled[0] && views !== null && <rect className="chart-bar" x={x(i) - barWidth / 2}
            y={Math.min(bottom - 1, y(views, blogStep))} width={barWidth} height={Math.max(1, bottom - y(views, blogStep))} rx={2}/>}
          {enabled[1] && interaction !== null && <>
            {previous != null && <line className="chart-line" x1={x(i - 1)} y1={y(previous, blueskyStep)}
              x2={x(i)} y2={y(interaction, blueskyStep)}/>}
            <circle className="chart-point" cx={x(i)} cy={y(interaction, blueskyStep)} r={3}/>
          </>}
          {enabled[2] && row.tracked_posts !== null && <circle className="chart-dot" cx={x(i)} cy={bottom - 7} r={4}/>}
          {showDate && <text x={x(i)} y={192} textAnchor="middle">{dayLabel.format(new Date(row.date))}</text>}
        </g>
      })}
      {active !== null && <line className="chart-crosshair" x1={x(active)} x2={x(active)} y1={top} y2={bottom}/>}
    </svg>}
    {selected && active !== null && <div className="chart-tooltip" role="status"
      style={{ left: x(active) + 10 + 244 <= width ? x(active) + 10 : Math.max(0, x(active) - 254) }}>
      <strong>{dateLabel.format(new Date(selected.date))} UTC</strong>
      <dl>{series.filter((_, i) => enabled[i]).map(({ key, label }) => <div className="row" key={key}>
        <dt>{label}</dt><dd>{showNumber(selected[key])}</dd>
      </div>)}</dl>
    </div>}
  </div>
}

export function ActivityChart({ history, range, setRange, hiddenSeries, setHiddenSeries, reset }: {
  history: DailyActivity[]; range: ActivityRange; setRange: (range: ActivityRange) => void
  hiddenSeries: string[]; setHiddenSeries: (keys: string[]) => void; reset?: () => void
}) {
  const enabled = seriesKeys.map(key => !hiddenSeries.includes(key))
  const days = calendarDays(history, range === '7d' ? 7 : 14)
  const observed = days.filter(row => series.some(item => row[item.key] !== null))
  const toggles = series.map(({ key, label, mark }, i) =>
    <Button key={key} type="button" variant="outline" aria-pressed={enabled[i]}
      onClick={() => setHiddenSeries(seriesKeys.filter(candidate =>
        candidate === key ? enabled[i] : hiddenSeries.includes(candidate)))}>
      <span className={'chart-swatch chart-' + mark} aria-hidden="true"/>{label}
    </Button>)

  return <figure className="card chart-card">
    <div className="row">
      <h2>Activity</h2>
      <div className="inline" role="group" aria-label="Chart date range">
        {activityRanges.map(value => <Button key={value} type="button" variant="outline"
          aria-pressed={range === value} onClick={() => setRange(value)}>{value}</Button>)}
      </div>
      <MobileFold className="mobile-series-fold" label="Series">
        <div className="mobile-fold-options" role="group" aria-label="Chart series">
          {toggles}
          {reset && <Button variant="outline" onClick={reset}>Reset</Button>}
        </div>
      </MobileFold>
      {reset && <Button className="chart-legend" variant="outline" onClick={reset}>Reset</Button>}
    </div>
    {observed.length < 2 ? <div className="chart-empty">
      <p className="muted">{observed.length === 0 ? 'No daily snapshots in this range.' :
        'One day of data. The chart appears once two days have snapshots.'}</p>
      {observed.length === 1 && <dl className="inline">
        {series.map(({ key, label }) => <div key={key}><dt>{label}</dt><dd>{showNumber(observed[0][key])}</dd></div>)}
      </dl>}
    </div> : <>
      <div className="inline chart-legend" role="group" aria-label="Chart series">
        {toggles}
      </div>
      {enabled.some(Boolean) ? <ActivityPlot key={range} days={days} enabled={enabled}/> :
        <p className="chart-empty muted">Select a series to show activity.</p>}
    </>}
    <figcaption className="muted">UTC days · Bluesky interactions sum the counters reported in each snapshot.</figcaption>
  </figure>
}
