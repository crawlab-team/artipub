import assert from 'node:assert/strict'
import { mkdir, writeFile } from 'node:fs/promises'
import { chromium, webkit } from 'playwright-core'
import { articlePostUrl, withOwnerFixture } from './owner-fixture.mjs'

const base = process.env.KIRZNER_TEST_URL || 'http://127.0.0.1:4317'
const artifacts = 'test-results'
const title = 'SYNTHETIC · What a saved draft proves'
const opportunityTitle = 'SYNTHETIC · Check how founders assess draft evidence'
const draftAction = 'SYNTHETIC · Review a versioned interview guide'
const resultAction = 'SYNTHETIC · Measure a local review exercise'
const observationText = 'SYNTHETIC observation: the reviewer found the draft ID.'
const returnSummary = 'SYNTHETIC return: the draft is attached. The external effect is unknown.'
const markdown = [
  '## Read-back evidence',
  'Reopen the draft and compare the **digest**.',
  '- Preserve both copies',
  '> Report unknown outcomes',
  '```js\nconst draft = "saved"\n```',
  '[Public reference](https://example.com/reference) and [Relative reference](/brief)',
  '[Unsafe JavaScript](javascript:alert%281%29) [Unsafe email](mailto:fixture@example.com)',
  '<script>window.__kirznerTestXss = true</script>',
  '<img src=x onerror="window.__kirznerTestXss = true">',
].join('\n\n') + '\n'

const variants = [
  { width: 1280, height: 900, theme: 'light', draft: 'zhihu', name: 'Zhihu', badge: 'Verified', manual: 'v2ex' },
  { width: 1280, height: 900, theme: 'dark', draft: 'wechat_oa', name: 'WeChat Official Account', badge: 'Draft Box', manual: 'generic' },
  { width: 390, height: 844, theme: 'light', draft: 'segmentfault', name: 'SegmentFault', badge: 'Verified', manual: 'jianshu' },
  { width: 390, height: 844, theme: 'dark', draft: 'cnblogs', name: 'CNBlogs', badge: 'Verified', manual: 'oschina' },
]
const screenshots = []
const browserErrors = []
const navigationTopLevelRoutes = ['/', '/articles', '/campaigns', '/monitoring', '/credentials', '/brief', '/opportunities', '/experiments', '/handoffs', '/results', '/platforms', '/settings']

async function api(path, body, status = 200, origin = base) {
  const response = await fetch(`${origin}${path}`, body === undefined ? undefined : {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  const text = await response.text()
  assert.equal(response.status, status, `${path}: ${text}`)
  return JSON.parse(text)
}

const workspace = () => api('/api/workspace')
async function command(value, status = 200) {
  return (await api('/api/workspace', { expected_revision: (await workspace()).revision, command: value }, status)).workspace
}

async function workspaceClick(control, commandType, key) {
  const page = control.page()
  const [response] = await Promise.all([
    page.waitForResponse(response => {
      const request = response.request()
      return new URL(response.url()).pathname === '/api/workspace' && request.method() === 'POST' &&
        request.postDataJSON().command.type === commandType
    }),
    key ? control.press(key) : control.click(),
  ])
  assert.equal(response.status(), 200, await response.text())
  return response.json()
}

const proposal = action => ({
  action, audience: 'Synthetic reviewers',
  expected_deliverables: 'A review guide with source references.',
  observation_window: 'One local exercise.',
  success_criteria: 'The reviewer finds the saved draft ID.',
  failure_criteria: 'The saved draft ID cannot be found.',
  inconclusive_criteria: 'The exercise is interrupted.',
  resource_limits: 'Zero spend and one local exercise.',
  authorization_scope: 'Prepare local materials for founder review.',
})

async function seedBusiness() {
  const product = 'SYNTHETIC · Local draft review'
  const source = { url: 'https://example.com/research', title: 'Synthetic source', evidence: 'Synthetic research evidence.' }
  await command({
    type: 'save_brief',
    brief: {
      product, customer: 'Founders', capabilities: 'Local draft read-back',
      objective: 'Review saved-draft evidence.', time_budget: '', money_budget: '',
      channels: '', constraints: 'Zero spend and no external writes.', materials: [source],
    },
  })
  const research = (await command({
    type: 'create_research', context: 'Synthetic fixture', objective: 'Check draft-review needs',
    authorization_scope: 'Read the synthetic source only.',
  })).attempts.at(-1)
  const researchReturn = {
    return_id: 'synthetic-research', status: 'succeeded', external_effects: 'none',
    summary: 'SYNTHETIC research return.', deliverables: [], execution_refs: [],
    opportunities: [{
      title: opportunityTitle, customer_relevance: 'Reviewers need reproducible evidence.',
      why_now: 'There is a new review task.', counterevidence: 'An ordinary editor may suffice.',
      unknowns: 'Actual founder demand', validation_action: 'Review one versioned draft.',
      sources: [source], experiment_draft: proposal(draftAction),
    }],
  }
  const withOpportunity = await command({
    type: 'import_task_return', attempt_id: research.id, payload: researchReturn, original_text: JSON.stringify(researchReturn),
  })

  const result = (await command({ type: 'create_experiment', opportunity_id: null, proposal: proposal(resultAction) })).experiments.at(-1)
  await command({ type: 'decide_proposal', experiment_id: result.id, version: 1, approved: true, reason: 'Synthetic fixture approval.' })
  const afterAction = await command({
    type: 'record_action', experiment_id: result.id, version: 1, reference: 'synthetic-local-action',
    note: 'Synthetic exercise fixture.', self_prepared: true,
  })
  const action = afterAction.experiments.find(experiment => experiment.id === result.id).actions[0]
  await command({
    type: 'record_observation', experiment_id: result.id, action_id: action.id, outcome: 'success',
    evidence: observationText, comparison: 'Found the ID as specified in proposal v1.',
    learning: 'Keep the saved draft ID beside the checklist.',
  })
  await command({ type: 'revise_proposal', experiment_id: result.id, proposal: proposal(`${resultAction} again`) })

  // Keep the unknown effects fixture off the experiment whose action was recorded.
  const handoff = (await command({
    type: 'create_research', context: 'Synthetic handoff', objective: 'Review agent materials',
    authorization_scope: 'Prepare one local document only.',
  })).attempts.at(-1)
  const material = {
    return_id: 'synthetic-material', status: 'partial', external_effects: 'unknown',
    summary: returnSummary, opportunities: [], execution_refs: [],
    deliverables: [{ title: 'Synthetic review guide', reference: 'https://example.com/guide', media_type: 'text/markdown', note: 'Synthetic material' }],
  }
  const original = JSON.stringify(material, null, 2)
  await command({ type: 'import_task_return', attempt_id: handoff.id, payload: material, original_text: original })
  return { product, opportunity: withOpportunity.opportunities[0], handoff, original, result }
}

async function seedPublishing(page) {
  const article = await api('/api/articles', {
    title, summary: 'SYNTHETIC browser fixture for publishing review.',
    body_markdown: markdown, tags: ['synthetic', 'draft'], category: 'Review', cover: null,
  }, 201)
  const { packages, experiment_id } = await api(`/api/articles/${article.id}/package`, {
    platforms: [...variants.map(item => item.draft), 'juejin', 'csdn', ...variants.map(item => item.manual)],
  })
  await visit(page, '/', 'Publishing queue')
  const pending = page.getByRole('article', { name: title, exact: true })
  await pending.getByRole('link', { name: 'View packages', exact: true }).click()
  await page.waitForURL(`${base}/articles/${article.id}`)
  const zhihu = page.getByRole('region', { name: 'Platform results', exact: true })
    .getByRole('article', { name: 'Zhihu', exact: true })
  await zhihu.getByText('Publishing checklist and evidence', { exact: true }).click()
  await zhihu.getByText('Preview exact packaged content', { exact: true }).click()
  await zhihu.getByRole('region', { name: 'Zhihu packaged preview', exact: true }).getByText('Read-back evidence', { exact: true }).waitFor()
  await visit(page, '/', 'Publishing queue')
  const approved = await workspaceClick(pending.getByRole('button', { name: 'Approve A', exact: true }), 'decide_proposal')
  assert.equal(approved.workspace.experiments.find(item => item.id === experiment_id).decisions.at(-1).approved, true)
  const byPlatform = Object.fromEntries(packages.map(entry => [entry.platform, entry]))
  for (const { draft } of variants) {
    const { attempt_id, package_digest } = byPlatform[draft]
    const scope = { attempt_id, package_digest, version: 1, evidence_kind: 'synthetic' }
    await command({ type: 'prepare_draft', ...scope, overwrite_check: 'empty', evidence: 'Synthetic editor was empty.' })
    await command({
      type: 'verify_draft', ...scope, draft_id: `synthetic-${draft}-draft`,
      draft_url: `https://example.com/drafts/${draft}`, readback_digest: package_digest, note: 'Synthetic saved-draft evidence.',
    })
  }
  await command({
    type: 'unknown_draft', version: 1, evidence_kind: 'synthetic', reason: 'Synthetic populated conflict: the agent found different content.',
    attempt_id: byPlatform.juejin.attempt_id, package_digest: byPlatform.juejin.package_digest,
  })
  await api('/api/publish/record', {
    experiment_id, version: 1, package_digest: byPlatform.csdn.package_digest, url: 'https://example.com/posts/csdn',
  })
  return { article, byPlatform, experiment_id }
}

async function verifyInstallAssets() {
  const manifestResponse = await fetch(base + '/manifest.webmanifest')
  assert.equal(manifestResponse.status, 200)
  assert.equal(manifestResponse.headers.get('content-type'), 'application/manifest+json')
  assert.equal(manifestResponse.headers.get('cache-control'), 'public, max-age=3600')
  const manifest = await manifestResponse.json()
  assert.equal(manifest.name, 'Kirzner')
  assert.equal(manifest.display, 'standalone')
  assert.deepEqual(manifest.icons.map(icon => icon.src), [
    '/icon-192.png', '/icon-512.png', '/icon-512-maskable.png',
  ])
  assert.equal(manifest.icons.at(-1).purpose, 'maskable')
  for (const [path, mime, size] of [
    ['/favicon.svg', 'image/svg+xml'],
    ['/apple-touch-icon.png', 'image/png', 180],
    ['/icon-192.png', 'image/png', 192],
    ['/icon-512.png', 'image/png', 512],
    ['/icon-512-maskable.png', 'image/png', 512],
  ]) {
    const response = await fetch(base + path)
    assert.equal(response.status, 200, path)
    assert.equal(response.headers.get('content-type'), mime, path)
    assert.equal(response.headers.get('cache-control'), 'public, max-age=86400', path)
    const asset = Buffer.from(await response.arrayBuffer())
    if (size) {
      assert.equal(asset.readUInt32BE(16), size, path)
      assert.equal(asset.readUInt32BE(20), size, path)
    }
  }
}

async function assertTouchTargets(page) {
  const controls = 'a[href], button:enabled, input:enabled, select:enabled, textarea:enabled, summary'
  const undersized = await page.locator(controls).evaluateAll(elements => elements.flatMap(element => {
    if (element.closest('[inert]') || getComputedStyle(element).visibility !== 'visible' ||
        (element.closest('details:not([open])') && !element.closest('summary'))) return []
    const { width, height } = element.getBoundingClientRect()
    if (!width || !height || (width >= 44 && height >= 44)) return []
    return [{ label: element.getAttribute('aria-label') || element.textContent.trim().slice(0, 60) || element.tagName, width, height }]
  }))
  assert.deepEqual(undersized, [], `Undersized enabled controls at ${page.viewportSize().width}px on ${page.url()}`)
}

function observeLayoutShift() {
  window.syntheticLayoutShifts = []
  if (!PerformanceObserver.supportedEntryTypes.includes('layout-shift')) return
  new PerformanceObserver(list => {
    for (const entry of list.getEntries()) {
      window.syntheticLayoutShifts.push({
        value: entry.value,
        recentInput: entry.hadRecentInput,
        sources: entry.sources.map(source => source.node?.className || source.node?.nodeName),
      })
    }
  }).observe({ type: 'layout-shift', buffered: true })
}

async function assertStableLayout(page, phase, { expectZero = false } = {}) {
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
  const { shifts, supportsLayoutShift } = await page.evaluate(() => ({
    shifts: window.syntheticLayoutShifts,
    supportsLayoutShift: PerformanceObserver.supportedEntryTypes.includes('layout-shift'),
  }))
  const unexpected = shifts.filter(shift => !shift.recentInput)
  const cls = unexpected.reduce((sum, shift) => sum + shift.value, 0)
  assert.ok(cls < 0.01,
    `${phase} moved at ${page.viewportSize().width}px: ${JSON.stringify(unexpected)}`)
  if (expectZero && supportsLayoutShift) assert.equal(cls, 0, `${phase}: ${JSON.stringify(unexpected)}`)
  assert.ok(shifts.every(shift => shift.sources.every(source => !String(source).includes('workspace-links'))),
    `${phase} shifted the footer: ${JSON.stringify(shifts)}`)
}

async function verifyLoadingShell(browser) {
  const page = await browser.newPage()
  try {
    await page.addInitScript(observeLayoutShift)
    for (const width of [390, 1280]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
      for (const [path, heading] of [['/', 'Publishing queue'], ['/campaigns', 'Campaigns']]) {
        let release
        const delayed = new Promise(resolve => { release = resolve })
        const endpoint = path === '/' ? '**/api/workspace' : '**/api/campaigns'
        await page.route(endpoint, async route => {
          await delayed
          await route.continue()
        }, { times: 1 })
        const title = page.getByRole('heading', { level: 1, name: heading, exact: true })
        const footer = page.locator('footer.workspace-links')
        let titleY
        try {
          await page.goto(base + path, { waitUntil: 'domcontentloaded' })
          await page.getByRole('status').filter({ hasText: path === '/' ? 'Opening your workspace…' : 'Loading campaigns…' }).waitFor()
          titleY = (await title.boundingBox()).y
          await page.locator('.mast').waitFor()
          assert.ok(await footer.evaluate(element => element.getBoundingClientRect().top >= innerHeight))
          assert.equal(await page.locator('.mobile-nav:visible').count(), width === 390 ? 1 : 0)
          await page.evaluate(() => { window.syntheticMast = document.querySelector('.mast') })
        } finally {
          release()
        }
        if (path === '/') await page.getByRole('region', { name: 'Exceptions', exact: true }).waitFor()
        else await page.getByRole('heading', { name: 'No campaigns imported yet', exact: true }).waitFor()
        assert.equal((await title.boundingBox()).y, titleY)
        assert.ok(await footer.evaluate(element => element.getBoundingClientRect().top >= innerHeight))
        assert.ok(await page.evaluate(() => document.querySelector('.mast') === window.syntheticMast))
        await assertStableLayout(page, `${heading} load`)
      }
    }
  } finally {
    await page.close()
  }
}

async function assertLayout(page, width, theme, { forms = 0, inputs = forms } = {}) {
  const layout = await page.evaluate(() => {
    const small = []
    const walker = document.createTreeWalker(document.querySelector('main'), NodeFilter.SHOW_TEXT)
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (!node.textContent.trim()) continue
      const range = document.createRange()
      range.selectNodeContents(node)
      if (!range.getClientRects().length) continue
      const font = parseFloat(getComputedStyle(node.parentElement).fontSize)
      if (font < 15) small.push(node.textContent.trim())
    }
    for (const input of document.querySelectorAll('main input[type="url"]')) {
      if (input.getClientRects().length && parseFloat(getComputedStyle(input).fontSize) < 15) small.push(input.type)
    }
    return {
      outer: window.innerWidth, inner: document.documentElement.scrollWidth,
      body: parseFloat(getComputedStyle(document.body).fontSize),
      dark: document.documentElement.classList.contains('dark'),
      grids: [...document.querySelectorAll('.card-grid, .radar-layout')].map(grid =>
        getComputedStyle(grid).gridTemplateColumns.split(/\s+/u).length),
      small,
    }
  })
  assert.equal(layout.outer, width)
  assert.ok(layout.inner <= width, `Horizontal overflow at ${width} in ${theme} on ${page.url()}: ${layout.inner}px`)
  assert.ok(layout.body >= 16, `Body font at ${width}: ${layout.body}px`)
  assert.deepEqual(layout.small, [])
  assert.equal(layout.dark, theme === 'dark')
  assert.ok(layout.grids.every(count => count <= (width <= 390 ? 1 : 2)), `Column count at ${width}: ${layout.grids}`)
  assert.equal(await page.locator('main form:visible').count(), forms)
  assert.equal(await page.locator('main textarea:visible, main input:visible').count(), inputs)
  await assertTouchTargets(page)
}

async function visit(page, path, heading, origin = base) {
  await page.goto(`${origin}${path}`)
  await page.getByRole('main').getByRole('heading', { level: 1, name: heading, exact: true }).waitFor()
}

async function selectMobileFoldOption(fold, role, name) {
  await fold.locator('.mobile-fold-trigger').click()
  // The selection closes the fold before callers check the option's pressed state.
  const option = fold.locator('.mobile-fold-options').getByRole(role, { name, exact: true, includeHidden: true })
  await option.click()
  return option
}

async function verifyMobileInlineFold(page, { path, heading, label, hidden, screenshot, option }) {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'light' })
  await visit(page, path, path === '/' ? 'Publishing queue' : heading)
  const trigger = page.locator('.mobile-fold-trigger').filter({ hasText: label }).first()
  await trigger.waitFor()
  const title = page.getByRole('main').getByRole('heading', { level: path === '/' ? 2 : 1, name: heading, exact: true })
  const [titleBox, triggerBox] = await Promise.all([title.boundingBox(), trigger.boundingBox()])
  assert.ok(titleBox && triggerBox)
  assert.ok(Math.abs((titleBox.y + titleBox.height / 2) - (triggerBox.y + triggerBox.height / 2)) < 16, `${label} chip is not inline with ${heading}`)
  for (const selector of hidden) assert.equal(await page.locator(selector + ':visible').count(), 0, `${selector} must be folded at 390px`)
  await page.screenshot({ path: `${artifacts}/${screenshot}`, fullPage: true, animations: 'disabled' })
  await trigger.click()
  const fold = trigger.locator('xpath=..')
  await fold.locator('.mobile-fold-menu').waitFor()
  if (option) await fold.getByRole('button', { name: option, exact: true }).click()
  else await trigger.click()
  assert.equal(await fold.evaluate(element => element.open), false)
  if (option) {
    await page.waitForURL(url => url.pathname === path && url.searchParams.get('filter') === option)
    await trigger.click()
    await fold.getByRole('button', { name: 'Reset', exact: true }).click()
    await page.waitForURL(base + path)
  }
}

async function verifyNavigation(page, width, fixtures) {
  await mkdir(artifacts, { recursive: true })
  await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
  await page.emulateMedia({ colorScheme: 'light' })
  for (const path of navigationTopLevelRoutes) {
    await page.goto(base + path)
    await page.locator('main h1').waitFor()
    await page.locator('footer details').evaluate(details => { details.open = true })
    await assertTouchTargets(page)
    assert.equal(await page.locator('.back-button:visible').count(), 0, `Top-level back button at ${path}, ${width}px`)
    if (width > 720) {
      assert.equal(await page.locator('.mobile-fold:visible, .subpage-back:visible').count(), 0, `Mobile navigation at ${path}, ${width}px`)
    }
  }
  for (const path of ['/experiments?experiment=nonexistent-id', '/handoffs?attempt=nonexistent-id']) {
    await page.goto(base + path)
    await page.getByText('This item was resolved', { exact: true }).waitFor()
    assert.equal(await page.locator('.back-button:visible').count(), 0, `Unknown selection back button at ${path}, ${width}px`)
    assert.equal(await page.locator('nav[aria-label="Breadcrumb"]:visible').count(), 0, `Unknown selection breadcrumb at ${path}, ${width}px`)
  }
  const details = [
    { name: 'article-found', path: `/articles/${fixtures.article.id}`, parent: '/articles' },
    { name: 'article-not-found', path: '/articles/nonexistent-id', parent: '/articles' },
    { name: 'experiment-detail', path: `/experiments?experiment=${fixtures.experiment.id}`, parent: '/experiments' },
    { name: 'handoff-detail', path: `/handoffs?attempt=${fixtures.handoff.id}`, parent: '/handoffs' },
  ]
  for (const detail of details) {
    await page.goto(base + detail.path)
    if (width === 390) {
      const back = page.locator('.subpage-back:visible')
      await back.waitFor()
      assert.equal(await back.getAttribute('href'), detail.parent)
      assert.equal(await page.locator('nav[aria-label="Breadcrumb"]:visible').count(), 0)
      await page.screenshot({ path: `${artifacts}/after-${detail.name}-390.png`, fullPage: true, animations: 'disabled' })
      await back.click()
      await page.waitForURL(base + detail.parent)
    } else {
      assert.equal(await page.locator('.back-button:visible').count(), 0)
      const breadcrumb = page.locator('nav[aria-label="Breadcrumb"]:visible')
      await breadcrumb.waitFor()
      await assertLayout(page, width, 'light')
      const links = breadcrumb.locator('a')
      assert.equal(await links.count(), 2)
      assert.equal(await links.first().getAttribute('href'), detail.parent)
      assert.equal(await links.nth(1).getAttribute('aria-current'), 'page')
      if (width === 1280) {
        await page.screenshot({ path: `${artifacts}/after-${detail.name}-1280.png`, fullPage: true, animations: 'disabled' })
      }
      await links.first().click()
      await page.waitForURL(base + detail.parent)
    }
  }
}

async function verifyDrillIns(page, fixtures) {
  const links = [
    { path: '/articles', heading: 'Article Radar', href: `/articles/${fixtures.article.id}` },
    { path: '/results', heading: 'Results', href: `/experiments?experiment=${fixtures.experiment.id}` },
    { path: '/opportunities', heading: 'Opportunities', href: `/handoffs?attempt=${fixtures.handoff.id}` },
  ]
  for (const { path, heading, href } of links) {
    await visit(page, path, heading)
    const link = page.locator(`main a[href="${href}"]`).first()
    await link.waitFor()
    await link.scrollIntoViewIfNeeded()
    const previousY = await link.evaluate(element => {
      const mast = document.querySelector('.mast').getBoundingClientRect()
      if (!window.scrollY) window.scrollTo(0, Math.min(160, element.getBoundingClientRect().top - mast.bottom - 12))
      return window.scrollY
    })
    assert.ok(previousY > 0, `The parent of ${href} must scroll for the Back test`)
    await link.click()
    await page.waitForURL(base + href)
    const target = page.locator('.drill-target[data-drill-highlight]')
    await target.waitFor()
    const bounds = await target.evaluate(element => ({
      top: element.getBoundingClientRect().top,
      mastBottom: document.querySelector('.mast').getBoundingClientRect().bottom,
      bottomLimit: document.querySelector('.mobile-nav').getBoundingClientRect().top || innerHeight,
    }))
    assert.ok(bounds.top >= bounds.mastBottom && bounds.top < bounds.bottomLimit, `${href}: ${JSON.stringify(bounds)}`)
    await target.waitFor({ state: 'detached' })
    assert.equal(await page.locator('.drill-target:visible').count(), 1)
    await page.goBack()
    await page.waitForURL(base + path)
    await page.waitForFunction(y => Math.abs(window.scrollY - y) <= 2, previousY)
    if (path === '/articles') {
      await link.click()
      await page.waitForURL(base + href)
      const back = page.viewportSize().width <= 720
        ? page.getByRole('link', { name: 'Back to Article Radar', exact: true })
        : page.getByRole('navigation', { name: 'Breadcrumb' }).getByRole('link', { name: 'Article Radar', exact: true })
      await target.waitFor()
      await back.click()
      await page.waitForURL(base + path)
      await page.waitForFunction(y => Math.abs(window.scrollY - y) <= 2, previousY)
    }
  }
}

async function verifySelectionAndFocus(browser, fixtures) {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true })
  page.setDefaultTimeout(12_000)
  try {
    const tab = name => page.locator('.mobile-nav').getByRole('link', { name, exact: true })
    for (const { path, heading, fold, tabName, selection, conflict, storage } of [
      { path: '/', heading: 'Publishing queue', fold: '.list-heading .mobile-filter-fold', tabName: 'Queue',
        selection: 'Blocked', conflict: 'Verify Live', storage: 'kirzner-queue-filter' },
      { path: '/articles', heading: 'Article Radar', fold: '.page-heading-row .mobile-filter-fold', tabName: 'Radar',
        selection: 'Needs you', conflict: 'Published', storage: 'kirzner-articles-filter' },
    ]) {
      await visit(page, path, heading)
      const filter = page.locator(fold)
      const expectSelection = () => filter.locator('summary').filter({ hasText: `Filter · ${selection}` }).waitFor()
      await selectMobileFoldOption(filter, 'button', selection)
      await page.waitForURL(url => url.pathname === path && url.searchParams.get('filter') === selection)
      await expectSelection()
      const selectedUrl = page.url()
      assert.equal(await page.evaluate(key => localStorage.getItem(key), storage), selection)
      await page.reload()
      await expectSelection()
      await tab('Campaigns').tap()
      await page.waitForURL(base + '/campaigns')
      await page.evaluate(({ storage, conflict }) => localStorage.setItem(storage, conflict), { storage, conflict })
      await page.goBack()
      await page.waitForURL(selectedUrl)
      await expectSelection()
      await page.waitForFunction(({ storage, selection }) => localStorage.getItem(storage) === selection, { storage, selection })
      await tab('Campaigns').tap()
      await page.waitForURL(base + '/campaigns')
      await tab(tabName).tap()
      await page.waitForURL(selectedUrl)
      await expectSelection()
      await selectMobileFoldOption(filter, 'button', 'Reset')
      await page.waitForURL(base + path)
      await filter.locator('summary').filter({ hasText: /^Filter$/ }).waitFor()
      assert.equal(await page.evaluate(key => localStorage.getItem(key), storage), null)
    }

    await visit(page, '/campaigns', 'Campaigns')
    const campaigns = tab('Campaigns')
    for (let i = 0; i < 12 && !await campaigns.evaluate(link => document.activeElement === link); i++) {
      await page.keyboard.press('Tab')
    }
    assert.equal(await campaigns.evaluate(link => document.activeElement === link && link.matches(':focus-visible') &&
      getComputedStyle(link).outlineStyle === 'solid' && getComputedStyle(link).outlineWidth === '2px'), true)
    await campaigns.tap()
    assert.equal(await campaigns.evaluate(link => document.activeElement !== link || getComputedStyle(link).outlineStyle === 'none'), true)

    await visit(page, '/', 'Publishing queue')
    for (const control of [page.locator('.theme-button'), page.locator('.list-heading .mobile-filter-fold summary')]) {
      await control.waitFor()
      for (let i = 0; i < 18 && !await control.evaluate(element => document.activeElement === element); i++) {
        await page.keyboard.press('Tab')
      }
      assert.ok(await control.evaluate(element => document.activeElement === element &&
        getComputedStyle(element).outlineStyle === 'solid' && getComputedStyle(element).outlineWidth === '2px'))
      await control.tap()
      assert.equal(await control.evaluate(element => getComputedStyle(element).outlineStyle), 'none')
      if (await control.evaluate(element => element.matches('summary'))) await page.keyboard.press('Escape')
    }

    await verifyDrillIns(page, fixtures)
  } finally {
    await page.close()
  }
}

async function verifyLongExperimentOption(browser) {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true })
  try {
    const longTitle = 'SYNTHETIC · ' + 'W'.repeat(2000)
    await page.route('**/api/workspace', async route => {
      const response = await route.fetch()
      const workspace = await response.json()
      const experiment = workspace.experiments.find(item => !item.id.startsWith('exp-article-'))
      experiment.proposals.at(-1).content.action = longTitle
      await route.fulfill({ response, json: workspace })
    })
    await visit(page, '/experiments', 'Experiments')
    const fold = page.locator('.mobile-filter-fold')
    await fold.locator('summary').tap()
    const option = fold.getByRole('button').filter({ hasText: longTitle })
    await option.waitFor()
    assert.ok(await option.evaluate(element => {
      const bounds = element.getBoundingClientRect()
      return bounds.left >= 0 && bounds.right <= 390 && document.documentElement.scrollWidth <= 390
    }))
  } finally {
    await page.close()
  }
}

async function verifySharedThemeAndSettings(page) {
  const root = page.locator('html')
  await page.goto(base + '/settings')
  const previous = await page.evaluate(() => localStorage.getItem('kirzner-theme'))
  await page.evaluate(() => { localStorage.removeItem('kirzner-theme'); delete document.documentElement.dataset.theme })
  await page.reload()
  await page.getByText('Sign in as owner in', { exact: false }).waitFor()
  const roles = await root.evaluate(element => {
    const style = getComputedStyle(element)
    const bodyStyle = getComputedStyle(document.body)
    return {
      z: ['--onsager-z-tabbar', '--onsager-z-menu', '--onsager-z-popover', '--onsager-z-topbar', '--onsager-z-toast']
        .map(name => Number.parseInt(style.getPropertyValue(name), 10)),
      body: Number.parseFloat(bodyStyle.fontSize),
    }
  })
  assert.ok(roles.z.every((value, index) => index === 0 || roles.z[index - 1] < value))
  assert.ok(roles.body >= 16)
  assert.equal(await page.locator('.channel-chip-status').count(), 0)
  assert.equal(await page.getByRole('main').getByRole('link', { name: 'Credentials', exact: true }).getAttribute('href'), '/credentials#owner-token')
  assert.equal(await root.getAttribute('data-theme'), null)
  await page.setViewportSize({ width: 390, height: 844 })
  const mobileTabs = page.locator('.mobile-nav-item span')
  assert.equal(await mobileTabs.count(), 5)
  for (let index = 0; index < 5; index++) assert.equal(await mobileTabs.nth(index).isVisible(), true)
  const themeToggle = page.getByRole('button', { name: /Switch to (light|dark) mode/ })
  await themeToggle.click()
  assert.equal(await root.getAttribute('data-theme'), 'dark')
  await page.getByRole('button', { name: 'Switch to light mode' }).click()
  assert.equal(await root.getAttribute('data-theme'), 'light')
  await page.evaluate(value => {
    if (value === null) localStorage.removeItem('kirzner-theme')
    else localStorage.setItem('kirzner-theme', value)
    delete document.documentElement.dataset.theme
    document.documentElement.classList.remove('dark', 'light')
  }, previous)
  await page.emulateMedia({ colorScheme: 'light' })
  await page.reload()
  await page.setViewportSize({ width: 1280, height: 900 })
}

async function capture(page, stage, { width, theme }) {
  const name = `synthetic-${stage}-${width}-${theme}.png`
  await page.screenshot({ path: `${artifacts}/${name}`, fullPage: true, animations: 'disabled' })
  screenshots.push(name)
}

async function verifyBusiness(page, variant, fixture, index) {
  const main = page.getByRole('main')
  await visit(page, '/brief', 'Business brief')
  const brief = main.getByRole('region', { name: 'Current brief', exact: true })
  await brief.getByText(fixture.product, { exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)

  await visit(page, '/opportunities', 'Opportunities')
  const opportunity = main.locator(`article[id="${fixture.opportunity.id}"]`)
  await opportunity.getByRole('heading', { name: opportunityTitle, exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)
  if (index === 0) {
    await opportunity.getByText('Add a decision note', { exact: true }).click()
    await opportunity.getByRole('textbox', { name: 'Optional rationale', exact: true }).fill('Synthetic owner review note.')
    const watch = await workspaceClick(opportunity.getByRole('button', { name: 'Watch', exact: true }), 'decide_opportunity')
    assert.equal(watch.workspace.opportunities[0].decisions.at(-1).reason, 'Synthetic owner review note.')
    const used = await workspaceClick(opportunity.getByRole('button', { name: 'Use draft', exact: true }), 'create_draft_experiment')
    const experiment = used.workspace.experiments.find(item => item.opportunity_id === fixture.opportunity.id)
    assert.ok(experiment)
    assert.equal(experiment.decisions.length, 0)
  }
  const experiment = (await workspace()).experiments.find(item => item.opportunity_id === fixture.opportunity.id)
  await visit(page, `/experiments?experiment=${experiment.id}`, 'Experiments')
  const proposal = main.getByRole('region', { name: draftAction, exact: true })
  await proposal.getByRole('heading', { level: 2, name: draftAction, exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)
  if (index === 1) {
    const approved = await workspaceClick(proposal.getByRole('button', { name: 'Approve', exact: true }), 'decide_proposal')
    assert.equal(approved.workspace.experiments.find(item => item.id === experiment.id).decisions.at(-1).approved, true)
  }

  await visit(page, '/results', 'Results')
  const results = main.getByRole('region', { name: 'Actions and observations', exact: true }).filter({
    has: page.locator(`a[href="/experiments?experiment=${fixture.result.id}"]`),
  })
  const observation = results.getByRole('article', { name: 'Observation for proposal v1', exact: true })
  await observation.getByText(observationText, { exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)
  if (index === 2) {
    const next = await workspaceClick(observation.getByRole('button', { name: 'Continue', exact: true }), 'decide_next')
    assert.equal(next.workspace.experiments.find(item => item.id === fixture.result.id).next_steps[0].choice, 'continue')
    const learning = await workspaceClick(observation.getByRole('button', { name: 'Adopt learning', exact: true }), 'adopt_learning')
    assert.equal(learning.workspace.adopted_learning[0].experiment_id, fixture.result.id)
  }

  await visit(page, `/handoffs?attempt=${fixture.handoff.id}`, 'Handoffs')
  const task = main.locator(`article[id="${fixture.handoff.id}"]`)
  const receipt = task.getByRole('article', { name: 'Agent return synthetic-material', exact: true })
  await receipt.getByText(returnSummary, { exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)
  if (index === 3) {
    const accepted = await workspaceClick(receipt.getByRole('button', { name: 'Accept materials', exact: true }), 'review_return')
    assert.equal(accepted.workspace.attempts.find(item => item.id === fixture.handoff.id).reviews[0].accepted, true)
    const noEffect = receipt.getByRole('button', { name: 'Confirm no effect', exact: true })
    const confirmEffect = receipt.getByRole('button', { name: 'Confirm effect', exact: true })
    assert.equal(await noEffect.isDisabled(), true)
    assert.equal(await confirmEffect.isDisabled(), true)
    await receipt.getByText('Add read-back evidence', { exact: true }).click()
    const evidence = receipt.getByLabel('Read-back evidence', { exact: true })
    await evidence.fill('   ')
    assert.equal(await noEffect.isDisabled(), true)
    assert.equal(await confirmEffect.isDisabled(), true)
    const readback = 'SYNTHETIC read-back receipt: audited the local action log and found no outbound write for this task.'
    await evidence.fill(readback)
    const reconciled = await workspaceClick(noEffect, 'reconcile_effects')
    const entry = reconciled.workspace.attempts.find(item => item.id === fixture.handoff.id).reconciliations[0]
    assert.equal(entry.external_effects, 'none')
    assert.equal(entry.evidence, readback)
    await page.reload()
    await receipt.getByText('External effects · none (reconciled)', { exact: true }).waitFor()
  }
  await receipt.getByText('Original agent return', { exact: true }).click()
  assert.equal(await receipt.locator('details[open] > pre').textContent(), fixture.original)
}

async function verifyRadar(page, variant, fixture) {
  const articlePath = `/articles/${fixture.article.id}`
  await visit(page, articlePath, 'Article Radar')
  const main = page.getByRole('main')
  const rail = main.getByRole('complementary', { name: 'Article radar', exact: true })
  const radarArticle = rail.getByRole('link').filter({ has: page.getByText(title, { exact: true }) })
  const canvas = main.getByRole('article', { name: 'Decision canvas', exact: true })
  await radarArticle.getByText(`${variant.name} · ${variant.badge}`, { exact: true }).waitFor()
  for (const badge of ['Juejin · Conflict', 'CSDN · Live']) await radarArticle.getByText(badge, { exact: true }).waitFor()
  const decision = canvas.getByRole('region', { name: 'Draft decisions', exact: true })
  await decision.getByRole('heading', { name: title, exact: true }).waitFor()
  await decision.getByRole('button', { name: 'Approve A', exact: true }).waitFor()
  await decision.getByRole('button', { name: 'Hold H', exact: true }).waitFor()
  const platformResults = canvas.getByRole('region', { name: 'Platform results', exact: true })
  {
    const assertNoOverlap = async () => {
      const [header, results] = await Promise.all([decision.boundingBox(), platformResults.boundingBox()])
      assert.ok(header && results && header.y + header.height < results.y, 'Decision header sits above Platform results')
    }
    await page.evaluate(() => window.scrollTo(0, 0))
    await assertNoOverlap()
    await platformResults.evaluate(node => node.scrollIntoView({ block: 'start', behavior: 'instant' }))
    assert.ok(await page.evaluate(() => window.scrollY > 0), 'Article Radar scrolled')
    await assertNoOverlap()
    await page.evaluate(() => window.scrollTo(0, 0))
  }
  const result = platformResults.getByRole('article', { name: variant.name, exact: true })
  await result.getByText(`synthetic-${variant.draft}-draft`, { exact: true }).waitFor()
  await result.getByText('Digest match', { exact: true }).waitFor()
  assert.equal(await result.getByRole('link', { name: 'Draft URL', exact: true }).getAttribute('href'), `https://example.com/drafts/${variant.draft}`)
  await result.getByText('Publishing checklist and evidence', { exact: true }).click()
  await result.getByRole('region', { name: `${variant.name} publishing checklist`, exact: true }).waitFor()
  await result.getByText('Publishing checklist and evidence', { exact: true }).click()

  const preview = canvas.getByRole('region', { name: 'Article Markdown preview', exact: true })
  await preview.getByRole('heading', { name: 'Read-back evidence', exact: true }).waitFor()
  assert.equal(await preview.locator('pre code').textContent(), 'const draft = "saved"')
  assert.equal(await preview.getByRole('link', { name: 'Public reference', exact: true }).getAttribute('href'), 'https://example.com/reference')
  assert.equal(await preview.getByRole('link', { name: 'Relative reference', exact: true }).getAttribute('href'), `${base}/brief`)
  assert.equal(await preview.locator('script, img, [href^="javascript:"], [href^="mailto:"]').count(), 0)
  assert.equal(await page.evaluate(() => window.__kirznerTestXss), undefined)
  const csdnUrl = 'https://example.com/posts/csdn'
  const csdnResult = platformResults.getByRole('article', { name: 'CSDN', exact: true })
  assert.equal(await csdnResult.getByRole('link', { name: 'Live URL · confirmed_public', exact: true }).getAttribute('href'), csdnUrl)
  const csdnActivity = canvas.getByRole('region', { name: 'Post activity', exact: true })
    .locator('.result').filter({ has: page.locator(`a[href="${csdnUrl}"]`) })
  await csdnActivity.getByText('Views —', { exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)
  await capture(page, 'article-radar', variant)

  const filters = rail.getByRole('group', { name: 'Filter articles', exact: true })
  for (const filter of ['Needs you', 'In flight', 'Published', 'All']) {
    let chip
    if (variant.width <= 720) {
      chip = await selectMobileFoldOption(main.locator('.page-heading-row .mobile-filter-fold'), 'button', filter)
    } else {
      chip = filters.getByRole('button', { name: filter, exact: true })
      await chip.click()
    }
    const expectedFilter = filter === 'All' ? null : filter
    await page.waitForURL(url => url.pathname === articlePath && url.searchParams.get('filter') === expectedFilter)
    assert.equal(await chip.getAttribute('aria-pressed'), 'true')
    await radarArticle.waitFor()
    const href = new URL(await radarArticle.getAttribute('href'), base)
    assert.equal(href.pathname, articlePath)
    assert.equal(href.searchParams.get('filter'), expectedFilter)
  }
  assert.equal(await page.evaluate(() => localStorage.getItem('kirzner-articles-filter')), null)
}

async function verifyDirectory(page, variant) {
  const main = page.getByRole('main')
  await visit(page, '/platforms', 'Platforms')
  const groups = [
    ['Supervised Article Platforms (8)', 8, 'Zhihu'],
    ['Supervised Video Platforms (1)', 1, 'WeChat Channels'],
    ['Manual-Only Platforms (2)', 2, 'V2EX'],
  ]
  for (const [group, count, name] of groups) {
    const region = main.getByRole('region', { name: group, exact: true })
    await region.getByRole('heading', { name, exact: true }).waitFor()
    assert.equal(await region.getByRole('article').count(), count)
  }
  await main.getByRole('region', { name: 'Manual-Only Platforms (2)', exact: true })
    .getByRole('heading', { name: 'Generic Markdown', exact: true }).waitFor()
  await assertLayout(page, variant.width, variant.theme)
  await capture(page, 'platforms', variant)

  await visit(page, '/credentials', 'Credentials')
  const unlock = main.getByRole('region', { name: 'Unlock credentials and monitoring', exact: true })
  await unlock.getByText('kirzner credentials issue-token --scope owner --actor owner', { exact: true }).waitFor()
  assert.equal(await unlock.getByLabel('Owner token', { exact: true }).getAttribute('type'), 'password')
  assert.equal(await main.getByRole('article').count(), 0)
  await assertLayout(page, variant.width, variant.theme, { forms: 1 })
  await capture(page, 'credentials', variant)
}

async function verifyQueue(page, variant, fixture, index) {
  await visit(page, '/', 'Publishing queue')
  const main = page.getByRole('main')
  const queue = main.getByRole('region', { name: 'Exceptions', exact: true })
  const decision = queue.getByRole('article', { name: title + ' · ' + variant.name, exact: true })
  const unknown = queue.getByRole('article', { name: title + ' · Juejin', exact: true })
  const target = fixture.byPlatform[variant.manual]
  const summary = main.locator('dl[aria-label="Decision summary"]')
  const filters = queue.getByRole('group', { name: 'Filter exceptions', exact: true })
  const selectFilter = async name => {
    let chip
    if (variant.width <= 720) {
      chip = await selectMobileFoldOption(queue.locator('.mobile-filter-fold'), 'button', name)
    } else {
      chip = filters.getByRole('button', { name, exact: true })
      await chip.click()
    }
    await page.waitForURL(url => url.pathname === '/' && url.searchParams.get('filter') === (name === 'All' ? null : name))
    assert.equal(await chip.getAttribute('aria-pressed'), 'true')
    if (name === 'All') assert.equal(await page.evaluate(() => localStorage.getItem('kirzner-queue-filter')), null)
  }
  const alreadyApproved = index === undefined
  await decision.getByText(alreadyApproved ? 'Draft approved' : 'Needs approval', { exact: true }).waitFor()
  await unknown.getByText('Conflict', { exact: true }).waitFor()
  assert.deepEqual(await summary.locator('dt').allTextContents(), ['Pending Approval', 'Verify Live', 'Blocked', 'Published 7d'])
  for (const name of ['Platform performance', 'Unreplied comments', 'Attention & Replies']) {
    assert.equal(await main.getByRole('region', { name, exact: true }).count(), 0)
  }
  await selectFilter('Blocked')
  await unknown.waitFor()
  assert.equal(await decision.count(), 0)
  await selectFilter(alreadyApproved ? 'Verify Live' : 'Pending Approval')
  await decision.waitFor()
  assert.equal(await unknown.count(), 0)
  await selectFilter('All')
  assert.equal(await decision.getByRole('link', { name: 'Inspect →', exact: true }).getAttribute('href'), '/articles/' + fixture.article.id)
  await assertLayout(page, variant.width, variant.theme)
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
    `Publishing queue overflows at ${variant.width}px in ${variant.theme}`)
  await capture(page, 'exception-queue', variant)

  if (alreadyApproved) return

  if (index === 0) {
    await decision.getByText('Ask agent to change…', { exact: true }).click()
    const note = decision.getByLabel('Optional change note', { exact: true })
    const reviewRequests = []
    const trackReview = request => {
      if (new URL(request.url()).pathname === '/api/workspace' && request.method() === 'POST' &&
        request.postDataJSON().command.type === 'review_draft') reviewRequests.push(request)
    }
    page.on('request', trackReview)
    try {
      await note.pressSequentially('aho')
      assert.equal(await note.inputValue(), 'aho')
      const reviews = (await workspace()).draft_reviews ?? []
      assert.equal(reviews.some(review => review.attempt_id === fixture.byPlatform[variant.draft].attempt_id), false)
      assert.equal(reviewRequests.length, 0)
    } finally {
      page.off('request', trackReview)
    }
    await decision.getByText('Ask agent to change…', { exact: true }).click()

    const request = await workspaceClick(unknown.getByRole('button', { name: 'Request read-back', exact: true }), 'review_draft')
    const attempt = request.workspace.attempts.find(item => item.id === fixture.byPlatform.juejin.attempt_id)
    assert.equal(request.workspace.draft_reviews.filter(review => review.attempt_id === attempt.id).at(-1).choice, 'request_readback')
    assert.equal(attempt.supervised_draft_history.at(-1).state, 'unknown')
    const proposalCard = queue.getByRole('article', { name: `${resultAction} again`, exact: true })
    const declined = await workspaceClick(proposalCard.getByRole('button', { name: 'Decline H', exact: true }), 'decide_proposal')
    assert.equal(declined.workspace.experiments.find(item => item.proposals.at(-1).content.action === `${resultAction} again`).decisions.at(-1).approved, false)
  } else {
    await unknown.getByText('Read-back requested', { exact: true }).waitFor()
  }
  await decision.getByText('Manual override', { exact: true }).click()
  const input = decision.getByLabel('Live HTTPS URL after manual publication', { exact: true })
  await input.waitFor()
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), true)
  const packagePicker = card => card.getByRole('combobox', { name: 'Platform to record', exact: true })
  const staleCard = queue.getByRole('article', { name: `${title} · WeChat Official Account`, exact: true })
  if (index === 0) {
    await decision.getByRole('button', { name: 'Copy V2EX text', exact: true }).click()
    await decision.getByText('Prepared V2EX text copied.', { exact: true }).waitFor()
    assert.match(await page.evaluate(() => navigator.clipboard.readText()), /Reopen the draft/)
    await input.fill('http://example.com/invalid-post')
    await decision.getByRole('button', { name: 'Record as published', exact: true }).click()
    await decision.getByRole('alert').filter({ hasText: 'Enter an absolute HTTPS URL.' }).waitFor()
    await staleCard.getByText('Manual override', { exact: true }).click()
    await packagePicker(staleCard).selectOption(target.attempt_id)
    await staleCard.getByLabel('Live HTTPS URL after manual publication', { exact: true }).fill('https://example.com/posts/stale')
  }
  await packagePicker(decision).selectOption(target.attempt_id)
  const publicUrl = `https://example.com/posts/${variant.manual}`
  await input.fill(publicUrl)
  const [recording] = await Promise.all([
    page.waitForResponse(response => new URL(response.url()).pathname === '/api/publish/record' && response.request().method() === 'POST'),
    decision.getByRole('button', { name: 'Record as published', exact: true }).click(),
  ])
  assert.equal(recording.status(), 200, await recording.text())
  assert.equal((await recording.json()).action.publish_attempt_id, target.attempt_id)
  await decision.getByText('Manual override', { exact: true }).click()
  if (index === 0) {
    await staleCard.getByText(/The previous target is unavailable/).waitFor()
    const staleUrl = staleCard.getByLabel('Live HTTPS URL after manual publication', { exact: true })
    assert.equal(await packagePicker(staleCard).inputValue(), '')
    assert.equal(await staleUrl.inputValue(), '')
    assert.equal(await staleUrl.isDisabled(), true)
    assert.equal(await staleCard.getByRole('button', { name: 'Record as published', exact: true }).isDisabled(), true)
    await packagePicker(staleCard).selectOption(fixture.byPlatform.zhihu.attempt_id)
    assert.equal(await staleUrl.inputValue(), '')
    await staleCard.getByText('Manual override', { exact: true }).click()
  }

  // Focus the queue card for the scoped keyboard shortcut.
  const approved = await workspaceClick(index === 0 ? decision : decision.getByRole('button', { name: 'Approve A', exact: true }), 'review_draft', index === 0 ? 'a' : undefined)
  const reviews = approved.workspace.draft_reviews.filter(review => review.attempt_id === fixture.byPlatform[variant.draft].attempt_id)
  assert.equal(reviews.at(-1).choice, 'approve')
  await selectFilter('Pending Approval')
  await decision.waitFor({ state: 'detached' })
  await selectFilter('Verify Live')
  await decision.getByText('Draft approved', { exact: true }).waitFor()
  await selectFilter('All')
  await page.reload()
  await decision.getByText('Draft approved', { exact: true }).waitFor()
  await unknown.getByText('Read-back requested', { exact: true }).waitFor()
  const status = await api(`/api/publish/status?attempt=${target.attempt_id}`)
  assert.equal(status.items[0].state, 'confirmed_public')
  assert.equal(status.items[0].public_url, publicUrl)
}

async function verifyCampaignPrefillMode(browser) {
  await withOwnerFixture(async ({ origin, seedCampaign }) => {
    const channels = ['bluesky', 'x', 'linkedin', 'wechat_oa', 'v2ex', 'juejin', 'zhihu', 'xiaohongshu']
    await seedCampaign({
      slug: 'synthetic-prefill', title: 'SYNTHETIC · Prefill',
      start_date: '2026-12-02', end_date: '2026-12-02',
      posts: [{
        seq: 1, slug: 'post-1', title: 'SYNTHETIC · Draft for prefill',
        target_date: '2026-12-02', approval_ref: 'synthetic-owner-approval',
        channels: channels.map(channel => ({
          channel,
          mode: channel === 'juejin' ? 'prefill' : channel === 'v2ex' ? 'manual_only' : 'pack',
          copy_text: 'Synthetic post copy',
        })),
      }],
    })
    const context = await browser.newContext()
    try {
      const page = await context.newPage()
      page.setDefaultTimeout(12_000)
      page.on('pageerror', error => browserErrors.push(error.message))
      for (const width of [1280, 390]) {
        await page.setViewportSize({ width, height: 900 })
        await visit(page, '/campaigns', 'Campaigns', origin)
        const juejin = await selectCampaignChannel(page, width, 'juejin', '掘金')
        await page.waitForURL(url => url.searchParams.get('channel') === 'juejin')
        await juejin.getByText('Browser prefill', { exact: true }).waitFor()
        await juejin.getByRole('button', { name: 'Handoff Pack', exact: true }).click()
        const pack = page.getByRole('dialog', { name: '掘金 Handoff Pack', exact: true })
        await pack.getByRole('button', { name: 'Copy prefill command', exact: true }).waitFor()
        await pack.getByRole('button', { name: 'Close', exact: true }).click()
        const selection = page.locator('.page-heading-row')
        if (width <= 720) await selection.locator('.mobile-filter-fold summary').click()
        await selection.getByRole('button', { name: 'Reset', exact: true }).click()
        await page.waitForURL(origin + '/campaigns')
        assert.equal(await page.evaluate(() => localStorage.getItem('kirzner-campaigns-selection')), null)
      }
    } finally {
      await context.close()
    }
  })
}

async function selectCampaignChannel(page, width, channel, name) {
  if (width <= 720) {
    await page.locator('.campaign-review header .mobile-channel-fold .mobile-fold-trigger').click()
    await page.getByRole('combobox', { name: 'Post channel', exact: true }).selectOption(channel)
  } else {
    const list = page.getByRole('region', { name: 'Post channels', exact: true })
    await list.getByRole('button', { name: new RegExp(`^${name} `, 'u') }).click()
  }
  return page.getByRole('region', { name: `${name} review`, exact: true })
}

async function selectCampaignPost(page, width, post) {
  if (width <= 720) {
    await selectMobileFoldOption(page.locator('.campaign-post-heading .mobile-fold'), 'button', post)
  } else {
    await page.getByRole('button', { name: post, exact: true }).click()
  }
}

async function selectCampaignCopyView(review, width, view) {
  if (width <= 720) {
    const fold = review.locator('.campaign-copy-view-mobile')
    await fold.locator('.mobile-fold-trigger').click()
    await fold.getByRole('button', { name: view, exact: true }).click()
  } else {
    await review.getByRole('button', { name: view, exact: true }).click()
  }
}

async function verifyCampaignSelection(browser, origin, defaultId) {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true })
  page.setDefaultTimeout(12_000)
  const key = 'kirzner-campaigns-selection'
  try {
    let release
    const pending = new Promise(resolve => { release = resolve })
    await page.route('**/api/campaigns', async route => {
      await pending
      await route.continue()
    }, { times: 1 })
    let pendingTrigger
    try {
      await visit(page, '/campaigns', 'Campaigns', origin)
      await page.getByText('Loading campaigns…', { exact: true }).waitFor()
      pendingTrigger = await page.locator('.page-heading-row .mobile-fold-trigger').boundingBox()
    } finally {
      release()
    }
    const review = page.getByRole('region', { name: 'Bluesky review', exact: true })
    const heading = review.getByRole('heading', { name: 'Bluesky review', exact: true })
    await heading.waitFor()
    const headingBox = await heading.boundingBox()
    for (const label of ['Channel', 'Copy view']) {
      const trigger = review.locator('summary').filter({ hasText: new RegExp('^' + label + '$') })
      const box = await trigger.boundingBox()
      assert.ok(box && box.width >= 44 && box.height >= 44)
      assert.ok(Math.abs((headingBox.y + headingBox.height / 2) - (box.y + box.height / 2)) < 16)
    }
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
    const fold = page.locator('.page-heading-row .mobile-filter-fold')
    const readyTrigger = await fold.locator('summary').boundingBox()
    assert.ok(Math.abs(readyTrigger.y - pendingTrigger.y) <= 1)
    assert.ok(Math.abs(readyTrigger.x - pendingTrigger.x) <= 1)
    const anchorTops = () => page.locator('.page-heading-row h1, .campaign-details .campaign-overview')
      .evaluateAll(elements => elements.map(element => element.getBoundingClientRect().top))
    const closedTops = await anchorTops()
    assert.equal(closedTops.length, 2)
    await fold.locator('summary').tap()
    await fold.getByRole('combobox', { name: 'Campaign', exact: true }).waitFor()
    assert.deepEqual(await anchorTops(), closedTops, 'Opening the mobile campaign picker moved the heading or overview')
    await fold.locator('summary').tap()
    assert.equal(await fold.evaluate(element => element.open), false)
    assert.deepEqual(await anchorTops(), closedTops, 'Closing the mobile campaign picker moved the heading or overview')
    await fold.locator('summary').tap()
    await fold.getByRole('combobox', { name: 'Campaign', exact: true }).selectOption('synthetic-secondary')
    const secondary = page.getByRole('region', { name: 'SYNTHETIC · Secondary', exact: true })
    await secondary.waitFor()
    await selectCampaignPost(page, 390, 'post-2')
    const x = await selectCampaignChannel(page, 390, 'x', 'X')
    await selectCampaignCopyView(x, 390, 'Diff vs saved')
    const expected = { campaign: 'synthetic-secondary', post: 'synthetic-post-id-2', channel: 'x', view: 'diff' }
    await page.waitForURL(url => Object.entries(expected).every(([key, value]) => url.searchParams.get(key) === value))
    const selectedUrl = page.url()
    assert.deepEqual(await page.evaluate(key => JSON.parse(localStorage.getItem(key)), key), expected)
    const expectSelection = async () => {
      await secondary.waitFor()
      await page.getByRole('heading', { name: 'SYNTHETIC · Campaign post 2', exact: true }).waitFor()
      await x.getByText('No changes since the saved copy.', { exact: true }).waitFor()
    }
    await page.reload()
    await expectSelection()
    const tab = name => page.locator('.mobile-nav').getByRole('link', { name, exact: true })
    await tab('Queue').tap()
    await page.waitForURL(origin + '/')
    await page.evaluate(({ key, defaultId }) => localStorage.setItem(key, JSON.stringify({ campaign: defaultId, view: 'copy' })), { key, defaultId })
    await page.goBack()
    await page.waitForURL(selectedUrl)
    await expectSelection()
    await tab('Queue').tap()
    await page.waitForURL(origin + '/')
    await tab('Campaigns').tap()
    await page.waitForURL(selectedUrl)
    await expectSelection()
    await fold.locator('summary').tap()
    await fold.getByRole('button', { name: 'Reset', exact: true }).tap()
    await page.waitForURL(origin + '/campaigns')
    await page.getByRole('region', { name: 'SYNTHETIC · Warm-up', exact: true }).waitFor()
    assert.equal(await page.evaluate(key => localStorage.getItem(key), key), null)

    await visit(page, '/campaigns?campaign=missing&post=missing&channel=missing', 'Campaigns', origin)
    await page.getByRole('region', { name: 'SYNTHETIC · Warm-up', exact: true }).waitFor()
    await page.getByRole('heading', { name: 'SYNTHETIC · Campaign post 1', exact: true }).waitFor()
    await page.getByRole('region', { name: 'Bluesky review', exact: true }).waitFor()
  } finally {
    await page.close()
  }
}

async function campaignHeaderBoxes(page) {
  const [heading, selector, picker] = await Promise.all([
    page.getByRole('heading', { level: 1, name: 'Campaigns', exact: true }).boundingBox(),
    page.locator('.page-heading-row .campaign-selector').boundingBox(),
    page.locator('#campaign-selector').boundingBox(),
  ])
  assert.ok(heading && selector && picker)
  return { heading, selector, picker }
}

function assertCampaignHeaderPosition(expected, actual, phase) {
  for (const anchor of ['heading', 'selector', 'picker']) {
    for (const dimension of ['x', 'y', 'width', 'height']) {
      assert.ok(Math.abs(actual[anchor][dimension] - expected[anchor][dimension]) <= 0.1,
        `${phase}: campaign ${anchor} ${dimension} changed from ${expected[anchor][dimension]} to ${actual[anchor][dimension]}`)
    }
  }
}

async function switchCampaignAndCheckLayout(page, control, origin) {
  const desktop = page.viewportSize().width > 720
  const initial = desktop && await campaignHeaderBoxes(page)
  let release
  const delayed = new Promise(resolve => { release = resolve })
  await page.route(`${origin}/api/campaigns/synthetic-secondary`, async route => {
    await delayed
    await route.continue()
  }, { times: 1 })
  await page.evaluate(() => { window.syntheticLayoutShifts.length = 0 })
  let pending
  try {
    await control.selectOption('synthetic-secondary')
    const previous = page.locator('.campaign-details[inert] #campaign-title')
    await previous.waitFor()
    assert.equal(await previous.textContent(), 'SYNTHETIC · Warm-up')
    if (desktop) {
      pending = await campaignHeaderBoxes(page)
      assertCampaignHeaderPosition(initial, pending, 'Pending campaign switch')
      // Paint the new campaign after the layout shift API's recent-input window.
      await new Promise(resolve => setTimeout(resolve, 600))
    }
  } finally {
    release()
  }
  await page.getByRole('region', { name: 'SYNTHETIC · Secondary', exact: true }).waitFor()
  if (desktop) assertCampaignHeaderPosition(pending, await campaignHeaderBoxes(page), 'Settled campaign switch')
  await assertStableLayout(page, 'Campaign selection', { expectZero: desktop })
}

async function verifyDesktopCampaignLayout(browser, origin) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  try {
    await page.addInitScript(observeLayoutShift)
    const picker = page.getByRole('combobox', { name: 'Campaign', exact: true })
    const reset = page.locator('.campaign-selector').getByRole('button', { name: 'Reset', exact: true })
    const primary = page.getByRole('region', { name: 'SYNTHETIC · Warm-up', exact: true })
    const secondary = page.getByRole('region', { name: 'SYNTHETIC · Secondary', exact: true })
    await visit(page, '/campaigns', 'Campaigns', origin)
    await primary.waitFor()
    await switchCampaignAndCheckLayout(page, picker, origin)

    let releaseList
    const delayedList = new Promise(resolve => { releaseList = resolve })
    await page.route(`${origin}/api/campaigns`, async route => {
      await delayedList
      await route.continue()
    }, { times: 1 })
    let release
    const delayed = new Promise(resolve => { release = resolve })
    await page.route(`${origin}/api/campaigns/synthetic-secondary`, async route => {
      await delayed
      await route.continue()
    }, { times: 1 })
    let pending
    try {
      // Open the bare URL in the same context so selection comes from storage.
      await visit(page, '/campaigns', 'Campaigns', origin)
      await page.getByText('Loading campaigns…', { exact: true }).waitFor()
      const loadingList = await campaignHeaderBoxes(page)
      releaseList()
      await page.locator('.loading-placeholder').getByText('Loading campaign…', { exact: true }).waitFor()
      assert.equal(await picker.inputValue(), 'synthetic-secondary')
      pending = await campaignHeaderBoxes(page)
      assertCampaignHeaderPosition(loadingList, pending, 'Loaded campaign list')
    } finally {
      releaseList()
      release()
    }
    await secondary.waitFor()
    await reset.waitFor()
    const settled = await campaignHeaderBoxes(page)
    assertCampaignHeaderPosition(pending, settled, 'Loaded saved campaign')
    assert.equal((await reset.boundingBox()).height, settled.picker.height)
    assert.ok(settled.picker.height >= 44)
    await assertStableLayout(page, 'Saved campaign load', { expectZero: true })

    for (const width of [721, 728, 1280]) {
      await page.setViewportSize({ width, height: 900 })
      const boxes = await campaignHeaderBoxes(page)
      const row = await page.locator('.page-heading-row').boundingBox()
      const resetBox = await reset.boundingBox()
      assert.ok(row && resetBox)
      const centerY = box => box.y + box.height / 2
      assert.ok(Math.abs(centerY(boxes.heading) - centerY(boxes.picker)) <= 0.1, `Campaign controls wrapped at ${width}px`)
      assert.ok(Math.abs(centerY(resetBox) - centerY(boxes.picker)) <= 0.1, `Campaign Reset wrapped at ${width}px`)
      assert.ok(boxes.heading.x + boxes.heading.width <= resetBox.x + 0.1 && resetBox.x + resetBox.width <= boxes.picker.x + 0.1,
        `Campaign heading and controls overlap at ${width}px`)
      assert.ok(Math.abs(boxes.picker.x + boxes.picker.width - row.x - row.width) <= 0.1,
        `Campaign picker is not flush right at ${width}px`)
      assert.equal(resetBox.height, boxes.picker.height, `Campaign Reset height differs from the picker at ${width}px`)
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
        `Campaign page overflowed the viewport at ${width}px`)

      await page.evaluate(() => { window.syntheticLayoutShifts.length = 0 })
      await reset.click()
      await primary.waitFor()
      await reset.waitFor({ state: 'hidden' })
      assertCampaignHeaderPosition(boxes, await campaignHeaderBoxes(page), `Reset campaign at ${width}px`)
      await assertStableLayout(page, `Reset campaign at ${width}px`, { expectZero: true })

      if (width !== 1280) {
        await page.evaluate(() => { window.syntheticLayoutShifts.length = 0 })
        await picker.selectOption('synthetic-secondary')
        await secondary.waitFor()
        await reset.waitFor()
        assertCampaignHeaderPosition(boxes, await campaignHeaderBoxes(page), `Show campaign Reset at ${width}px`)
        await assertStableLayout(page, `Show campaign Reset at ${width}px`, { expectZero: true })
      }
    }
  } finally {
    await page.close()
  }
}

async function verifyCampaignJourney(browser, safari) {
  await withOwnerFixture(async ({ origin, seedCampaign }) => {
    const id = 'synthetic-campaign-id'
    const slug = 'synthetic-warmup'
    const channelIds = ['bluesky', 'x', 'linkedin', 'wechat_oa', 'v2ex', 'juejin', 'zhihu', 'xiaohongshu']
    const items = channelIds.map(channel => ({
      channel,
      mode: channel === 'bluesky' ? 'auto' : channel === 'v2ex' ? 'manual_only' : 'pack',
      copy_text: 'SYNTHETIC · Copy prepared for this channel.',
      tags: ['#synthetic', '#warmup'],
      target_url: 'https://example.com/warmup',
      assets: channel === 'xiaohongshu' ? [
        { path: 'first.png', alt_text: 'Synthetic first slide' },
        { path: 'second.png', alt_text: 'Synthetic second slide' },
      ] : [],
    }))
    const manifest = {
      id, slug, title: 'SYNTHETIC · Warm-up', description: 'Local campaign fixture',
      start_date: '2026-12-02', end_date: '2026-12-07',
      posts: [1, 2].map(seq => ({
        seq, id: `synthetic-post-id-${seq}`, slug: `post-${seq}`, title: `SYNTHETIC · Campaign post ${seq}`,
        target_date: `2026-12-0${seq + 1}`, approval_ref: 'synthetic-owner-approval',
        channels: seq === 1 ? items.map(item => item.channel === 'x'
          ? { ...item, copy_text: 'SYNTHETIC · '.repeat(24) } : item) : items,
      })),
    }
    await seedCampaign(manifest)
    await seedCampaign({
      ...manifest,
      posts: [{ ...manifest.posts[1], channels: [{
        ...items[1], copy_text: 'SYNTHETIC · Copy revised for this channel.',
      }] }],
    }, { upsert: true })
    await seedCampaign({
      ...manifest, id: 'synthetic-secondary', slug: 'synthetic-secondary', title: 'SYNTHETIC · Secondary',
    })
    await verifyCampaignSelection(browser, origin, id)
    await verifyCampaignSelection(safari, origin, id)
    await verifyDesktopCampaignLayout(browser, origin)
    await verifyDesktopCampaignLayout(safari, origin)
    const detail = () => api(`/api/campaigns/${id}`, undefined, 200, origin)
    const context = await browser.newContext({ hasTouch: true, permissions: ['clipboard-read', 'clipboard-write'] })
    try {
      const page = await context.newPage()
      page.setDefaultTimeout(12_000)
      page.on('pageerror', error => browserErrors.push(error.message))
      await page.addInitScript(observeLayoutShift)
      await page.emulateMedia({ colorScheme: 'light' })
      const overview = page.getByRole('region', { name: 'SYNTHETIC · Warm-up', exact: true })
      const post = page.locator('.campaign-post')
      const v2ex = page.getByRole('region', { name: 'V2EX review', exact: true })
      const liveUrl = scope => scope.getByRole('textbox', { name: 'Live URL (optional)', exact: true })
      const xhs = page.getByRole('region', { name: '小红书 review', exact: true })
      const pack = page.getByRole('dialog', { name: '小红书 Handoff Pack', exact: true })
      for (const width of [1280, 390]) {
        if (width === 390) {
          await page.addInitScript(() => {
            Object.defineProperty(navigator, 'canShare', { value: ({ files }) => files?.length > 0 })
            Object.defineProperty(navigator, 'share', {
              value: async ({ files }) => { window.syntheticSharedNames = files.map(file => file.name) },
            })
          })
        }
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
        // Each viewport starts from the default campaign after the persistence journey above.
        if (width === 390) await page.evaluate(() => localStorage.removeItem('kirzner-campaigns-selection'))
        await visit(page, '/campaigns', 'Campaigns', origin)
        await overview.getByText('Published / Tracked', { exact: true }).waitFor()
        if (width === 390) {
          const campaignFold = page.locator('.page-heading-row .mobile-filter-fold')
          assert.equal(await page.locator('.campaign-selector:visible').count(), 0)
          const [headingBox, foldBox] = await Promise.all([
            page.getByRole('heading', { level: 1, name: 'Campaigns', exact: true }).boundingBox(),
            campaignFold.locator('.mobile-fold-trigger').boundingBox(),
          ])
          assert.ok(headingBox && foldBox && Math.abs((headingBox.y + headingBox.height / 2) - (foldBox.y + foldBox.height / 2)) < 16)
          await page.screenshot({ path: `${artifacts}/after-campaigns-390.png`, fullPage: true, animations: 'disabled' })
          await campaignFold.locator('.mobile-fold-trigger').click()
          await switchCampaignAndCheckLayout(page, campaignFold.getByRole('combobox', { name: 'Campaign', exact: true }), origin)
          assert.equal(await campaignFold.evaluate(element => element.open), false)
          await campaignFold.locator('.mobile-fold-trigger').click()
          await campaignFold.getByRole('combobox', { name: 'Campaign', exact: true }).selectOption(id)
          await overview.waitFor()
          const postFold = page.locator('.campaign-post-heading .mobile-fold')
          assert.equal(await page.locator('.campaign-post-list:visible').count(), 0)
          await postFold.locator('.mobile-fold-trigger').click()
          await postFold.getByRole('button', { name: 'post-2', exact: true }).click()
          await post.getByRole('heading', { name: 'SYNTHETIC · Campaign post 2', exact: true }).waitFor()
          const channelFold = page.locator('.campaign-review header .mobile-channel-fold')
          assert.equal(await page.locator('.campaign-channel-picker:visible').count(), 0)
          await channelFold.locator('.mobile-fold-trigger').click()
          await channelFold.getByRole('combobox', { name: 'Post channel', exact: true }).selectOption('juejin')
          await page.getByRole('region', { name: '掘金 review', exact: true }).waitFor()
          await postFold.locator('.mobile-fold-trigger').click()
          await postFold.getByRole('button', { name: 'post-1', exact: true }).click()
          await selectCampaignChannel(page, width, 'bluesky', 'Bluesky')
        }
        if (width === 1280) {
          const selector = page.getByRole('combobox', { name: 'Campaign', exact: true })
          await switchCampaignAndCheckLayout(page, selector, origin)
          await selector.selectOption(id)
          await overview.waitFor()
        }
        await post.getByRole('heading', { name: 'SYNTHETIC · Campaign post 1', exact: true }).waitFor()
        const bluesky = page.getByRole('region', { name: 'Bluesky review', exact: true })
        await bluesky.getByRole('button', { name: 'Hold', exact: true }).click()
        const reasons = bluesky.getByRole('group', { name: 'Hold reason', exact: true })
        assert.deepEqual(await reasons.getByRole('button').allTextContents(), ['Timing', 'Wording', 'Waiting on launch', 'Platform gate'])
        assert.equal(await reasons.locator('input, textarea').count(), 0)
        await reasons.getByRole('button', { name: 'Timing', exact: true }).click()
        await bluesky.getByText('Hold: Timing', { exact: true }).waitFor()
        await page.reload()
        await bluesky.getByText('Hold: Timing', { exact: true }).waitFor()
        const approve = bluesky.getByRole('button', { name: 'Approve', exact: true })
        assert.equal(await approve.isDisabled(), true)
        await bluesky.getByText('Clear the hold to enable Approve.', { exact: true }).waitFor()
        await bluesky.getByRole('button', { name: 'Clear hold', exact: true }).click()
        await bluesky.getByText('Approved', { exact: true }).waitFor()
        const askForRevision = bluesky.getByRole('button', { name: 'Ask for revision', exact: true })
        await askForRevision.click()
        const send = bluesky.getByRole('button', { name: 'Send to agent', exact: true })
        assert.equal(await send.isDisabled(), true)
        await bluesky.getByText('Choose a suggestion or enter a note to enable sending.', { exact: true }).waitFor()
        const note = bluesky.getByRole('textbox', { name: 'Note to the agent', exact: true })
        await note.fill('a'.repeat(301))
        assert.equal(await send.isDisabled(), true)
        await bluesky.getByText('Use at most 300 characters including suggestions.', { exact: true }).waitFor()
        await bluesky.getByRole('button', { name: 'Less hype', exact: true }).click()
        await note.fill('Use a concrete example.')
        const { promise: revisionResponse, resolve: releaseRevision } = Promise.withResolvers()
        await page.route('**/bluesky/request-revision', async route => {
          await revisionResponse
          await route.continue()
        }, { times: 1 })
        try {
          await send.click()
          for (const message of ['Sending revision request…', 'Saving your review…', 'Saving…']) {
            await bluesky.getByText(message, { exact: true }).waitFor()
          }
          assert.equal(await send.isDisabled(), true)
          assert.equal(await approve.isDisabled(), true)
          assert.equal(await askForRevision.isDisabled(), true)
        } finally {
          releaseRevision()
        }
        await bluesky.getByText('Revision requested: Less hype · Use a concrete example.', { exact: true }).waitFor()
        await page.reload()
        await bluesky.getByText('Revision requested', { exact: true }).waitFor()
        await bluesky.getByText('Revision requested: Less hype · Use a concrete example.', { exact: true }).waitFor()
        await approve.click()
        await bluesky.getByText('Approved', { exact: true }).waitFor()
        await bluesky.getByText('Already approved — switch to another channel tab or click Ask for revision to change it.', { exact: true }).waitFor()
        assert.equal(await approve.isDisabled(), true)
        await selectCampaignCopyView(bluesky, width, 'Diff vs saved')
        await bluesky.getByText('No changes since the saved copy.', { exact: true }).waitFor()

        const overLimit = await selectCampaignChannel(page, width, 'x', 'X')
        await overLimit.getByText('Shorten copy to the channel limit (280 chars for X, 300 for Bluesky) to enable Approve.', { exact: true }).waitFor()
        assert.equal(await overLimit.getByRole('button', { name: 'Approve', exact: true }).isDisabled(), true)

        await selectCampaignPost(page, width, 'post-2')
        await post.getByRole('heading', { name: 'SYNTHETIC · Campaign post 2', exact: true }).waitFor()
        const x = await selectCampaignChannel(page, width, 'x', 'X')
        await selectCampaignCopyView(x, width, 'Diff vs saved')
        const copyView = x.locator(width <= 720 ? '.campaign-copy-view-mobile' : '.campaign-copy-view-desktop')
        assert.equal(await copyView.locator('button', { hasText: 'Diff vs saved' }).getAttribute('aria-pressed'), 'true')
        assert.equal(await x.locator('del').textContent(), 'prepared')
        assert.equal(await x.locator('ins').textContent(), 'revised')
        await selectCampaignCopyView(x, width, 'View copy')
        await x.getByText('SYNTHETIC · Copy revised for this channel.', { exact: true }).waitFor()
        await selectCampaignCopyView(x, width, 'Diff vs saved')
        await x.locator('ins').waitFor()
        if (width === 390) {
          assert.equal(await page.getByRole('region', { name: 'Post channels', exact: true }).count(), 0)
          assert.equal(await x.locator('.campaign-copy').evaluate(copy => parseFloat(getComputedStyle(copy).fontSize) >= 15), true)
          const shortControls = await page.locator('.campaign-workspace :is(button, select, input, a):visible').evaluateAll(
            controls => controls.filter(control => control.getBoundingClientRect().height < 44).map(control => control.textContent),
          )
          assert.deepEqual(shortControls, [])
          await assertLayout(page, width, 'light')
          await capture(page, 'campaign-review-cockpit', { width, theme: 'light' })
          await page.emulateMedia({ colorScheme: 'dark' })
          await page.waitForFunction(() => document.documentElement.classList.contains('dark'))
          await assertLayout(page, width, 'dark')
          await capture(page, 'campaign-review-cockpit', { width, theme: 'dark' })
          await page.emulateMedia({ colorScheme: 'light' })
          await page.waitForFunction(() => !document.documentElement.classList.contains('dark'))
        }

        await selectCampaignPost(page, width, 'post-1')
        await selectCampaignChannel(page, width, 'v2ex', 'V2EX')
        await v2ex.getByText('Manual only', { exact: true }).waitFor()
        const urlInput = liveUrl(v2ex)
        await urlInput.waitFor()
        await assertLayout(page, width, 'light', { inputs: 1 })
        const borderColor = () => urlInput.evaluate(input => getComputedStyle(input).borderTopColor)
        const defaultBorder = await borderColor()
        const mark = v2ex.getByRole('button', { name: 'Mark Posted', exact: true })
        const markV2ex = async () => {
          const [response] = await Promise.all([
            page.waitForResponse(response => response.request().method() === 'POST' && response.url().endsWith('/v2ex/mark-posted')),
            width === 390 ? mark.tap() : mark.click(),
          ])
          return response
        }
        const invalidUrl = 'http://example.com/synthetic-v2ex'
        await urlInput.fill(invalidUrl)
        await selectCampaignChannel(page, width, 'xiaohongshu', '小红书')
        assert.equal(await liveUrl(xhs).inputValue(), '')
        await selectCampaignChannel(page, width, 'v2ex', 'V2EX')
        await selectCampaignPost(page, width, 'post-2')
        assert.equal(await urlInput.inputValue(), '')
        await selectCampaignPost(page, width, 'post-1')
        assert.equal(await urlInput.inputValue(), invalidUrl)
        const rejected = await markV2ex()
        assert.equal(rejected.status(), 422)
        const urlError = v2ex.getByRole('alert').filter({ hasText: /^Campaign links must be HTTPS URLs without credentials$/ })
        await urlError.waitFor()
        assert.equal(await urlInput.getAttribute('aria-invalid'), 'true')
        assert.notEqual(await borderColor(), defaultBorder, `Invalid URL border at ${width}px`)
        assert.equal(await borderColor(), await urlError.evaluate(alert => getComputedStyle(alert).color))
        assert.equal(await urlInput.inputValue(), invalidUrl)
        assert.equal(await v2ex.getByRole('link', { name: 'Open live', exact: true }).count(), 0)
        const publishedUrl = `https://example.com/synthetic-v2ex-${width}`
        await urlInput.fill(`  ${publishedUrl}  `)
        await urlError.waitFor({ state: 'detached' })
        assert.equal(await urlInput.getAttribute('aria-invalid'), null)
        assert.equal(await borderColor(), defaultBorder)
        const published = await markV2ex()
        assert.equal(published.status(), 200, await published.text())
        assert.deepEqual(published.request().postDataJSON(), { posted_url: publishedUrl })
        const live = v2ex.getByRole('link', { name: 'Open live', exact: true })
        await live.waitFor()
        assert.equal(await live.getAttribute('href'), publishedUrl)
        assert.equal(await live.getAttribute('target'), '_blank')
        assert.equal((await detail()).posts[0].channels.find(item => item.channel === 'v2ex').posted_url, publishedUrl)
        await v2ex.getByRole('button', { name: 'Undo posted', exact: true }).click()
        await urlInput.waitFor()
        assert.equal(await urlInput.inputValue(), '')

        const prefillCommand = channel => `kirzner browser prefill --campaign ${slug} --post post-1 --channel ${channel}`
        if (width === 1280) {
          for (const [name, channel] of [['WeChat', 'wechat_oa'], ['掘金', 'juejin'], ['知乎', 'zhihu'], ['V2EX', 'v2ex']]) {
            const review = await selectCampaignChannel(page, width, channel, name)
            await review.getByRole('button', { name: 'Handoff Pack', exact: true }).click()
            const handoff = page.getByRole('dialog', { name: `${name} Handoff Pack`, exact: true })
            await handoff.waitFor()
            if (channel !== 'v2ex') {
              await handoff.getByText(prefillCommand(channel), { exact: true }).waitFor()
            } else {
              assert.equal(await handoff.getByRole('button', { name: 'Copy prefill command', exact: true }).count(), 0)
            }
            await handoff.getByRole('button', { name: 'Close', exact: true }).click()
            await page.locator('dialog.campaign-pack').waitFor({ state: 'detached' })
          }
        }
        await selectCampaignChannel(page, width, 'xiaohongshu', '小红书')
        await xhs.getByRole('button', { name: 'Handoff Pack', exact: true }).click()
        await pack.waitFor()
        await pack.getByText(prefillCommand('xiaohongshu'), { exact: true }).waitFor()
        assert.equal(await pack.getByRole('link', { name: 'Open 小红书', exact: true }).getAttribute('href'),
          'https://creator.xiaohongshu.com/publish/publish')
        await liveUrl(pack).waitFor()
        assert.equal(await pack.locator('input, textarea, form').count(), 1)
        assert.equal(await pack.evaluate(element => element.scrollWidth <= element.clientWidth), true)
        await assertLayout(page, width, 'light', { inputs: 2 })
        const clippedControls = await page.locator('.campaign-publication').evaluateAll(groups => groups.flatMap(group => {
          const bounds = group.parentElement.getBoundingClientRect()
          return Array.from(group.querySelectorAll('button, input')).flatMap(control => {
            const rect = control.getBoundingClientRect()
            return rect.left < bounds.left || rect.right > bounds.right ? [control.outerHTML] : []
          })
        }))
        assert.deepEqual(clippedControls, [], `Publication controls fit at ${width}px`)
        const assets = (await detail()).posts[0].channels.at(-1).assets
        const files = pack.getByRole('link', { name: /^Download image/ })
        assert.deepEqual(await files.evaluateAll(links => links.map(link => link.getAttribute('href'))),
          assets.map(asset => `/api/campaigns/${id}/assets/${asset.id}?download=1`))
        for (const alt of ['Synthetic first slide', 'Synthetic second slide']) {
          const image = pack.getByRole('img', { name: alt, exact: true })
          await image.waitFor()
          await image.evaluate(element => element.decode())
        }
        await capture(page, 'campaign-pack', { width, theme: 'light' })
        if (width === 1280) {
          await pack.getByRole('button', { name: 'Copy prefill command', exact: true }).click()
          await pack.getByText('Prefill command copied.', { exact: true }).waitFor()
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), prefillCommand('xiaohongshu'))
          await pack.getByRole('button', { name: 'Copy Copy', exact: true }).click()
          await pack.getByText('Copy copied.', { exact: true }).waitFor()
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), items[0].copy_text)
          await pack.getByRole('button', { name: 'Copy Tags', exact: true }).click()
          await pack.getByText('Tags copied.', { exact: true }).waitFor()
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), items[0].tags.join(' '))
          await pack.getByRole('button', { name: 'Copy Link', exact: true }).click()
          await pack.getByText('Link copied.', { exact: true }).waitFor()
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), items[0].target_url)
          const [download] = await Promise.all([page.waitForEvent('download'), files.first().click()])
          assert.equal(download.suggestedFilename(), assets[0].filename)
        } else {
          await pack.getByRole('button', { name: 'Save / Share Images', exact: true }).click()
          assert.deepEqual(await page.evaluate(() => window.syntheticSharedNames),
            assets.map((asset, index) => `0${index + 1}-${asset.filename}`))
        }
        const packUrl = `https://example.com/synthetic-xiaohongshu-${width}`
        await liveUrl(pack).fill(packUrl)
        const packMark = pack.getByRole('button', { name: 'Mark Posted', exact: true })
        const markPack = async () => {
          const [response] = await Promise.all([
            page.waitForResponse(response => response.request().method() === 'POST' && response.url().endsWith('/xiaohongshu/mark-posted')),
            width === 390 ? packMark.tap() : packMark.click(),
          ])
          return response
        }
        const marked = await markPack()
        assert.equal(marked.status(), 200)
        assert.deepEqual(marked.request().postDataJSON(), { posted_url: packUrl })
        assert.equal((await marked.json()).owner_steps, 3)
        const packLive = pack.getByRole('link', { name: 'Open live', exact: true })
        await packLive.waitFor()
        assert.equal(await packLive.getAttribute('href'), packUrl)
        assert.equal(await packLive.getAttribute('target'), '_blank')
        assert.equal(await pack.getByRole('button', { name: 'Copy prefill command', exact: true }).count(), 0)
        assert.equal(await pack.evaluate(element => element.scrollWidth <= element.clientWidth), true)
        const undo = pack.getByRole('button', { name: 'Undo posted', exact: true })
        await undo.click()
        await liveUrl(pack).waitFor()
        if (width === 390) {
          const markedWithoutUrl = await markPack()
          assert.equal(markedWithoutUrl.status(), 200)
          assert.deepEqual(markedWithoutUrl.request().postDataJSON(), {})
          const posted = await markedWithoutUrl.json()
          assert.equal(posted.posted_url, null)
          assert.equal(posted.owner_steps, 3)
          await undo.waitFor()
          assert.equal(await packLive.count(), 0)
        }
        await pack.getByRole('button', { name: 'Close', exact: true }).click()
      }
      await xhs.getByText('Posted · Tracking', { exact: true }).waitFor()
      await post.getByText(/3 owner steps$/).waitFor()
      await overview.getByText('1 / 2', { exact: true }).waitFor()
      await overview.getByText('1.5', { exact: true }).waitFor()
      await page.reload()
      await post.getByRole('heading', { name: 'SYNTHETIC · Campaign post 1', exact: true }).waitFor()
      await selectCampaignChannel(page, 390, 'xiaohongshu', '小红书')
      await xhs.getByText('Posted · Tracking', { exact: true }).waitFor()
      await post.getByText(/3 owner steps$/).waitFor()
      await xhs.getByRole('button', { name: 'Undo posted', exact: true }).click()
      await xhs.getByText('Approved', { exact: true }).waitFor()
      await post.getByText(/0 owner steps$/).waitFor()
      assert.equal((await detail()).posts[0].channels.at(-1).status, 'approved')
    } finally {
      await context.close()
    }
  })
}

async function verifyCredentialReadiness(page, credential, ownerToken) {
  const auditApi = url => url.pathname === '/api/credentials/audit'
  const providerToken = 'synthetic-audit-provider-token'
  const ciphertext = 'synthetic-audit-ciphertext'
  await page.route(auditApi, async route => {
    const response = await route.fetch()
    const audit = await response.json()
    // Synthetic canaries exercise metadata-only rendering if an audit row gains extra fields.
    const events = audit.events.map(event => ({ ...event, payload: { token: providerToken }, ciphertext }))
    await route.fulfill({ response, json: { ...audit, events } })
  }, { times: 1 })

  await credential.getByRole('heading', { name: 'GitHub', exact: true }).waitFor()
  await credential.getByText('synthetic-reviewer', { exact: true }).waitFor()
  await credential.locator('.badge[data-tone="error"]').filter({ hasText: /^failed$/ }).waitFor()
  const activeVersion = credential.locator('dl > div').filter({ hasText: /^Active version/ })
  assert.equal(await activeVersion.locator('dd').textContent(), '1')
  const lastChecked = credential.locator('dl > div').filter({ hasText: /^Last checked/ }).locator('time')
  assert.match(await lastChecked.textContent(), /^Nov 30, 2026.*11:30 AM UTC$/)
  assert.equal(await lastChecked.getAttribute('datetime'), '2026-11-30T11:30:00.000Z')

  await credential.getByRole('button', { name: 'Activity', exact: true }).click()
  const activity = credential.getByRole('region', { name: 'Credential activity', exact: true })
  const created = activity.getByRole('listitem').filter({ hasText: 'user synthetic-owner' })
  await created.getByText('create', { exact: true }).waitFor()
  await created.getByText('user synthetic-owner', { exact: true }).waitFor()
  await created.locator('.badge[data-tone="good"]').filter({ hasText: /^Succeeded$/ }).waitFor()
  assert.equal(await created.locator('time').getAttribute('datetime'), '2026-11-30T11:00:00.000Z')
  await created.getByText(/^Nov 30, 2026.*11:00 AM UTC$/).waitFor()

  const desktop = page.viewportSize()
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    await assertLayout(page, width, 'light')
    const fits = await activity.evaluate(section => [document.documentElement, section.closest('article'), section]
      .every(element => element.scrollWidth <= element.clientWidth))
    assert.ok(fits, `Credential or activity overflow at ${width}px`)
    const leaked = await page.evaluate(secrets => secrets.some(secret => document.documentElement.outerHTML.includes(secret)),
      [ownerToken, providerToken, ciphertext])
    assert.equal(leaked, false, `Credential or audit secret exposed at ${width}px`)
  }
  await page.setViewportSize(desktop)
  return activity
}

async function verifyOwnerJourney(browser) {
  await withOwnerFixture(async ({ origin, token, credentialId, seedMonitoring }) => {
    // Keep bearer-header and password input activity out of the exported Playwright trace.
    const context = await browser.newContext({ hasTouch: true })
    try {
      const page = await context.newPage()
      page.setDefaultTimeout(12_000)
      page.on('pageerror', error => browserErrors.push(error.message))
      await page.setViewportSize({ width: 1280, height: 900 })
      await page.emulateMedia({ colorScheme: 'light' })
      const main = page.getByRole('main')
      const unlock = main.getByRole('region', { name: 'Unlock credentials and monitoring', exact: true })
      const ownerInput = unlock.getByLabel('Owner token', { exact: true })
      const unlockButton = unlock.getByRole('button', { name: 'Unlock session', exact: true })
      const status = main.getByRole('region', { name: 'Connection status', exact: true })
      const lockButton = page.getByRole('button', { name: 'Lock owner session', exact: true })
      const nav = page.getByRole('navigation', { name: 'Publishing', exact: true })
      const queueLink = nav.getByRole('link', { name: 'Queue', exact: true })
      const campaignsLink = nav.getByRole('link', { name: 'Campaigns', exact: true })
      const monitoringLink = nav.getByRole('link', { name: 'Monitoring', exact: true })
      const monitoringUrl = origin + '/api/monitoring/summary'
      const publications = main.getByRole('region', { name: 'Campaign Publications', exact: true })
      const followers = main.locator('.kpi').filter({ hasText: 'Bluesky Followers' }).getByText('42', { exact: true })
      const chart = main.getByRole('img', { name: /^Daily activity/ })
      const credentialsLink = nav.getByRole('link', { name: 'Credentials', exact: true })

      for (const path of ['/api/credentials', '/api/credentials/audit', '/api/monitoring/summary']) {
        assert.equal((await fetch(`${origin}${path}`)).status, 401, path)
      }
      const get = (path, body, expectedStatus) => api(path, body, expectedStatus, origin)
      const article = await get('/api/articles', { title: 'SYNTHETIC · Monitored article', body_markdown: '# Synthetic article' }, 201)
      const pkg = await get(`/api/articles/${article.id}/package`, { platforms: ['csdn'] })
      const ws = await get('/api/workspace')
      await get('/api/workspace', {
        expected_revision: ws.revision,
        command: { type: 'decide_proposal', experiment_id: pkg.experiment_id, version: 1, approved: true, reason: 'Synthetic monitoring fixture approval.' },
      })
      await get('/api/publish/record', {
        experiment_id: pkg.experiment_id, version: 1, package_digest: pkg.packages[0].package_digest, url: articlePostUrl,
      })

      let monitoringReads = 0
      page.on('request', request => {
        if (new URL(request.url()).pathname === '/api/monitoring/summary') monitoringReads++
      })
      await visit(page, '/', 'Publishing queue', origin)
      await main.getByRole('region', { name: 'Exceptions', exact: true }).waitFor()
      assert.equal(monitoringReads, 0)
      await page.getByRole('link', { name: 'Unlock owner session', exact: true }).click()
      await main.getByRole('heading', { name: 'Monitoring', exact: true }).waitFor()
      await unlock.waitFor()
      assert.equal(monitoringReads, 0)
      assert.equal(await chart.count(), 0)
      assert.equal(await ownerInput.getAttribute('type'), 'password')
      await ownerInput.fill('kz_owner_synthetic_invalid')
      await unlockButton.click()
      await unlock.getByRole('alert').filter({ hasText: /^The owner token was rejected\.$/ }).waitFor()
      assert.equal(await ownerInput.inputValue(), '')

      async function unlockOwner() {
        await ownerInput.fill(token)
        await unlockButton.click()
        await lockButton.waitFor()
        assert.equal(await ownerInput.count(), 0)
      }

      // Hold a successful verification after reading its body so it can finish even after abort.
      const heldVerification = await page.evaluateHandle(() => {
        let started, release, finished, signal
        const waiting = new Promise(resolve => { started = resolve })
        const held = new Promise(resolve => { release = resolve })
        const returned = new Promise(resolve => { finished = resolve })
        const original = window.fetch
        window.fetch = async (input, options) => {
          if (input !== '/api/credentials') return original.call(window, input, options)
          window.fetch = original
          signal = options.signal
          const response = await original.call(window, input, options)
          const read = response.json.bind(response)
          response.json = async () => {
            const data = await read()
            started()
            await held
            finished()
            return data.map(credential => ({ ...credential, account_label: 'stale-race-account' }))
          }
          return response
        }
        return {
          waiting,
          async finish() {
            release()
            await returned
            await new Promise(resolve => setTimeout(resolve, 0))
            return signal.aborted
          },
        }
      })
      await ownerInput.fill(token)
      await unlockButton.click()
      await heldVerification.evaluate(state => state.waiting)
      await credentialsLink.click()
      await main.getByRole('heading', { name: 'Credentials', exact: true, level: 1 }).waitFor()
      await unlock.getByRole('status').filter({ hasText: 'Verifying owner token…' }).waitFor()
      await unlockOwner()
      await status.waitFor()
      await page.getByText('Workspace tools', { exact: true }).click()
      await page.getByRole('navigation', { name: 'Workspace tools', exact: true })
        .getByRole('link', { name: 'Settings', exact: true }).click()
      const blueskyChannel = main.getByRole('button', { name: /Bluesky/ })
      await blueskyChannel.click()
      await blueskyChannel.getByText('not connected', { exact: true }).waitFor()
      assert.equal(await blueskyChannel.getAttribute('aria-pressed'), 'true')
      const settingsViewport = page.viewportSize()
      const settingsTheme = await page.locator('html').evaluate(element =>
        element.classList.contains('dark') || element.dataset.theme === 'dark' ? 'dark' : 'light')
      for (const [width, theme, name] of [
        [390, 'light', 'after-settings-390-light.png'], [390, 'dark', 'after-settings-390-dark.png'],
        [1280, 'light', 'after-settings-1280-light.png'], [1280, 'dark', 'after-settings-1280-dark.png'],
      ]) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
        await page.emulateMedia({ colorScheme: theme })
        await page.waitForFunction(want => document.documentElement.classList.contains('dark') === (want === 'dark'), theme)
        if (width === 390) {
          const brand = page.locator('.brand')
          await page.getByText('Signed in as owner', { exact: true }).waitFor()
          const box = await brand.boundingBox()
          assert.ok(box && box.height <= 48, `Brand wrapped at 390px: ${box?.height}px`)
          assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), 'Horizontal overflow at 390px on unlocked settings')
        }
        await blueskyChannel.getByText('not connected', { exact: true }).waitFor()
        await page.screenshot({ path: `${artifacts}/${name}`, fullPage: true, animations: 'disabled' })
      }
      await page.emulateMedia({ colorScheme: settingsTheme })
      await page.waitForFunction(want => document.documentElement.classList.contains('dark') === (want === 'dark'), settingsTheme)
      await page.setViewportSize(settingsViewport)
      await main.getByRole('link', { name: 'Connect in Credentials', exact: true }).click()
      await status.waitFor()

      // The unlock form hides the cache until verification succeeds and replaces it.
      // Get the live QueryClient from its React provider without exposing it in the app.
      const queryClient = await page.evaluateHandle(() => {
        const container = document.getElementById('root')
        const rootKey = Object.keys(container).find(key => key.startsWith('__reactContainer$'))
        for (let fiber = container[rootKey]?.stateNode?.current; fiber; fiber = fiber.child) {
          const client = fiber.memoizedProps?.client
          if (typeof client?.getQueryCache === 'function') return client
        }
        throw new Error('Could not find the workspace QueryClient')
      })
      const ownerQueries = () => queryClient.evaluate(client =>
        client.getQueryCache().findAll({ queryKey: ['owner'] }).length)
      assert.ok(await ownerQueries() > 0, 'Successful verification populates the Owner cache')
      await lockButton.click()
      await unlock.waitFor()
      assert.equal(await heldVerification.evaluate(state => state.finish()), true, 'The first verification was aborted')
      await heldVerification.dispose()
      assert.equal(await ownerQueries(), 0, 'The released verification did not restore any Owner query')
      assert.equal(await unlock.isVisible(), true)
      assert.equal(await status.count(), 0)
      assert.equal(await main.getByRole('article').count(), 0)
      assert.equal(await lockButton.count(), 0)
      await monitoringLink.click()
      await main.getByRole('heading', { name: 'Monitoring', exact: true, level: 1 }).waitFor()
      await unlock.waitFor()
      assert.equal(await main.locator('.kpis').count(), 0)
      assert.equal(monitoringReads, 0)

      await credentialsLink.click()
      await main.getByRole('heading', { name: 'Credentials', exact: true, level: 1 }).waitFor()
      const credentialsUrl = origin + '/api/credentials'
      let releaseVerification
      const verificationGate = new Promise(resolve => { releaseVerification = resolve })
      await page.route(credentialsUrl, async route => {
        await verificationGate
        await route.continue()
      }, { times: 1 })
      const credential = status.getByRole('article', { name: 'GitHub · synthetic-reviewer', exact: true })
      try {
        const freshVerification = page.waitForRequest(credentialsUrl)
        await ownerInput.fill(token)
        await unlockButton.click()
        await freshVerification
        assert.equal(await main.getByText('stale-race-account', { exact: true }).count(), 0)
        assert.equal(await ownerQueries(), 0, 'The Owner cache is empty while fresh verification is pending')
        releaseVerification()
        await credential.waitFor()
      } finally {
        releaseVerification()
        await page.unroute(credentialsUrl)
        await queryClient.dispose()
      }

      await monitoringLink.click()
      await main.getByText('No daily snapshots in this range.', { exact: true }).waitFor()
      await publications.getByText('No campaign publications recorded yet.', { exact: true }).waitFor()
      assert.equal(await chart.count(), 0)
      assert.ok(monitoringReads > 0)
      await credentialsLink.click()
      await credential.getByText('failed', { exact: true }).waitFor()
      await credential.getByText('Provider rejected credential authentication', { exact: true }).waitFor()
      const lastUsed = credential.locator('dl > div').filter({ hasText: /^Last used/ }).locator('time')
      assert.match(await lastUsed.textContent(), /^Nov 30, 2026.*11:00 AM UTC$/)
      assert.equal(await lastUsed.getAttribute('datetime'), '2026-11-30T11:00:00.000Z')
      const expires = credential.locator('dl > div').filter({ hasText: /^Expires/ }).locator('time')
      assert.match(await expires.textContent(), /^Dec 15, 2026.*11:00 AM UTC$/)
      assert.equal(await expires.getAttribute('datetime'), '2026-12-15T11:00:00.000Z')
      const connection = main.getByRole('region', { name: 'Connect a provider', exact: true })
      const manual = connection.getByText('Manual token fallback', { exact: true })
      assert.equal(await connection.locator('input').count(), 0)
      await assertLayout(page, 1280, 'light')

      const activity = await verifyCredentialReadiness(page, credential, token)

      await page.evaluate(() => {
        const original = window.fetch
        window.__kirznerFetchCredentials = []
        window.fetch = (input, options) => {
          window.__kirznerFetchCredentials.push({ path: String(input), method: options?.method, credentials: options?.credentials })
          return original.call(window, input, options)
        }
      })

      // Fail writes synthetically to verify write-only request shapes without calling a live provider.
      async function verifyClearedWrite(path, section, fields, body, submitName, errorCode) {
        let requestBody
        let release
        const released = new Promise(resolve => { release = resolve })
        const pattern = `${origin}${path}`
        await page.route(pattern, async route => {
          if (route.request().method() !== 'POST') return route.continue()
          requestBody = route.request().postDataJSON()
          await released
          await route.fulfill({ status: 422, json: { code: errorCode, error: 'Synthetic provider error echoing synthetic-password-value' } })
        })
        try {
          for (const [label, value] of Object.entries(fields)) {
            const input = section.getByLabel(label, { exact: true })
            assert.equal(await input.getAttribute('type'), label === 'AppID' ? 'text' : 'password')
            await input.fill(value)
          }
          assert.equal(await section.getByLabel(/account label/i).count(), 0)
          await section.getByRole('button', { name: submitName, exact: true }).click()
          for (const label of Object.keys(fields)) assert.equal(await section.getByLabel(label, { exact: true }).inputValue(), '')
          release()
          const message = errorCode === 'wechat_ip_not_allowed'
            ? /^WeChat rejected the source IP \(40164\)\. Check the Official Account IP allowlist \(IP白名单\)\.$/
            : /^The provider could not verify the credential or its target\.$/
          await section.getByRole('alert').filter({ hasText: message }).waitFor()
          assert.deepEqual(requestBody, body)
          assert.equal((await main.textContent()).includes('synthetic-password-value'), false)
        } finally {
          release()
          await page.unroute(pattern)
        }
      }

      await credential.getByRole('button', { name: 'Rotate', exact: true }).click()
      const rotation = credential.getByRole('region', { name: 'Rotate credential', exact: true })
      await verifyClearedWrite(`/api/credentials/${credentialId}/rotate`, credential,
        { Token: 'synthetic-password-value' }, { expected_version: 1, payload: { token: 'synthetic-password-value' } }, 'Save replacement')
      await rotation.waitFor()
      await credential.getByRole('button', { name: 'Rotate', exact: true }).click()
      await manual.click()
      const picker = connection.getByRole('combobox', { name: 'Provider', exact: true })
      await connection.getByLabel('Identifier', { exact: true }).waitFor()
      assert.equal(await connection.getByLabel('App password', { exact: true }).getAttribute('type'), 'password')
      await picker.selectOption('vercel')
      await verifyClearedWrite('/api/credentials', connection,
        { Token: 'synthetic-password-value', 'Project ID': 'synthetic-project' },
        { provider: 'vercel', kind: 'api_token', payload: { token: 'synthetic-password-value', project_id: 'synthetic-project' } },
        'Connect credential')
      const manualRequest = await page.evaluate(() => window.__kirznerFetchCredentials.find(request => request.path === '/api/credentials' && request.method === 'POST'))
      assert.equal(manualRequest?.credentials, 'omit', 'Manual credential writes omit cookies')
      assert.equal(await connection.getByLabel('Team ID (optional)', { exact: true }).getAttribute('type'), 'password')
      await picker.selectOption({ label: 'WeChat Official Account' })
      await connection.getByText('Enter both AppID and AppSecret to continue.', { exact: true }).waitFor()
      assert.equal(await connection.getByRole('button', { name: 'Connect credential' }).isDisabled(), true)
      assert.equal(await connection.getByLabel('AppSecret', { exact: true }).getAttribute('autocomplete'), 'off')
      await connection.getByText(/validates AppID and AppSecret with WeChat’s stable_token/).waitFor()
      await assertLayout(page, 1280, 'light', { forms: 1, inputs: 2 })
      await page.setViewportSize({ width: 390, height: 844 })
      await assertLayout(page, 390, 'light', { forms: 1, inputs: 2 })
      await verifyClearedWrite('/api/credentials', connection,
        { AppID: 'wx_synthetic', AppSecret: 'synthetic-password-value' },
        { provider: 'wechat_oa', kind: 'api_token', payload: { app_id: 'wx_synthetic', app_secret: 'synthetic-password-value' } },
        'Connect credential', 'wechat_ip_not_allowed')
      await assertLayout(page, 390, 'light', { forms: 1, inputs: 2 })
      await page.setViewportSize({ width: 1280, height: 900 })
      await manual.click()

      const connectX = main.getByRole('region', { name: 'X account', exact: true })
      const xButton = connectX.getByRole('button', { name: 'Connect X', exact: true })
      const xStart = `${origin}/api/credentials/oauth/x/start`
      let xResponse = { status: 503, json: { error: 'Synthetic setup failure' } }
      let xRequest
      await page.route(xStart, async route => {
        xRequest = route.request()
        await route.fulfill(xResponse)
      })
      await xButton.click()
      await connectX.getByRole('alert').filter({ hasText: 'Could not start X sign-in.' }).waitFor()
      assert.equal(await xButton.isEnabled(), true, 'X connect is re-enabled after an error')
      assert.equal(xRequest.method(), 'POST')
      assert.equal(xRequest.headers().authorization, `Bearer ${token}`)
      const xFetchOptions = await page.evaluate(() => window.__kirznerFetchCredentials.find(request => request.path === '/api/credentials/oauth/x/start'))
      assert.equal(xFetchOptions.credentials, 'same-origin')
      for (const unsafeUrl of [
        'http://x.com/oauth',
        'https://evil.example/',
        'https://x.com.evil.example/',
        'https://x.com@evil.example/',
        'https://api.x.com/',
        'https://x.com:8443/',
        'https://user@x.com/i/oauth2/authorize',
      ]) {
        xResponse = { status: 200, json: { authorize_url: unsafeUrl, expires_at: '2026-12-03T00:00:00Z' } }
        await Promise.all([page.waitForResponse(xStart), xButton.click()])
        await connectX.getByRole('alert').filter({ hasText: 'Could not start X sign-in.' }).waitFor()
        assert.equal(await xButton.isEnabled(), true, `X connect is re-enabled after rejecting ${unsafeUrl}`)
        assert.equal(page.url(), `${origin}/credentials`, `X connect stays on Credentials after rejecting ${unsafeUrl}`)
      }
      await page.unroute(xStart)

      const revoke = credential.getByRole('button', { name: 'Revoke', exact: true })
      const confirmation = credential.getByRole('region', { name: 'Confirm revocation', exact: true })
      await revoke.click()
      await confirmation.getByRole('button', { name: 'Cancel', exact: true }).click()
      await confirmation.waitFor({ state: 'hidden' })
      await credential.getByText('failed', { exact: true }).waitFor()
      await revoke.click()
      await confirmation.getByRole('button', { name: 'Confirm revocation', exact: true }).click()
      await credential.getByText('revoked', { exact: true }).waitFor()
      await credential.getByText('No active version', { exact: true }).waitFor()
      const revoked = activity.getByRole('listitem').filter({ has: page.getByText('revoke', { exact: true }) })
      await revoked.getByText('Succeeded', { exact: true }).waitFor()

      const xPage = await page.context().newPage()
      try {
        xPage.setDefaultTimeout(12_000)
        await visit(xPage, '/credentials', 'Credentials', origin)
        const xMain = xPage.getByRole('main')
        const xUnlock = xMain.getByRole('region', { name: 'Unlock credentials and monitoring', exact: true })
        await xUnlock.getByLabel('Owner token', { exact: true }).fill(token)
        await xUnlock.getByRole('button', { name: 'Unlock session', exact: true }).click()
        await xPage.getByRole('button', { name: 'Lock owner session', exact: true }).waitFor()
        const xConnectButton = xMain.getByRole('region', { name: 'X account', exact: true })
          .getByRole('button', { name: 'Connect X', exact: true })
        await xConnectButton.waitFor()
        const authorizeUrl = 'https://x.com/i/oauth2/authorize?synthetic=1'
        await xPage.route(xStart, route => route.fulfill({
          status: 200, json: { authorize_url: authorizeUrl, expires_at: '2026-12-03T00:00:00Z' },
        }))
        await xPage.route('https://x.com/**', route => route.fulfill({
          status: 200, contentType: 'text/html', body: '<!doctype html><title>X OAuth Mock</title>',
        }))
        await xConnectButton.click()
        await xPage.waitForURL(authorizeUrl)
      } finally {
        await xPage.close()
      }

      await lockButton.click()
      await unlock.waitFor()
      await monitoringLink.click()
      await unlock.waitFor()
      seedMonitoring()
      const publication = {
        id: 'synthetic-publication-bluesky', campaign_id: 'synthetic-campaign',
        campaign_slug: 'synthetic-campaign-for-cross-channel-publications', post_id: 'synthetic-post',
        post_slug: 'synthetic-publication', title: 'SYNTHETIC · Cross-channel publication',
        channel: 'bluesky', lang: 'EN', mode: 'auto', status: 'posted', target_url: null,
        posted_url: 'https://example.com/synthetic-publication', posted_at: '2026-11-30T12:00:00.000Z',
      }
      const unsafePublication = {
        ...publication, id: 'synthetic-publication-x', channel: 'x', mode: 'pack',
        title: 'SYNTHETIC · Publication with unsafe URL', posted_url: 'javascript:alert(1)',
        posted_at: 'invalid synthetic timestamp',
      }
      // Exercise the UI contract with synthetic records alongside the real metrics fixture.
      await page.route(monitoringUrl, async route => {
        const response = await route.fetch()
        assert.equal(response.status(), 200)
        const data = await response.json()
        await route.fulfill({ response, json: { ...data, publications: [publication, unsafePublication] } })
      })

      async function assertCampaignPublications(width) {
        const posted = publications.getByRole('listitem').filter({ hasText: publication.title })
        await posted.getByText(publication.title, { exact: true }).waitFor()
        const channel = posted.getByText('Bluesky', { exact: true })
        await channel.waitFor()
        assert.equal(await channel.evaluate(element => element.classList.contains('badge')), true)
        await posted.getByText(publication.campaign_slug, { exact: true }).waitFor()
        assert.equal(await posted.getByText(/Nov 30, 2026.*UTC/).getAttribute('datetime'), publication.posted_at)
        const liveLink = posted.getByRole('link', { name: 'Open live', exact: true })
        assert.equal(await liveLink.getAttribute('href'), publication.posted_url)
        assert.equal(await liveLink.getAttribute('target'), '_blank')
        assert.equal(await liveLink.getAttribute('rel'), 'noopener noreferrer')
        const unsafe = publications.getByRole('listitem').filter({ hasText: unsafePublication.title })
        await unsafe.getByText(unsafePublication.title, { exact: true }).waitFor()
        assert.equal(await unsafe.getByRole('link').count(), 0)
        assert.equal(await unsafe.locator('time').textContent(), unsafePublication.posted_at)
        assert.ok(await publications.evaluate(element => element.scrollWidth <= element.clientWidth),
          `Campaign Publications overflows at ${width}px`)
        assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
          `Monitoring overflows at ${width}px with campaign publications`)
      }

      await unlockOwner()
      await chart.waitFor()
      await followers.waitFor()
      assert.equal(await monitoringLink.getAttribute('aria-current'), 'page')

      const range = main.getByRole('group', { name: 'Chart date range', exact: true })
      const seven = range.getByRole('button', { name: '7d', exact: true })
      const fourteen = range.getByRole('button', { name: '14d', exact: true })
      assert.equal(await fourteen.getAttribute('aria-pressed'), 'true')
      assert.equal(await chart.locator('rect.chart-bar').count(), 2)
      await seven.click()
      await seven.and(range.getByRole('button', { pressed: true })).waitFor()
      assert.equal(await seven.getAttribute('aria-pressed'), 'true')
      await chart.waitFor()
      assert.equal(await chart.locator('rect.chart-bar').count(), 1)
      await fourteen.click()
      await fourteen.and(range.getByRole('button', { pressed: true })).waitFor()
      await chart.waitFor()
      assert.equal(await chart.locator('rect.chart-bar').count(), 2)
      const legend = main.getByRole('group', { name: 'Chart series', exact: true })
      const interactions = legend.getByRole('button', { name: 'Bluesky Interactions', exact: true })
      assert.equal(await chart.locator('line.chart-line').count(), 1)
      await interactions.click()
      assert.equal(await interactions.getAttribute('aria-pressed'), 'false')
      assert.equal(await chart.locator('line.chart-line').count(), 0)
      await interactions.click()
      await chart.hover()
      const dayBreakdown = main.locator('.chart-tooltip')
      await dayBreakdown.getByText('Blog Views', { exact: true }).waitFor()
      assert.equal(await chart.locator('.chart-crosshair').count(), 1)
      await chart.press('ArrowRight')
      await dayBreakdown.getByText('Tracked Posts', { exact: true }).waitFor()
      await chart.press('Escape')
      await dayBreakdown.waitFor({ state: 'hidden' })

      const paths = main.getByRole('region', { name: 'Top Blog Paths', exact: true })
      await paths.getByText('/blog/synthetic', { exact: true }).waitFor()
      await paths.getByText('52', { exact: true }).waitFor()
      const attention = main.getByRole('region', { name: 'Attention & Replies', exact: true })
      await attention.getByText('2 unreplied', { exact: true }).waitFor()
      assert.equal(await attention.getByText('Awaiting reply', { exact: true }).count(), 2)
      assert.equal(await attention.getByRole('link', { name: 'Open thread', exact: true }).getAttribute('href'), articlePostUrl)
      assert.equal(await main.locator('[href^="javascript:"], [href^="mailto:"]').count(), 0)
      assert.equal((await attention.textContent()).includes('Synthetic raw comment'), false)
      await assertCampaignPublications(1280)
      await assertLayout(page, 1280, 'light')
      await capture(page, 'monitoring', { width: 1280, theme: 'light' })

      await queueLink.click()
      await main.getByRole('region', { name: 'Exceptions', exact: true }).waitFor()
      assert.equal(await chart.count(), 0)
      const readsBeforeCampaign = monitoringReads
      await campaignsLink.click()
      const published = main.getByRole('region', { name: 'Publishing status', exact: true })
      assert.equal(await published.getByRole('link', { name: 'Open live', exact: true }).getAttribute('href'), articlePostUrl)
      assert.equal(monitoringReads, readsBeforeCampaign)
      await published.getByRole('link', { name: article.title, exact: true }).click()
      const postActivity = main.getByRole('region', { name: 'Post activity', exact: true })
      await postActivity.getByText('Likes 9', { exact: true }).waitFor()
      assert.equal(await postActivity.getByText('Likes 77', { exact: true }).count(), 0)
      const replies = main.getByRole('region', { name: 'Unreplied comments', exact: true })
      await replies.getByRole('link', { name: 'Open thread', exact: true }).waitFor()
      await page.setViewportSize({ width: 390, height: 844 })
      await page.emulateMedia({ colorScheme: 'dark' })
      await page.waitForFunction(() => document.documentElement.classList.contains('dark'))
      await assertLayout(page, 390, 'dark')
      await monitoringLink.click()
      await main.getByRole('heading', { name: 'Activity', exact: true }).waitFor()
      assert.equal(await page.locator('.chart-legend:visible').count(), 0)
      const seriesFold = main.locator('.mobile-series-fold')
      const [activityBox, seriesBox] = await Promise.all([
        main.getByRole('heading', { name: 'Activity', exact: true }).boundingBox(),
        seriesFold.locator('.mobile-fold-trigger').boundingBox(),
      ])
      assert.ok(activityBox && seriesBox && Math.abs((activityBox.y + activityBox.height / 2) - (seriesBox.y + seriesBox.height / 2)) < 16)
      await page.screenshot({ path: `${artifacts}/after-monitoring-390.png`, fullPage: true, animations: 'disabled' })
      await seriesFold.locator('.mobile-fold-trigger').click()
      await seriesFold.getByRole('button', { name: 'Tracked Posts', exact: true }).click()
      assert.equal(await seriesFold.evaluate(element => element.open), false)
      await chart.tap()
      await dayBreakdown.getByText('Blog Views', { exact: true }).waitFor()
      const panelSwitch = paths.locator('.mobile-monitoring-fold')
      assert.equal(await attention.count(), 0)
      await panelSwitch.locator('.mobile-fold-trigger').click()
      await panelSwitch.getByRole('button', { name: 'Attention & Replies', exact: true }).click()
      await attention.getByText('2 unreplied', { exact: true }).waitFor()
      assert.equal(await paths.count(), 0)
      await assertCampaignPublications(390)
      await assertLayout(page, 390, 'dark')
      await capture(page, 'monitoring', { width: 390, theme: 'dark' })
      await page.unroute(monitoringUrl)
      await credentialsLink.click()
      await status.waitFor()
      await assertLayout(page, 390, 'dark')
      const leaked = await page.evaluate(secret => {
        const values = [location.href, document.cookie, document.body.textContent]
        for (const storage of [localStorage, sessionStorage]) {
          for (const key of Object.keys(storage)) values.push(key, storage.getItem(key))
        }
        return values.some(value => value?.includes(secret) || value?.includes('kz_owner_') || value?.includes('synthetic-password-value'))
      }, token)
      assert.equal(leaked, false)

      // Refetch while cached data is visible. A 401 must lock both screens and purge it.
      await page.clock.setFixedTime(new Date(Date.now() + 60_000))
      const auditUrl = url => new URL(url).pathname === '/api/credentials/audit'
      await page.route(auditUrl, () => {}, { times: 1 })
      const auditRequest = page.waitForRequest(request => auditUrl(request.url()))
      await credential.getByRole('button', { name: 'Activity', exact: true }).click()
      await auditRequest
      const auditAborted = page.waitForEvent('requestfailed', request => auditUrl(request.url()))
      let rejectRefetch
      const rejected = new Promise(resolve => { rejectRefetch = resolve })
      await page.route(monitoringUrl, async route => {
        await rejected
        await route.fulfill({ status: 401 })
      }, { times: 1 })
      try {
        const refetch = page.waitForRequest(monitoringUrl)
        await monitoringLink.click()
        await refetch
        await followers.waitFor()
        rejectRefetch()
        await unlock.waitFor()
        await auditAborted
        assert.equal(await followers.count(), 0)
        assert.equal(await chart.count(), 0)
        assert.equal(await main.getByRole('group', { name: 'Monitoring detail', exact: true }).count(), 0)
        await credentialsLink.click()
        await unlock.waitFor()
        assert.equal(await credential.count(), 0)
      } finally {
        rejectRefetch()
        await page.unroute(monitoringUrl)
        await page.unroute(auditUrl)
      }

      let releaseSummary
      const freshSummary = new Promise(resolve => { releaseSummary = resolve })
      await page.route(monitoringUrl, async route => {
        await freshSummary
        const response = await route.fetch()
        assert.equal(response.status(), 200)
        assert.equal(response.headers()['cache-control'], 'no-store')
        const data = await response.json()
        // Render just the latest day to exercise the one-day state.
        await route.fulfill({ response, json: { ...data, daily_series: data.daily_series.slice(-1) } })
      }, { times: 1 })
      try {
        await unlockOwner()
        await monitoringLink.click()
        await main.getByText('Loading monitoring…', { exact: true }).waitFor()
        assert.equal(await followers.count(), 0)
        assert.equal(await chart.count(), 0)
        releaseSummary()
        await main.getByText('One day of data. The chart appears once two days have snapshots.', { exact: true }).waitFor()
        assert.equal(await chart.count(), 0)
      } finally {
        releaseSummary()
        await page.unroute(monitoringUrl)
      }

      await page.reload()
      await unlock.waitFor()
      assert.equal(await ownerInput.inputValue(), '')
      await assertLayout(page, 390, 'dark', { forms: 1 })
    } finally {
      await context.close()
    }
  })
}

async function verifyMonitoringSelection(browsers) {
  await withOwnerFixture(async ({ origin, token, seedMonitoring }) => {
    seedMonitoring()
    for (const browser of browsers) {
      const page = await browser.newPage({ viewport: { width: 390, height: 844 }, hasTouch: true })
      const keys = ['kirzner-monitoring-panel', 'kirzner-monitoring-series', 'kirzner-monitoring-range']
      try {
        let age = 0
        await page.route('**/api/monitoring/summary', async route => {
          const response = await route.fetch()
          const data = await response.json()
          await route.fulfill({ response, json: { ...data, collected_at: new Date(Date.now() - age).toISOString() } })
        })
        const unlock = async () => {
          await page.getByLabel('Owner token', { exact: true }).fill(token)
          await page.getByRole('button', { name: 'Unlock session', exact: true }).tap()
          await page.getByRole('heading', { name: 'Activity', exact: true }).waitFor()
        }
        const series = page.locator('.mobile-series-fold')
        const panel = name => page.locator(`[data-monitoring-pane="${name}"] .mobile-monitoring-fold`)
        const range = page.getByRole('group', { name: 'Chart date range', exact: true })
        const rangeButton = (name, pressed) => range.getByRole('button', { name, exact: true, pressed })
        const storedSelection = () => page.evaluate(keys => keys.map(key => localStorage.getItem(key)), keys)
        await visit(page, '/monitoring', 'Monitoring', origin)
        await unlock()
        assert.equal(await page.getByText('Stale', { exact: true }).count(), 0)
        await rangeButton('7d').tap()
        await page.waitForURL(origin + '/monitoring?range=7d')
        assert.deepEqual(await storedSelection(), [null, null, '7d'])
        await series.locator('summary').tap()
        await series.getByRole('button', { name: 'Reset', exact: true }).waitFor()
        await series.locator('summary').tap()
        await rangeButton('14d').tap()
        await page.waitForURL(origin + '/monitoring')
        await rangeButton('14d', true).waitFor()
        assert.deepEqual(await storedSelection(), [null, null, null])

        await rangeButton('7d').tap()
        await rangeButton('7d', true).waitFor()
        await selectMobileFoldOption(panel('paths'), 'button', 'Attention & Replies')
        await panel('replies').waitFor()
        await selectMobileFoldOption(series, 'button', 'Tracked Posts')
        await page.waitForURL(url => url.searchParams.get('panel') === 'replies' &&
          url.searchParams.get('series') === 'tracked_posts' && url.searchParams.get('range') === '7d')
        const selectedUrl = page.url()
        await page.evaluate(([panelKey, seriesKey, rangeKey]) => {
          localStorage.setItem(panelKey, 'paths')
          localStorage.setItem(seriesKey, 'blog_views')
          localStorage.setItem(rangeKey, '14d')
        }, keys)

        age = 25 * 60 * 60 * 1000
        await page.reload()
        await unlock()
        await page.getByText('Stale', { exact: true }).waitFor()
        await page.getByText('kirzner monitoring collect', { exact: true }).waitFor()
        await panel('replies').waitFor()
        await rangeButton('7d', true).waitFor()
        await series.locator('summary').tap()
        assert.equal(await series.getByRole('button', { name: 'Tracked Posts', exact: true }).getAttribute('aria-pressed'), 'false')
        assert.deepEqual(await storedSelection(), ['replies', 'tracked_posts', '7d'])

        const tab = name => page.locator('.mobile-nav').getByRole('link', { name, exact: true })
        await series.locator('summary').tap()
        await tab('Queue').tap()
        await page.waitForURL(origin + '/')
        await tab('Monitoring').tap()
        await page.waitForURL(selectedUrl)
        await rangeButton('7d', true).waitFor()
        await series.locator('summary').tap()
        await series.getByRole('button', { name: 'Reset', exact: true }).tap()
        await page.waitForURL(origin + '/monitoring')
        await panel('paths').waitFor()
        await rangeButton('14d', true).waitFor()
        assert.deepEqual(await storedSelection(), [null, null, null])
        await series.locator('summary').tap()
        assert.equal(await series.getByRole('button', { name: 'Tracked Posts', exact: true }).getAttribute('aria-pressed'), 'true')

        await page.evaluate(key => localStorage.setItem(key, '7d'), keys[2])
        await visit(page, '/monitoring?range=14d', 'Monitoring', origin)
        await unlock()
        await rangeButton('14d', true).waitFor()
        assert.deepEqual(await storedSelection(), [null, null, null])
      } finally {
        await page.close()
      }
    }
  })
}

const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || '/usr/bin/chromium', args: ['--no-sandbox'] })
const context = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'] })
await context.tracing.start({ screenshots: true, snapshots: true, sources: true })
const page = await context.newPage()
page.setDefaultTimeout(12_000)
page.on('pageerror', error => browserErrors.push(error.message))
const recordConsoleError = message => { if (message.type() === 'error') browserErrors.push(message.text()) }
page.on('console', recordConsoleError)

try {
  await verifyInstallAssets()
  await verifySharedThemeAndSettings(page)
  const main = page.getByRole('main')
  const empty = main.locator('.empty')
  await visit(page, '/', 'Publishing queue')
  await empty.getByRole('heading', { name: 'No articles or drafts yet', exact: true }).waitFor()
  await empty.getByText(/Drafts, publishing packages, and items waiting for your approval will show up here\./).waitFor()
  await empty.getByRole('link', { name: 'Connect your agent', exact: true }).waitFor()
  const nav = page.getByRole('navigation', { name: 'Publishing', exact: true })
  assert.deepEqual(await nav.getByRole('link').allTextContents(), ['Campaigns', 'Queue', 'Radar', 'Monitoring', 'Credentials'])
  await nav.getByRole('link', { name: 'Campaigns', exact: true }).click()
  await page.waitForURL(base + '/campaigns')
  await main.getByRole('heading', { name: 'No campaigns imported yet', exact: true }).waitFor()
  await visit(page, '/articles', 'Article Radar')
  await empty.getByRole('heading', { name: 'No articles or drafts yet', exact: true }).waitFor()

  const business = await seedBusiness()
  const publishing = await seedPublishing(page)
  await verifyMobileInlineFold(page, { path: '/', heading: 'Exceptions', label: 'Filter', hidden: ['.list-heading .filters'], screenshot: 'after-queue-390.png', option: 'Pending Approval' })
  await verifyMobileInlineFold(page, { path: '/articles', heading: 'Article Radar', label: 'Filter', hidden: ['.radar-layout aside .filters'], screenshot: 'after-articles-390.png', option: 'Needs you' })
  await verifyMobileInlineFold(page, { path: '/experiments', heading: 'Experiments', label: 'Switch', hidden: ['.experiment-selector'], screenshot: 'after-experiments-390.png' })
  await verifyNavigation(page, 390, { article: publishing.article, experiment: business.result, handoff: business.handoff })
  await verifyNavigation(page, 728, { article: publishing.article, experiment: business.result, handoff: business.handoff })
  await verifyNavigation(page, 1280, { article: publishing.article, experiment: business.result, handoff: business.handoff })

  for (const [i, variant] of variants.entries()) {
    await page.setViewportSize({ width: variant.width, height: variant.height })
    await page.emulateMedia({ colorScheme: variant.theme })
    await verifyRadar(page, variant, publishing)
    await verifyQueue(page, variant, publishing, i)
    await verifyDirectory(page, variant)
    await verifyBusiness(page, variant, business, i)
  }

  for (const mobile of variants.filter(variant => variant.width === 390)) {
    const variant = { ...mobile, width: 360, height: 800 }
    await page.setViewportSize({ width: variant.width, height: variant.height })
    await page.emulateMedia({ colorScheme: variant.theme })
    await verifyRadar(page, variant, publishing)
    await verifyQueue(page, variant, publishing)
    await verifyDirectory(page, variant)
    await verifyBusiness(page, variant, business)
  }

  await page.goto(`${base}/publishing`)
  await page.waitForURL(`${base}/`)
  await main.getByRole('heading', { level: 1, name: 'Publishing queue', exact: true }).waitFor()
  await page.goto(`${base}/articles/new`)
  await page.waitForURL(`${base}/articles`)
  await main.getByRole('article', { name: 'Decision canvas', exact: true }).waitFor()
  await visit(page, '/articles/missing-synthetic-article', 'Article Radar')
  await main.getByRole('heading', { name: 'Article not found', exact: true }).waitFor()
  assert.equal(await main.getByRole('article', { name: 'Decision canvas', exact: true }).count(), 0)
  if (await page.evaluate(() => window.innerWidth <= 720)) {
    await main.locator('.subpage-back').click()
  } else {
    await page.locator('nav[aria-label="Breadcrumb"] a[href="/articles"]').click()
  }
  await page.waitForURL(`${base}/articles`)

  const attempt = publishing.byPlatform.juejin
  await command({
    type: 'reconcile_draft', attempt_id: attempt.attempt_id, evidence_kind: 'synthetic',
    note: 'Synthetic reconciliation after read-back.', readback_evidence: 'Synthetic evidence: existing editor contents were preserved.',
  })
  await visit(page, '/', 'Publishing queue')
  const summary = main.locator('dl[aria-label="Decision summary"]')
  await summary.locator('.kpi').filter({ hasText: 'Blocked' }).getByText('0', { exact: true }).waitFor()

  // Chromium logs the intentional HTTP 503 responses during this fault-injection pass.
  page.off('console', recordConsoleError)
  for (const endpoint of ['/api/publish/status', '/api/articles', '/api/workspace']) {
    const pattern = `**${endpoint}`
    await page.route(pattern, route => route.fulfill({ status: 503, json: { error: 'Synthetic unavailable service.' } }))
    await page.goto(`${base}/`)
    await main.getByRole('alert').filter({ hasText: /could not load/i }).waitFor()
    assert.deepEqual(await summary.locator('dd').allTextContents(), ['—', '—', '—', '—'])
    assert.equal(await main.getByRole('region', { name: 'Exceptions', exact: true }).count(), 0)
    await page.unroute(pattern)
  }
  const fixtures = { article: publishing.article, experiment: business.result, handoff: business.handoff }
  await page.setViewportSize({ width: 1280, height: 900 })
  await verifyDrillIns(page, fixtures)
  await verifySelectionAndFocus(browser, fixtures)
  const safari = await webkit.launch()
  try {
    await verifySelectionAndFocus(safari, fixtures)
    await verifyLongExperimentOption(safari)
    await verifyLoadingShell(browser)
    await verifyOwnerJourney(browser)
    await verifyMonitoringSelection([browser, safari])
    await verifyCampaignJourney(browser, safari)
  } finally {
    await safari.close()
  }
  await verifyCampaignPrefillMode(browser)
  assert.deepEqual(browserErrors, [])
  assert.equal(screenshots.length, 30)
  console.log('PASS: synthetic agent-first journey at 1280px, 390px, and 360px in light and dark.')
} finally {
  await context.tracing.stop({ path: `${artifacts}/browser-trace.zip` })
  await writeFile(`${artifacts}/founder-friction.json`, JSON.stringify({ synthetic: true, screenshots, browserErrors }, null, 2) + '\n')
  await browser.close()
}
