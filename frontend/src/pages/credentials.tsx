import { PageHeading, Status } from '../components/forms'

export function CredentialsPage() {
  return <>
    <PageHeading title="Credentials">Encrypted credential store awaiting security review — no secrets stored yet.</PageHeading>
    <section aria-labelledby="connections"><h2 id="connections">Planned connections</h2>
      <div className="card-grid">
        {['Bluesky', 'GitHub', 'Vercel'].map(name => <article className="card" key={name}>
          <div className="row"><h3>{name}</h3><Status>Pending security review</Status></div>
          <p className="muted">Last used · —</p>
        </article>)}
      </div>
    </section>
  </>
}
