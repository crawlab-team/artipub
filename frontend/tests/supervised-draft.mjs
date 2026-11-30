import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { createServer } from 'node:http'
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright-core'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..')
const temp = await mkdtemp(path.join(tmpdir(), 'kirzner-supervised-draft-'))
const dataDir = path.join(temp, 'data')
const outputDir = path.join(temp, 'packages')
const articlePath = path.join(temp, 'article.md')
const binary = path.join(root, 'target/debug/kirzner')
const chromiumPath = process.env.CHROMIUM_PATH || '/usr/bin/chromium'
const article = `---
title: Synthetic browser draft article
summary: Local-only supervised draft fixture
tags: [kirzner, synthetic]
---

# Synthetic draft article

This content exists only for the loopback browser test.
`
const proposal = suffix => ({
  audience: `Synthetic browser test audience ${suffix}.`,
  action: `Prepare a local synthetic article draft ${suffix}.`,
  expected_deliverables: 'A deterministic local draft package.',
  observation_window: 'No real-world observation is started.',
  success_criteria: 'The synthetic UI state machine accepts matching local read-back.',
  failure_criteria: 'No external result is represented.',
  inconclusive_criteria: 'Any missing synthetic fixture evidence.',
  resource_limits: 'Zero spend; loopback only.',
  authorization_scope: 'Local synthetic test only; never publish.',
})

const fixtureDrafts = new Map()
const fixture = createServer(async (req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1')
  res.setHeader('content-type', 'application/json; charset=utf-8')
  if (req.method === 'GET' && url.pathname === '/state') {
    const platform = url.searchParams.get('platform') || 'zhihu'
    const draft = fixtureDrafts.get(platform)
    const state = url.searchParams.get('mode') === 'populated_conflict'
      ? { slot: 'populated_conflict', title: 'Existing human draft', body: 'Preserve this unrelated content.' }
      : draft ? { slot: 'populated_matching', ...draft } : { slot: 'empty' }
    res.end(JSON.stringify(state))
    return
  }
  if (req.method === 'GET' && url.pathname === '/editor') {
    res.setHeader('content-type', 'text/html; charset=utf-8')
    res.end(`<!doctype html><meta charset="utf-8"><title>Synthetic ${url.searchParams.get('platform')} Draft Editor</title>
      <h1>Synthetic ${url.searchParams.get('platform')} draft editor</h1>
      <p>Loopback fixture only. This page cannot publish.</p>
      <label>Title <input aria-label="Title" value=""></label>
      <label>Body <textarea aria-label="Body"></textarea></label>
      <button id="save">Save Draft</button><p id="status" role="status"></p>
      <script>document.querySelector('#save').onclick=async()=>{const data={platform:new URL(location).searchParams.get('platform'),title:document.querySelector('[aria-label=Title]').value,body:document.querySelector('[aria-label=Body]').value,digest:new URL(location).searchParams.get('digest'),draft_id:'draft-synthetic-${url.searchParams.get('platform')}-1'};const r=await fetch('/save',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(data)});document.querySelector('#status').textContent=r.ok?'Saved draft '+data.draft_id:'Save failed';};</script>`)
    return
  }
  if (req.method === 'POST' && url.pathname === '/save') {
    let body = ''
    for await (const chunk of req) body += chunk
    const draft = JSON.parse(body)
    draft.body_sha256 = createHash('sha256').update(draft.body).digest('hex')
    fixtureDrafts.set(draft.platform, draft)
    res.end(JSON.stringify({ saved: true, draft_id: draft.draft_id }))
    return
  }
  res.statusCode = 404
  res.end(JSON.stringify({ error: 'not found' }))
})

let app
let browser
try {
  await mkdir(dataDir, { recursive: true })
  await mkdir(outputDir, { recursive: true })
  await writeFile(articlePath, article)
  await new Promise(resolve => fixture.listen(0, '127.0.0.1', resolve))
  const fixturePort = fixture.address().port
  const fixtureBase = `http://127.0.0.1:${fixturePort}`

  // Reserve an ephemeral loopback port for an independent server and data store.
  const reservation = createServer()
  await new Promise(resolve => reservation.listen(0, '127.0.0.1', resolve))
  const appPort = reservation.address().port
  await new Promise(resolve => reservation.close(resolve))
  const base = `http://127.0.0.1:${appPort}`
  const env = { ...process.env, KIRZNER_DATA_DIR: dataDir, KIRZNER_PORT: String(appPort), KIRZNER_FRONTEND_DIR: path.join(root, 'frontend/dist') }
  app = spawn(binary, [], { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'] })
  let appOutput = ''
  app.stdout.on('data', chunk => { appOutput += chunk })
  app.stderr.on('data', chunk => { appOutput += chunk })
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${base}/api/health`)).ok) break } catch {}
    if (app.exitCode !== null) throw new Error(`Kirzner exited before startup: ${appOutput}`)
    await new Promise(resolve => setTimeout(resolve, 100))
  }
  assert.equal((await fetch(`${base}/api/health`)).status, 200, `Kirzner did not start: ${appOutput}`)

  async function workspace() {
    const response = await fetch(`${base}/api/workspace`)
    assert.equal(response.status, 200)
    return response.json()
  }
  async function mutate(command, expectedStatus = 200) {
    const current = await workspace()
    const response = await fetch(`${base}/api/workspace`, {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ expected_revision: current.revision, command }),
    })
    const text = await response.text()
    assert.equal(response.status, expectedStatus, text)
    return text ? JSON.parse(text) : null
  }
  await mutate({ type: 'save_brief', brief: {
    product: 'Synthetic Kirzner browser fixture', customer: '', capabilities: '', objective: 'Exercise supervised drafts locally.',
    time_budget: '', money_budget: '', channels: '', constraints: 'Zero network beyond loopback.', materials: [],
  } })
  await mutate({ type: 'create_experiment', opportunity_id: null, proposal: proposal('v1') })
  let current = await workspace()
  const experimentId = current.experiments[0].id
  await mutate({ type: 'decide_proposal', experiment_id: experimentId, version: 1, approved: true, reason: 'Synthetic CI fixture approval.' })

  function cli(args) {
    const result = spawnSync(binary, args, { cwd: root, env, encoding: 'utf8' })
    assert.equal(result.status, 0, `kirzner ${args.join(' ')} failed: ${result.stderr}`)
    return result.stdout.trim()
  }
  const imported = cli(['article', 'import', articlePath]).split(' ')[0]
  const packaged = {}
  for (const platform of ['zhihu', 'wechat_oa']) {
    const output = cli(['publish', 'package', '--experiment', experimentId, '--version', '1', '--article', imported, '--platform', platform, '--out', outputDir])
    const [attemptId, digest, bundlePath] = output.split(' ')
    packaged[platform] = { attemptId, digest, bundlePath }
    const contract = JSON.parse(await readFile(path.join(bundlePath, 'supervised-draft.json'), 'utf8'))
    const checklist = await readFile(path.join(bundlePath, 'checklist.md'), 'utf8')
    assert.equal(contract.platform, platform)
    assert.equal(contract.package_digest, digest)
    assert.equal(contract.auto_submit, false)
    assert.equal(contract.confirmed_public_requires_operator, true)
    assert.match(checklist, /Do not|draft|Draft Box/i)
    if (platform === 'wechat_oa') assert.match(await readFile(path.join(bundlePath, 'article.html'), 'utf8'), /<html/i)
  }

  browser = await chromium.launch({ executablePath: chromiumPath, args: ['--no-sandbox'], headless: true })
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  await page.context().route('**/*', route => {
    const host = new URL(route.request().url()).hostname
    if (host === '127.0.0.1') return route.continue()
    return route.abort('blockedbyclient')
  })
  page.setDefaultTimeout(10000)
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  function draftPanel(platform) {
    return page.locator('[aria-label="Supervised Draft Verification"]').filter({ hasText: packaged[platform].digest })
  }
  async function openAttempt(platform) {
    await page.goto(`${base}/handoffs?attempt=${encodeURIComponent(packaged[platform].attemptId)}`)
    const panel = draftPanel(platform)
    await panel.waitFor({ state: 'visible' })
    assert.equal(await panel.count(), 1, `Expected one supervised draft panel for ${platform}`)
    return panel
  }
  async function expand(panel, name) {
    const details = panel.locator('summary', { hasText: name }).locator('..')
    assert.equal(await details.count(), 1, `Expected one details section for ${name}`)
    await details.waitFor({ state: 'visible' })
    if (await details.getAttribute('open') === null) await details.locator('summary').click()
    return details
  }
  async function expectState(panel, state) {
    await panel.locator('.row').first().getByText(state, { exact: true }).waitFor()
  }
  async function fixtureSave(platform) {
    assert.equal((await (await fetch(`${fixtureBase}/state?platform=${platform}`)).json()).slot, 'empty')
    const editor = await page.context().newPage()
    await editor.goto(`${fixtureBase}/editor?platform=${platform}&digest=${packaged[platform].digest}`)
    await editor.getByLabel('Title').fill(`Synthetic ${platform} draft`)
    await editor.getByLabel('Body').fill(article)
    await editor.getByRole('button', { name: 'Save Draft', exact: true }).click()
    await editor.getByRole('status').getByText(/Saved draft/).waitFor()
    const readback = await (await fetch(`${fixtureBase}/state?platform=${platform}`)).json()
    assert.equal(readback.slot, 'populated_matching')
    assert.equal(readback.digest, packaged[platform].digest)
    assert.equal(readback.title, `Synthetic ${platform} draft`)
    assert.match(readback.body_sha256, /^[a-f0-9]{64}$/)
    await editor.close()
    return readback
  }
  async function prepare(panel) {
    const form = await expand(panel, 'Record prepared in editor')
    await form.getByLabel('Overwrite check', { exact: true }).selectOption('empty')
    await form.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
    await form.getByLabel('Preparation evidence or note', { exact: true }).fill('Loopback fixture reports an empty slot; synthetic only.')
    const response = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
    await form.getByRole('button', { name: 'Record prepared in editor', exact: true }).click()
    assert.equal((await response).status(), 200)
    await expectState(panel, 'prepared_in_editor')
  }
  async function verify(panel, readback) {
    const form = await expand(panel, 'Verify saved draft by read-back')
    await form.getByLabel('Saved draft ID', { exact: true }).fill(readback.draft_id)
    await form.getByLabel('Saved draft URL', { exact: true }).fill(`https://${readback.draft_id}.synthetic.invalid/draft`)
    await form.getByLabel('Read-back content digest', { exact: true }).fill(readback.digest)
    await form.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
    const response = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
    await form.getByRole('button', { name: 'Record verified draft', exact: true }).click()
    assert.equal((await response).status(), 200)
    await expectState(panel, 'verified_draft')
  }
  async function assertNoPublicActions() {
    const state = await workspace()
    assert.equal(state.experiments.find(item => item.id === experimentId).actions.length, 0)
    assert.ok(state.attempts.filter(item => item.kind === 'publish_package').every(item => item.supervised_draft_history.every(event => event.state !== 'confirmed_public')))
  }

  // The mock editor explicitly models a populated conflicting draft and preserves it.
  assert.equal((await (await fetch(`${fixtureBase}/state?platform=zhihu`)).json()).slot, 'empty')
  const conflict = await (await fetch(`${fixtureBase}/state?platform=zhihu&mode=populated_conflict`)).json()
  assert.equal(conflict.slot, 'populated_conflict')
  let panel = await openAttempt('zhihu')
  const conflictForm = await expand(panel, 'Record prepared in editor')
  await conflictForm.getByLabel('Overwrite check', { exact: true }).selectOption('populated_conflict')
  await conflictForm.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  await conflictForm.getByLabel('Preparation evidence or note', { exact: true }).fill('Fixture contains a different existing draft.')
  const refused = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await conflictForm.getByRole('button', { name: 'Record prepared in editor', exact: true }).click()
  assert.equal((await refused).status(), 409)
  await page.locator('.toast[role="alert"]').getByText(/populated|overwrite|conflict/i).waitFor()
  assert.equal(await panel.getByText('prepared_in_editor', { exact: true }).count(), 0)
  await fixtureSave('zhihu')
  // Conflict refusal leaves the panel expanded with an attempted selection; select empty for a fresh explicit check.
  panel = await openAttempt('zhihu')
  await prepare(panel)
  const zhihuReadback = await (await fetch(`${fixtureBase}/state?platform=zhihu`)).json()
  const zhihuVerifyForm = await expand(panel, 'Verify saved draft by read-back')
  await zhihuVerifyForm.getByLabel('Saved draft ID', { exact: true }).fill(zhihuReadback.draft_id)
  await zhihuVerifyForm.getByLabel('Saved draft URL', { exact: true }).fill('https://zhuanlan.zhihu.com/p/draft-synthetic-1')
  await zhihuVerifyForm.getByLabel('Read-back content digest', { exact: true }).fill('0'.repeat(64))
  await zhihuVerifyForm.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  const wrong = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await zhihuVerifyForm.getByRole('button', { name: 'Record verified draft', exact: true }).click()
  assert.equal((await wrong).status(), 409)
  await page.locator('.toast[role="alert"]').getByText(/digest|match/i).waitFor()
  assert.ok(await panel.locator('.row').first().getByText('prepared_in_editor', { exact: true }).count() === 1)
  await zhihuVerifyForm.getByLabel('Read-back content digest', { exact: true }).fill(zhihuReadback.digest)
  const verified = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await zhihuVerifyForm.getByRole('button', { name: 'Record verified draft', exact: true }).click()
  assert.equal((await verified).status(), 200)
  await expectState(panel, 'verified_draft')
  await page.reload()
  await draftPanel('zhihu').waitFor({ state: 'visible' })
  await expectState(draftPanel('zhihu'), 'verified_draft')
  await assertNoPublicActions()

  panel = await openAttempt('wechat_oa')
  assert.equal((await (await fetch(`${fixtureBase}/state?platform=wechat_oa`)).json()).slot, 'empty')
  const guidance = panel.locator('.finding').first()
  await guidance.getByText(/Draft Box/i).waitFor()
  await guidance.getByText(/autosave persistence is unverified/i).waitFor()
  await guidance.getByText(/admin QR|admin.*Publish/i).waitFor()
  const unknownForm = await expand(panel, 'Record an unknown draft outcome')
  await unknownForm.getByLabel('Reason the draft outcome is unknown', { exact: true }).fill('Synthetic fixture marks the save outcome ambiguous.')
  await unknownForm.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  const unknownResponse = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await unknownForm.getByRole('button', { name: 'Record unknown outcome', exact: true }).click()
  assert.equal((await unknownResponse).status(), 200)
  await expectState(panel, 'unknown')
  assert.equal(await panel.getByText('Record prepared in editor', { exact: true }).count(), 0)
  assert.equal(await panel.getByText('Verify saved draft by read-back', { exact: true }).count(), 0)
  assert.equal(await panel.getByText('Reconcile unknown draft outcome', { exact: true }).count(), 1)
  const reconcileForm = await expand(panel, 'Reconcile unknown draft outcome')
  await reconcileForm.getByLabel('Reconciliation note', { exact: true }).fill('Loopback Draft Box fixture read-back completed.')
  await reconcileForm.getByLabel('Read-back evidence', { exact: true }).fill('Synthetic saved draft ID and digest read from fixture state.')
  await reconcileForm.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  const reconcileResponse = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await reconcileForm.getByRole('button', { name: 'Reconcile draft outcome', exact: true }).click()
  assert.equal((await reconcileResponse).status(), 200)
  await expectState(panel, 'reconciled')
  const wechatReadback = await fixtureSave('wechat_oa')
  panel = await openAttempt('wechat_oa')
  await prepare(panel)
  await verify(panel, wechatReadback)
  await assertNoPublicActions()

  const nextProposal = proposal('v2 revised')
  await mutate({ type: 'revise_proposal', experiment_id: experimentId, proposal: nextProposal })
  for (const platform of ['zhihu', 'wechat_oa']) {
    panel = await openAttempt(platform)
    await panel.locator('p[role="status"].finding').getByText(/current proposal is version 2/i).waitFor()
    assert.equal(await panel.getByText('Record prepared in editor', { exact: true }).count(), 0)
    assert.equal(await panel.getByText('Verify saved draft by read-back', { exact: true }).count(), 0)
    assert.equal(await panel.getByText('Record an unknown draft outcome', { exact: true }).count(), 0)
    assert.ok((await panel.locator('.draft-history li').count()) >= 2, 'Historical v1 events remain visible after revision')
  }
  await assertNoPublicActions()
  assert.deepEqual(errors, [])
  console.log('PASS: synthetic Zhihu and WeChat OA supervised draft UI flows, loopback editor read-back, refusal, unknown reconciliation, stale version, persistence, and zero public Actions.')
} finally {
  if (browser) await browser.close()
  if (app && app.exitCode === null) app.kill('SIGTERM')
  await new Promise(resolve => fixture.close(resolve))
  await rm(temp, { recursive: true, force: true })
}
