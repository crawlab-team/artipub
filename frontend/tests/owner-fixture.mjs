import { execFile, spawn } from 'node:child_process'
import { createHash, randomBytes, randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { setTimeout } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

const binary = process.env.KIRZNER_TEST_BINARY || fileURLToPath(new URL('../../target/debug/kirzner', import.meta.url))
const frontend = process.env.KIRZNER_FRONTEND_DIR || fileURLToPath(new URL('../dist/', import.meta.url))
const exec = promisify(execFile)
const stamp = '2026-11-30T11:00:00.000Z'

export const articlePostUrl = 'https://example.com/posts/synthetic-monitored-article'

export async function withOwnerFixture(verify) {
  const directory = await mkdtemp(join(tmpdir(), 'kirzner-owner-journey-'))
  let app
  let exited
  try {
    const key = randomBytes(32)
    const env = {
      ...process.env,
      KIRZNER_DATA_DIR: directory,
      KIRZNER_FRONTEND_DIR: frontend,
      KIRZNER_MASTER_KEY: key.toString('hex'),
    }
    delete env.KIRZNER_MASTER_KEY_PREVIOUS
    const { stdout } = await exec(binary, ['credentials', 'issue-token', '--scope', 'owner', '--actor', 'synthetic-owner'], { env })
    await exec(binary, ['credentials', 'list'], { env })

    const db = new DatabaseSync(join(directory, 'kirzner.sqlite3'))
    const credentialId = randomUUID()
    try {
      const kekId = createHash('sha256').update(key).digest('hex')
      db.exec('BEGIN')
      db.prepare(`
        INSERT INTO credentials
          (id, provider, account_label, kind, status, expires_at, last_used_at, last_checked_at, last_error_summary,
           current_version, created_at, updated_at)
        VALUES (?, 'github', 'synthetic-reviewer', 'api_token', 'failed', ?, ?, ?,
                'Provider rejected credential authentication', 1, ?, ?)
      `).run(credentialId, '2026-12-15T11:00:00.000Z', stamp, '2026-11-30T11:30:00.000Z', stamp, stamp)
      // The synthetic envelope supports metadata and revocation. No provider call opens it.
      db.prepare(`
        INSERT INTO credential_versions
          (credential_id, version, kek_id, payload_kek_id, cipher_alg, dek_nonce, wrapped_dek,
           payload_nonce, ciphertext, created_at)
        VALUES (?, 1, ?, ?, 'aes-256-gcm', zeroblob(12), zeroblob(48), zeroblob(12), zeroblob(32), ?)
      `).run(credentialId, kekId, kekId, stamp)
      db.prepare(`
        INSERT INTO credential_audit_log (id, credential_id, actor_type, actor_id, action, outcome, created_at)
        VALUES (?, ?, 'user', 'synthetic-owner', 'create', 'ok', ?)
      `).run(randomUUID(), credentialId, stamp)
      db.exec('COMMIT')
    } finally {
      db.close()
    }

    const portFinder = createServer()
    portFinder.listen(0, '127.0.0.1')
    await once(portFinder, 'listening')
    const { port } = portFinder.address()
    await new Promise((resolve, reject) => portFinder.close(error => error ? reject(error) : resolve()))
    const origin = `http://127.0.0.1:${port}`
    app = spawn(binary, [], { env: { ...env, KIRZNER_PORT: String(port) }, stdio: ['ignore', 'ignore', 'inherit'] })
    exited = once(app, 'exit')
    const ready = async () => {
      for (let attempt = 0; attempt < 50; attempt++) {
        const response = await fetch(`${origin}/api/health`).catch(() => undefined)
        if (response?.ok) return
        await setTimeout(100)
      }
      throw new Error('Synthetic owner fixture did not start')
    }
    await Promise.race([ready(), exited.then(() => { throw new Error('Synthetic owner fixture exited before it was ready') })])
    await verify({
      origin, token: stdout.trim(), credentialId,
      seedMonitoring: () => seedMonitoring(join(directory, 'kirzner.sqlite3')),
      seedCampaign: (manifest, options) => seedCampaign(directory, env, manifest, options),
    })
  } finally {
    if (app && exited) {
      app.kill()
      await exited
    }
    await rm(directory, { recursive: true, force: true })
  }
}

async function seedCampaign(directory, env, manifest, { upsert = false } = {}) {
  for (const [name, png] of [
    ['first.png', 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC'],
    ['second.png', 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaHAAAAFEAMERbpc7AAAAAElFTkSuQmCC'],
  ]) {
    await writeFile(join(directory, name), Buffer.from(png, 'base64'))
  }
  const file = join(directory, 'campaign.json')
  await writeFile(file, JSON.stringify(manifest))
  await exec(binary, ['campaign-track', 'import', ...(upsert ? ['--upsert'] : []), file], { env })
}

function seedMonitoring(path) {
  const now = Date.now()
  const day = ago => new Date(now - ago * 86_400_000).toISOString().slice(0, 10)
  const at = ago => day(ago) + 'T00:00:00.000Z'
  const db = new DatabaseSync(path)
  try {
    db.exec(`
      BEGIN;
      INSERT INTO monitoring_account_snapshots
        (platform, actor_id, snapshot_date, handle, label, followers, posts_count, collected_at)
      VALUES ('bluesky', 'did:plc:synthetic', '${day(8)}', 'synthetic.example.com', 'Synthetic account', 31, 1, '${at(8)}'),
             ('bluesky', 'did:plc:synthetic', '${day(0)}', 'synthetic.example.com', 'Synthetic account', 42, 2, '${at(0)}');
      INSERT INTO monitoring_post_snapshots
        (platform, uri, snapshot_date, id, actor_id, handle, title, url, collected_at, likes, replies, reposts, quotes)
      VALUES ('bluesky', 'at://did:plc:synthetic/post/1', '${day(1)}', 'synthetic-post', 'did:plc:synthetic',
              'synthetic.example.com', 'Synthetic monitored post', '${articlePostUrl}', '${at(1)}', 7, 2, 1, 0),
             ('bluesky', 'at://did:plc:synthetic/post/1', '${day(0)}', 'synthetic-post', 'did:plc:synthetic',
              'synthetic.example.com', 'Synthetic monitored post', '${articlePostUrl}', '${at(0)}', 9, 3, 2, 1),
             ('bluesky', 'at://did:plc:synthetic/post/2', '${day(0)}', 'synthetic-unrelated', 'did:plc:synthetic',
              'synthetic.example.com', 'Synthetic unrelated post', 'javascript:fixture', '${at(0)}', 77, 0, 0, 0);
      INSERT INTO monitoring_page_view_snapshots
        (platform, project_id, request_path, snapshot_date, project_slug, project_name, collected_at, window_day,
         window_7d_start, window_7d_end, pageviews_day, visitors_day, pageviews_7d, visitors_7d)
      VALUES ('vercel', 'synthetic-project', '/blog/synthetic', '${day(8)}', 'synthetic-blog', 'Synthetic blog',
              '${at(8)}', '${day(9)}', '${day(15)}', '${day(9)}', 5, 4, 44, 33),
             ('vercel', 'synthetic-project', '/blog/synthetic', '${day(0)}', 'synthetic-blog', 'Synthetic blog',
              '${at(0)}', '${day(1)}', '${day(7)}', '${day(1)}', 7, 5, 52, 39);
      INSERT INTO monitoring_attention_items (id, platform, post_url, kind, summary, created_at)
      VALUES ('synthetic-comment', 'bluesky', '${articlePostUrl}', 'unreplied_comment', 'Synthetic raw comment omitted by the UI', '${at(0)}'),
             ('synthetic-unsafe-comment', 'bluesky', 'javascript:fixture', 'unreplied_comment', 'Synthetic unsafe link', '${at(0)}'),
             ('synthetic-other', 'vercel', 'https://example.com/other', 'failed_publish', 'Synthetic other attention', '${at(0)}');
      COMMIT;
    `)
  } finally {
    db.close()
  }
}
