import type { ReactNode } from 'react'

const number = new Intl.NumberFormat()
export const showNumber = (value?: number | null) => value == null ? '—' : number.format(value)

export function KpiStrip({ label, metrics }: {
  label: string
  metrics: readonly { label: string; value?: number | null; detail?: ReactNode }[]
}) {
  return <dl className="card kpis" aria-label={label}>
    {metrics.map(metric => <div className="kpi" key={metric.label}>
      <dt className="muted">{metric.label}</dt>
      <dd><strong>{showNumber(metric.value)}</strong>
        {metric.detail && <span className="muted">{metric.detail}</span>}</dd>
    </div>)}
  </dl>
}
