import { Link } from '@tanstack/react-router'
import { PageHeading } from '../components/forms'
import { DestinationBadge } from '../components/publishing'
import { inFlight, live, usePublishingView } from '../lib/publishing-view'
import { externalHttpsUrl } from '../lib/utils'

export function CampaignsPage() {
  const view = usePublishingView()
  const titles = new Map(view.articles.map(article => [article.id, article.title]))
  const destinations = view.destinations.filter(destination => inFlight(destination) || live(destination))
  return <>
    <PageHeading title="Campaigns">Follow publishing work and open recorded live posts.</PageHeading>
    <section className="card" aria-labelledby="campaign-status">
      <h2 id="campaign-status">Publishing status</h2>
      {view.loading ? <p role="status">Loading publishing status…</p> :
        view.error ? <p className="error" role="alert">{view.error.message}</p> :
          destinations.length === 0 ? <p className="muted">No in-flight or published destinations yet.</p> :
            <ul className="compact-list">
              {destinations.map(destination => {
                const { item } = destination
                const url = externalHttpsUrl(item.public_url)
                const title = item.article_id ? titles.get(item.article_id) ?? item.article_id :
                  item.video_id ? 'Video · ' + item.video_id : destination.name
                return <li className="row" key={item.attempt_id}>
                  {item.article_id ? <Link to="/articles/$id" params={{ id: item.article_id }}>{title}</Link> : <span>{title}</span>}
                  <div className="inline"><DestinationBadge destination={destination} named/>
                    {url && <a href={url} target="_blank" rel="noopener noreferrer">Open live</a>}</div>
                </li>
              })}
            </ul>}
    </section>
    <p className="muted">One-tap phone handoff packs and tracking across nine campaign channels are planned in <a href="https://github.com/onsager-ai/kirzner/pull/240">#240</a>.</p>
  </>
}
