import assert from 'node:assert/strict'
import { mkdir, writeFile } from 'node:fs/promises'
import { chromium } from 'playwright-core'

const base = process.env.KIRZNER_TEST_URL || 'http://127.0.0.1:4317'
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || '/usr/bin/chromium', args: ['--no-sandbox'], headless: true })
const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, permissions: ['clipboard-read', 'clipboard-write'] })
await context.tracing.start({ screenshots: true, snapshots: true, sources: true })
await context.addInitScript(() => {
  if (location.protocol === 'about:') return
  const routeKey = 'kirzner-ci-route-changes'
  const lastKey = 'kirzner-ci-last-path'
  if (sessionStorage.getItem(routeKey) === null) sessionStorage.setItem(routeKey, '[]')
  if (sessionStorage.getItem(lastKey) === null) sessionStorage.setItem(lastKey, location.pathname)
  const track = () => {
    const previous = sessionStorage.getItem(lastKey) || location.pathname
    if (previous !== location.pathname) {
      const changes = JSON.parse(sessionStorage.getItem(routeKey) || '[]')
      changes.push({ from: previous, to: location.pathname })
      sessionStorage.setItem(routeKey, JSON.stringify(changes))
      sessionStorage.setItem(lastKey, location.pathname)
    }
  }
  for (const method of ['pushState', 'replaceState']) {
    const original = history[method].bind(history)
    history[method] = (...args) => {
      const result = original(...args)
      track()
      return result
    }
  }
  window.addEventListener('pageshow', track)
  track()
})

const page = await context.newPage()
page.setDefaultTimeout(10000)
const pageErrors = []
page.on('pageerror', error => pageErrors.push(error.message))

const metrics = {
  evidence_label: 'synthetic browser journey and fixture records; no human timing, external agent execution, prospect contact, customer events, or business outcome',
  source_derived_baseline: {
    required_start_fields: 8,
    manually_reconstructed_proposal_fields: 9,
    separate_top_level_views: 5,
    primary_top_level_navigation_changes: 6,
    full_original_journey_navigation_changes_including_regressions: 8,
    supported_file_handoff_path: { task_exports: 2, return_imports: 2, deliverable_uploads: 1, total_steps: 5, evidence: 'Source-derived supported file path; the old browser primary flow used manual return forms, not these file imports.' },
    prior_journey_supplemental_json_file_imports: 2,
    source: 'b7feceb1 baseline frontend/tests/journey.mjs; primary count stops after the first action, observation and next decision, before revision/conflict regressions',
  },
  measured_primary_journey: {
    manual_business_fields_entered: { count: 3, fields: ['Product', 'Current business objective', 'Resource constraints'] },
    manually_reconstructed_proposal_fields: 0,
    prefilled_proposal_fields_edited: [],
    clipboard_task_copies: 0,
    pasted_task_returns: 0,
    local_deliverable_file_uploads: 0,
    file_downloads: 0,
    file_imports: 0,
    primary_route_changes: [],
    primary_route_change_count: 0,
    manual_task_return_cycles: 0,
    reopen_proved_same_experiment: false,
    reopen_current_next_step: null,
    primary_result_counts: null,
  },
  supplemental_regressions: {
    malformed_return_kept_visible: false,
    mismatched_task_rejected: false,
    homepage_resume_clicks: 0,
    duplicate_return_unchanged: false,
    conflicting_return_preserved: false,
    accepted_partial_material_ready: false,
    accepted_failed_material_ready_after_later_pending_attempt: false,
    unknown_effect_blocks_action_and_preparation_until_reconciled: false,
    reconciliation_does_not_retry: false,
    later_observation_appended_to_same_action: false,
    historical_seconds_preserved: false,
    self_prepared_current_action_reaches_observation: false,
    experiment_switch_resets_unsaved_proposal_and_observation_drafts: false,
    colliding_local_action_and_observation_ids_checked: false,
    zero_opportunity_status_headings_checked: [],
    successful_zero_opportunity_without_reason_rejected: false,
    new_research_task_resets_unsent_paste_and_old_task_remains_accessible: false,
    brief_suggestion_review_apply_preserves_unknowns_and_source: false,
    upload_metadata_confined_and_human_note_visible: false,
    legacy_handoffs_file_import_and_download: false,
    supplemental_file_imports: 0,
    supplemental_task_brief_downloads: 0,
    clipboard_fallback_visible: false,
    mobile_overflow: null,
    supplemental_route_changes: [],
  },
  artipub_article_to_draft: { completed: false, mobile_overflow: null },
  artipub_publishing: { completed: false, mobile_overflow: { publishing: null, platforms: null } },
  visual_screenshots: [],
  visual_capture_errors: [],
  page_errors: pageErrors,
  completed: false,
}

let primaryRouteChanges = []
let primaryFrozen = false
const input = (name, value, scope = page) => scope.getByLabel(name, { exact: true }).fill(value)
function panel(name, scope = page) {
  return scope.getByRole('heading', { level: 2, name, exact: true }).first().locator('xpath=..')
}
async function waitForExperiment(id, action, scope) {
  await panel('Current proposal', scope).locator(':scope > dl.evidence-grid').getByText(action, { exact: true }).waitFor()
  assert.equal(await scope.getByLabel('Select experiment', { exact: true }).inputValue(), id)
  for (const name of ['Current proposal', 'Actual actions and observations']) {
    assert.equal(await scope.getByRole('heading', { level: 2, name, exact: true }).count(), 1, `Switching experiments must render exactly one ${name} panel`)
  }
}
async function submit(name, scope = page, expectedStatus = 200) {
  const targetPage = typeof scope.waitForResponse === 'function' ? scope : scope.page()
  const [result] = await Promise.all([
    targetPage.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST'),
    scope.getByRole('button', { name, exact: true }).click(),
  ])
  assert.equal(result.status(), expectedStatus, await result.text())
  return result
}
async function pasteReturn(task, originalText) {
  await input('Returned JSON', originalText, task)
  const response = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await task.getByRole('button', { name: 'Paste return', exact: true }).click()
  return response
}
async function workspace() {
  const response = await page.request.get(`${base}/api/workspace`)
  assert.equal(response.status(), 200)
  return response.json()
}
async function command(value, expectedStatus = 200) {
  const current = await workspace()
  const response = await page.request.post(`${base}/api/workspace`, { data: { expected_revision: current.revision, command: value } })
  const bodyText = await response.text()
  assert.equal(response.status(), expectedStatus, bodyText)
  return bodyText ? JSON.parse(bodyText) : null
}
async function navigate(label, pathname) {
  const nav = page.getByRole('navigation', { name: 'Business loop' })
  await nav.locator('a').filter({ hasText: label }).click()
  await page.waitForURL(url => new URL(url).pathname === pathname)
}
function routeChanges() {
  return page.evaluate(() => JSON.parse(sessionStorage.getItem('kirzner-ci-route-changes') || '[]'))
}
function localDateTime(seconds) {
  const date = new Date(seconds * 1000)
  const two = value => String(value).padStart(2, '0')
  const minute = `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}T${two(date.getHours())}:${two(date.getMinutes())}`
  const second = date.getSeconds()
  return second === 0 ? minute : `${minute}:${two(second)}`
}
function proposal(label) {
  return {
    audience: `SYNTHETIC regression fixture audience ${label}; not a validated segment.`,
    action: `SYNTHETIC bounded preparation plan ${label}.`,
    expected_deliverables: 'A local inert text note for regression verification only.',
    observation_window: 'No real-world observation window is started by this fixture.',
    success_criteria: 'No synthetic browser state is evidence of business success.',
    failure_criteria: 'No synthetic browser state is evidence of business failure.',
    inconclusive_criteria: 'There are no real-world observations in this fixture.',
    resource_limits: 'Zero spend; local test data only.',
    authorization_scope: 'Local test data only. No external contact, publication, purchase, deployment, or system change.',
  }
}
async function recordObservation(result, actionId, label) {
  await result.getByLabel('Observed action', { exact: true }).selectOption(actionId)
  await result.getByLabel('Observed business outcome', { exact: true }).selectOption('inconclusive')
  await input('Actual observations and evidence', `SYNTHETIC ${label}; no customer or external event is represented.`, result)
  await input('Comparison with original criteria', 'Synthetic form-state regression only; original proposal criteria remain attached.', result)
  await input('Proposed learning', 'No business learning is asserted by this synthetic record.', result)
  await submit('Record business observation', result)
}
async function captureStage(stage, widths, themes, bestEffort = false, capturePage = page) {
  await mkdir('test-results', { recursive: true })
  for (const width of widths) {
    for (const theme of themes) {
      await capturePage.setViewportSize({ width, height: width === 390 ? 844 : 900 })
      await capturePage.emulateMedia({ colorScheme: theme })
      await capturePage.waitForFunction(dark => document.documentElement.classList.contains('dark') === dark, theme === 'dark')
      for (const capture of ['viewport', 'fullpage']) {
        const filename = `${stage}-${width}-${theme}-${capture}.png`
        try {
          await capturePage.screenshot({ path: `test-results/${filename}`, fullPage: capture === 'fullpage', animations: 'disabled' })
          metrics.visual_screenshots.push(filename)
        } catch (error) {
          metrics.visual_capture_errors.push({ filename, message: error instanceof Error ? error.message : String(error) })
          if (!bestEffort) throw error
        }
      }
    }
  }
  await capturePage.setViewportSize({ width: 1280, height: 900 })
  await capturePage.emulateMedia({ colorScheme: 'light' })
}

try {
  await page.goto(`${base}/brief`)
  const starter = panel('Your first business brief')
  await starter.getByRole('heading', { level: 2, name: 'Your first business brief', exact: true }).waitFor()
  await captureStage('minimal-start', [1280], ['light'])
  const starterValues = {
    Product: 'Kirzner: a local-first workspace for business experiments',
    'Current business objective': 'Prepare a source-backed validation plan for whether founders using multiple external agent sessions need a simpler way to resume experiments.',
    'Resource constraints': 'Preparation only; zero spend; no prospect contact, publication, deployment, purchase, or private-log inspection. Other business details remain unknown.',
  }
  for (const [name, value] of Object.entries(starterValues)) await input(name, value, starter)
  await submit('Save business brief', starter)
  let current = await workspace()
  assert.deepEqual(Object.keys(current.brief).sort(), ['capabilities', 'channels', 'constraints', 'customer', 'materials', 'money_budget', 'objective', 'product', 'time_budget'].sort())
  for (const name of ['customer', 'capabilities', 'time_budget', 'money_budget', 'channels']) assert.equal(current.brief[name], '')
  assert.deepEqual(current.brief.materials, [])

  await navigate('Opportunities', '/opportunities')
  const researchForm = panel('Request opportunity research')
  await submit('Create research handoff', researchForm)
  let researchAttempt = (await workspace()).attempts.find(attempt => attempt.kind === 'research')
  assert.ok(researchAttempt)
  const researchTask = panel('Opportunity research task')
  await page.getByRole('heading', { name: 'Continue research here', exact: true }).waitFor()
  await researchTask.getByRole('button', { name: 'Copy task brief', exact: true }).click()
  await researchTask.getByText('Exact task brief copied. The selectable text below is the fallback.', { exact: true }).waitFor()
  const researchBrief = await researchTask.getByLabel('Task brief text', { exact: true }).inputValue()
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), researchBrief)
  assert.match(researchBrief, /unknown/i)
  metrics.measured_primary_journey.clipboard_task_copies += 1

  const source = {
    url: 'https://github.com/onsager-ai/kirzner/blob/ca631e382865d9e85dc192f4838dfd729f4f22c2/README.md',
    title: 'Kirzner product boundaries at the inspected revision',
    evidence: 'The pinned README describes Kirzner as a local-first business workspace that records experiments and founder decisions. This supports product context only; customer demand is unverified.',
  }
  const experimentDraft = {
    audience: 'Hypothesis: solo founders already using multiple external agent sessions; actual reachable participants are unknown.',
    action: 'Prepare a source-backed interview pack for founder review. The founder may later choose to conduct three conversations outside Kirzner; no conversations have occurred in this example.',
    expected_deliverables: 'A one-page source-backed context note, five neutral questions about the participant\'s last real experiment, a blank observation worksheet, and an explicit list of unknowns. Acceptance requires pinned source links, no invented user quotations or demand claims, and no private session data.',
    observation_window: 'Proposed seven-day window begins only after a separately confirmed real first conversation; until then the experiment is unstarted and inconclusive.',
    success_criteria: 'Proposed criterion for founder review: at least two participants independently describe a recent concrete coordination interruption and one voluntarily agrees to review a follow-up prototype. No such evidence exists yet.',
    failure_criteria: 'After the agreed conversations and window are actually completed, no participant can describe a relevant recent interruption and none requests follow-up. Failure cannot be inferred from an unstarted window.',
    inconclusive_criteria: 'Fewer than three completed conversations, incomplete observation window, unavailable evidence, or only leading or hypothetical answers.',
    resource_limits: 'Proposed cap for founder review: two hours of preparation and zero spend. Actual available time and participant access are unknown.',
    authorization_scope: 'Read the pinned public source and prepare local materials only. Do not contact prospects, publish, purchase, deploy, inspect private logs, or change external systems. Importing this draft grants no approval.',
  }
  const researchReturn = {
    status: 'succeeded',
    external_effects: 'none',
    summary: 'SYNTHETIC source-grounded planning fixture for browser verification. No external agent ran this task; no customer evidence or interview is represented.',
    deliverables: [],
    opportunities: [{
      title: 'SYNTHETIC hypothesis: founders may need a simpler way to resume experiments across agent sessions',
      customer_relevance: 'Proposed audience: solo founders who already use multiple external coding or research agents. Reachable participants, coordination pain, and current workarounds remain unknown.',
      why_now: 'The pinned Kirzner README gives product context for a source-backed interview pack. It does not establish timing, urgency, or demand.',
      counterevidence: 'Existing workspaces or founder notes may already be sufficient. Repository documentation does not demonstrate a business need or demand.',
      unknowns: 'Participant access, frequency and cost of coordination interruptions, existing alternatives, urgency, willingness to use or pay, and permission to inspect private logs remain unknown.',
      validation_action: 'Prepare and review a small interview pack. Any conversations or use of private session data require a separate founder action outside Kirzner.',
      sources: [source],
      experiment_draft: experimentDraft,
    }],
    execution_refs: [],
  }
  const researchReturnText = JSON.stringify(researchReturn)
  const researchImport = await pasteReturn(researchTask, researchReturnText)
  assert.equal(researchImport.status(), 200, await researchImport.text())
  metrics.measured_primary_journey.pasted_task_returns += 1
  current = await workspace()
  assert.equal(current.experiments.length, 0, 'Importing a draft must not create or approve an experiment')
  const importedOpportunity = current.opportunities[0]
  researchAttempt = current.attempts.find(attempt => attempt.id === researchAttempt.id)
  const importedResearchReceipt = researchAttempt.returns[0]
  assert.equal(importedResearchReceipt.original_text, researchReturnText)
  assert.match(importedResearchReceipt.input.return_id, /^return-[0-9a-f]{64}$/)
  assert.equal(importedResearchReceipt.input.attempt_id, researchAttempt.id)
  assert.equal('return_id' in researchReturn, false)
  assert.equal('attempt_id' in researchReturn, false)
  assert.deepEqual(importedOpportunity.evidence.experiment_draft, experimentDraft)

  const opportunityPanel = panel(importedOpportunity.evidence.title)
  await opportunityPanel.getByRole('heading', { level: 2, name: importedOpportunity.evidence.title, exact: true }).waitFor()
  await opportunityPanel.getByRole('heading', { name: 'Proposed experiment draft', exact: true }).waitFor()
  await opportunityPanel.getByRole('button', { name: 'Use experiment draft', exact: true }).scrollIntoViewIfNeeded()
  await captureStage('opportunity-draft', [1280], ['light'])
  await opportunityPanel.getByRole('button', { name: 'Use experiment draft', exact: true }).click()
  await page.waitForURL(url => new URL(url).pathname === '/experiments' && Boolean(new URL(url).searchParams.get('experiment')))
  const experimentId = new URL(page.url()).searchParams.get('experiment')
  let experimentWorkspace = panel('Experiment workspace')
  await experimentWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await experimentWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), experimentId)
  await experimentWorkspace.getByRole('heading', { name: 'Needs decision', exact: true }).waitFor()
  current = await workspace()
  let experiment = current.experiments.find(item => item.id === experimentId)
  assert.equal(experiment.proposals.length, 1)
  assert.equal(experiment.decisions.length, 0)
  assert.equal(experiment.opportunity_id, importedOpportunity.id)

  let proposalPanel = panel('Current proposal', experimentWorkspace)
  const v1 = experiment.proposals.find(proposal => proposal.version === 1)
  await proposalPanel.getByRole('button', { name: 'Revise proposal', exact: true }).click()
  const v2Action = `${v1.content.action} The browser journey adds a clearly labeled synthetic review note.`
  await input('Proposed action', v2Action, proposalPanel)
  metrics.measured_primary_journey.prefilled_proposal_fields_edited.push('Proposed action (version 1 to version 2)')
  await submit('Save new version', proposalPanel)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const v2 = experiment.proposals.find(proposal => proposal.version === 2)
  assert.ok(v2)
  assert.equal(experiment.decisions.length, 0, 'The edited version must still require a separate founder decision')
  assert.equal(current.attempts.length, 1, 'Editing a proposal must not create a handoff')
  await experimentWorkspace.getByRole('heading', { name: 'Needs decision', exact: true }).waitFor()

  proposalPanel = panel('Current proposal', experimentWorkspace)
  await proposalPanel.getByLabel('Decision', { exact: true }).selectOption('approve')
  await input('Proposal decision reason', 'SYNTHETIC browser fixture: approve preparation for v2 only.', proposalPanel)
  await submit('Record proposal decision', proposalPanel)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const v2Approval = experiment.decisions.find(decision => decision.version === 2 && decision.approved)
  assert.ok(v2Approval)
  await proposalPanel.getByRole('button', { name: 'Create preparation handoff', exact: true }).waitFor()
  await proposalPanel.getByRole('heading', { name: 'Founder decision · version 2', exact: true }).scrollIntoViewIfNeeded()
  await captureStage('proposal-approval', [1280], ['light'])
  await submit('Create preparation handoff', proposalPanel)
  current = await workspace()
  const preparationAttempt = current.attempts.find(attempt => attempt.experiment_id === experimentId && attempt.proposal_version === 2)
  assert.ok(preparationAttempt)
  assert.equal(preparationAttempt.kind, 'preparation')

  const preparationTask = panel('Experiment preparation task')
  await preparationTask.getByRole('button', { name: 'Copy task brief', exact: true }).click()
  await preparationTask.getByText('Exact task brief copied. The selectable text below is the fallback.', { exact: true }).waitFor()
  const preparationBrief = await preparationTask.getByLabel('Task brief text', { exact: true }).inputValue()
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), preparationBrief)
  metrics.measured_primary_journey.clipboard_task_copies += 1

  const materialText = '# SYNTHETIC inert text deliverable\n\nPinned Kirzner product context for preview only. This local fixture is not customer feedback or external-agent output.\n'
  const uploadResponse = page.waitForResponse(r => new URL(r.url()).pathname === '/api/files' && r.request().method() === 'POST')
  await preparationTask.getByLabel('Upload a deliverable file', { exact: true }).setInputFiles({ name: 'synthetic-source-note.md', mimeType: 'text/markdown', buffer: Buffer.from(materialText) })
  const uploadResult = await uploadResponse
  assert.equal(uploadResult.status(), 200)
  const deliverable = await uploadResult.json()
  assert.ok(deliverable.reference)
  assert.match(deliverable.note, /^SHA-256 [a-f0-9]{64}; [0-9]+ bytes$/)
  const humanMaterialNote = 'SYNTHETIC founder note: this local excerpt is technical context only, not customer evidence.'
  const humanNoteDeliverable = { ...deliverable, title: 'Founder note for the pinned source excerpt', note: humanMaterialNote }
  metrics.measured_primary_journey.local_deliverable_file_uploads += 1
  const materialDownload = await page.request.get(new URL(deliverable.reference, base).toString())
  assert.equal(materialDownload.status(), 200)
  assert.match(materialDownload.headers()['content-disposition'] || '', /attachment/i)
  assert.equal(await materialDownload.text(), materialText)

  const partialReturn = {
    status: 'partial',
    external_effects: 'none',
    summary: 'SYNTHETIC partial execution report for a local material-review test; no external write occurred.',
    deliverables: [deliverable, humanNoteDeliverable],
    opportunities: [],
    execution_refs: [],
  }
  const partialReturnText = JSON.stringify(partialReturn)
  await input('Returned JSON', '{"status":', preparationTask)
  await preparationTask.getByRole('button', { name: 'Paste return', exact: true }).click()
  await preparationTask.getByRole('alert').filter({ hasText: 'Invalid JSON' }).waitFor()
  assert.equal(await preparationTask.getByLabel('Returned JSON', { exact: true }).inputValue(), '{"status":')
  metrics.supplemental_regressions.malformed_return_kept_visible = true

  const mismatchedText = JSON.stringify({ ...partialReturn, attempt_id: 'attempt-from-another-task' })
  const mismatchResponse = await pasteReturn(preparationTask, mismatchedText)
  assert.ok(mismatchResponse.status() >= 400)
  assert.match(await mismatchResponse.text(), /(task|attempt)/i)
  await page.getByRole('alert').filter({ hasText: /(task|attempt)/i }).first().waitFor()
  assert.equal(await preparationTask.getByLabel('Returned JSON', { exact: true }).inputValue(), mismatchedText)
  metrics.supplemental_regressions.mismatched_task_rejected = true

  const partialResponse = await pasteReturn(preparationTask, partialReturnText)
  assert.equal(partialResponse.status(), 200, await partialResponse.text())
  metrics.measured_primary_journey.pasted_task_returns += 1
  current = await workspace()
  let storedPreparation = current.attempts.find(attempt => attempt.id === preparationAttempt.id)
  let partialReceipt = storedPreparation.returns[0]
  const partialReturnId = partialReceipt.input.return_id
  assert.equal(storedPreparation.returns.length, 1)
  assert.equal(partialReceipt.input.status, 'partial')
  assert.equal(partialReceipt.input.external_effects, 'none')
  assert.equal(partialReceipt.input.attempt_id, preparationAttempt.id)
  assert.match(partialReturnId, /^return-[0-9a-f]{64}$/)
  assert.equal(partialReceipt.original_text, partialReturnText)
  assert.equal('attempt_id' in partialReturn, false)
  assert.equal('return_id' in partialReturn, false)

  const duplicateResponse = await pasteReturn(preparationTask, partialReturnText)
  assert.equal(duplicateResponse.status(), 200)
  current = await workspace()
  storedPreparation = current.attempts.find(attempt => attempt.id === preparationAttempt.id)
  assert.equal(storedPreparation.returns.length, 1)
  assert.equal(storedPreparation.returns[0].original_text, partialReturnText)
  metrics.supplemental_regressions.duplicate_return_unchanged = true

  const conflictText = JSON.stringify({ ...partialReturn, return_id: partialReturnId, summary: 'SYNTHETIC changed content under the original return identity.' })
  const conflictResponse = await pasteReturn(preparationTask, conflictText)
  assert.equal(conflictResponse.status(), 409, await conflictResponse.text())
  await preparationTask.getByRole('heading', { name: 'Conflicting return needs review', exact: true }).waitFor()
  current = await workspace()
  storedPreparation = current.attempts.find(attempt => attempt.id === preparationAttempt.id)
  assert.equal(storedPreparation.returns.length, 1)
  assert.equal(storedPreparation.returns[0].original_text, partialReturnText)
  assert.equal(current.return_conflicts.filter(conflict => conflict.attempt_id === preparationAttempt.id).length, 1)
  metrics.supplemental_regressions.conflicting_return_preserved = true

  const partialArticle = preparationTask.locator('article.receipt').filter({ hasText: partialReturn.summary })
  const generatedMaterialCard = partialArticle.locator('.deliverable').filter({ hasText: deliverable.title }).first()
  const materialDetails = generatedMaterialCard.locator('details.technical')
  assert.equal(await materialDetails.evaluate(details => details.open), false, 'Generated upload metadata must start collapsed')
  assert.equal(await generatedMaterialCard.getByText(deliverable.note, { exact: true }).isVisible(), false, 'Generated checksum must stay out of the ordinary material summary')
  const humanNoteCard = partialArticle.locator('.deliverable').filter({ hasText: humanMaterialNote })
  const visibleHumanNote = humanNoteCard.locator('small').getByText(humanMaterialNote, { exact: true })
  await visibleHumanNote.waitFor()
  assert.equal(await visibleHumanNote.isVisible(), true, 'Founder-authored notes remain visible in the ordinary material summary')
  await materialDetails.getByText('Advanced material details', { exact: true }).click()
  const advancedMaterialText = await materialDetails.innerText()
  assert.ok(advancedMaterialText.includes('Reference:'))
  assert.ok(advancedMaterialText.includes(deliverable.reference))
  assert.ok(advancedMaterialText.includes('Media type:'))
  assert.ok(advancedMaterialText.includes(deliverable.media_type))
  assert.ok(advancedMaterialText.includes('Upload metadata:'))
  assert.ok(advancedMaterialText.includes(deliverable.note), 'Advanced metadata must preserve the generated checksum note exactly')
  await generatedMaterialCard.getByRole('button', { name: 'Preview material', exact: true }).click()
  await partialArticle.getByRole('heading', { name: 'Original acceptance criteria · proposal v2', exact: true }).waitFor()
  assert.equal(await partialArticle.locator('.preview-panel pre').innerText(), materialText)
  await partialArticle.scrollIntoViewIfNeeded()
  await captureStage('material-review', [1280], ['light'])
  metrics.supplemental_regressions.upload_metadata_confined_and_human_note_visible = true
  await partialArticle.getByLabel('Deliverable review', { exact: true }).selectOption('accept')
  await input('Review note', 'SYNTHETIC fixture: accept this inert text as preparation material only.', partialArticle)
  await submit('Record deliverable review', partialArticle)
  current = await workspace()
  storedPreparation = current.attempts.find(attempt => attempt.id === preparationAttempt.id)
  assert.equal(storedPreparation.reviews.find(review => review.return_id === partialReturnId)?.accepted, true)
  assert.equal(storedPreparation.returns[0].input.status, 'partial', 'Acceptance must not rewrite the partial execution report')

  experimentWorkspace = panel('Experiment workspace')
  await experimentWorkspace.getByRole('heading', { name: 'Record actual action', exact: true }).waitFor()
  let result = panel('Actual actions and observations', experimentWorkspace)
  const actionForm = result.locator('details').filter({ hasText: 'Record an actual action · proposal v2' })
  await input('Actual action reference', 'SYNTHETIC browser record only; no outreach, delivery, or external write occurred.', actionForm)
  await input('What actually happened', 'This fixture records the software path and represents no real-world action.', actionForm)
  await actionForm.getByLabel('Material source', { exact: true }).selectOption('accepted')
  await submit('Record actual action', actionForm)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const primaryAction = experiment.actions.find(action => action.version === 2 && !action.historical)
  assert.ok(primaryAction)
  assert.equal(primaryAction.self_prepared, false)
  assert.equal(current.attempts.find(attempt => attempt.id === preparationAttempt.id).returns[0].input.status, 'partial')
  metrics.supplemental_regressions.accepted_partial_material_ready = true

  result = panel('Actual actions and observations', experimentWorkspace)
  await recordObservation(result, primaryAction.id, 'primary inconclusive observation')
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const primaryObservation = experiment.observations.find(observation => observation.action_id === primaryAction.id)
  assert.ok(primaryObservation)
  assert.equal(primaryObservation.outcome, 'inconclusive')
  const firstObservation = result.locator('article.receipt').filter({ hasText: 'Observation for proposal v2' }).filter({ hasText: 'SYNTHETIC primary inconclusive observation' })
  await firstObservation.getByLabel('Next step', { exact: true }).selectOption('continue')
  await input('Next decision reason', 'SYNTHETIC browser fixture: keep the proposed preparation plan available for founder review.', firstObservation)
  await submit('Record next decision', firstObservation)
  const adoptionResponse = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await firstObservation.getByRole('button', { name: 'Adopt learning', exact: true }).click()
  assert.equal((await adoptionResponse).status(), 200)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  assert.equal(experiment.next_steps.find(step => step.observation_id === primaryObservation.id)?.choice, 'continue')
  assert.equal(current.adopted_learning.filter(item => item.experiment_id === experimentId && item.observation_id === primaryObservation.id).length, 1)

  await page.goto(`${base}/experiments?experiment=${encodeURIComponent(experimentId)}`)
  await page.reload()
  experimentWorkspace = panel('Experiment workspace')
  await experimentWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await experimentWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), experimentId)
  await experimentWorkspace.getByRole('heading', { name: 'Recorded next decision', exact: true }).waitFor()
  await panel('Current proposal', experimentWorkspace).getByText('Approved for this version', { exact: true }).waitFor()
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  assert.equal(experiment.actions.filter(action => action.version === 2).length, 1)
  assert.equal(experiment.observations.filter(observation => observation.action_id === primaryAction.id).length, 1)
  assert.equal(experiment.next_steps.filter(step => step.observation_id === primaryObservation.id).length, 1)
  assert.equal(current.adopted_learning.filter(item => item.experiment_id === experimentId).length, 1)

  primaryRouteChanges = await routeChanges()
  assert.deepEqual(primaryRouteChanges, [
    { from: '/brief', to: '/opportunities' },
    { from: '/opportunities', to: '/experiments' },
  ])
  metrics.measured_primary_journey.primary_route_changes = primaryRouteChanges
  metrics.measured_primary_journey.primary_route_change_count = primaryRouteChanges.length
  metrics.measured_primary_journey.manual_task_return_cycles = 2
  metrics.measured_primary_journey.reopen_proved_same_experiment = true
  metrics.measured_primary_journey.reopen_current_next_step = 'Recorded next decision'
  metrics.measured_primary_journey.primary_result_counts = {
    actions: experiment.actions.length,
    observations: experiment.observations.length,
    next_decisions: experiment.next_steps.length,
    adopted_learning: current.adopted_learning.filter(item => item.experiment_id === experimentId).length,
    linked_research_and_preparation_attempts: current.attempts.filter(attempt => attempt.id === researchAttempt.id || attempt.id === preparationAttempt.id).length,
  }
  primaryFrozen = true
  await captureStage('primary-reopen', [1280, 390], ['light', 'dark'])

  await navigate('Business brief', '/brief')
  const resumeExperiment = page.getByRole('link', { name: 'Resume current experiment', exact: true })
  await resumeExperiment.waitFor()
  assert.equal(await resumeExperiment.getAttribute('href'), `/experiments?experiment=${encodeURIComponent(experimentId)}`)
  await resumeExperiment.click()
  await page.waitForURL(url => new URL(url).pathname === '/experiments' && new URL(url).searchParams.get('experiment') === experimentId)
  experimentWorkspace = panel('Experiment workspace')
  await experimentWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await experimentWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), experimentId)
  await experimentWorkspace.getByRole('heading', { name: 'Recorded next decision', exact: true }).waitFor()
  metrics.supplemental_regressions.homepage_resume_clicks = 1

  // Separate regression fixtures start only after the primary friction counts are frozen.
  result = panel('Actual actions and observations', experimentWorkspace)
  await recordObservation(result, primaryAction.id, 'second appended observation on the same action')
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const appendedObservation = experiment.observations.find(observation => observation.id !== primaryObservation.id && observation.action_id === primaryAction.id)
  assert.ok(appendedObservation)
  assert.equal(appendedObservation.version, 2)
  assert.equal(experiment.actions.filter(action => action.id === primaryAction.id).length, 1)
  assert.equal(experiment.observations.filter(observation => observation.action_id === primaryAction.id).length, 2)
  metrics.supplemental_regressions.later_observation_appended_to_same_action = true

  const secondExperiment = {
    id: null,
    attempt: null,
    report: {
      status: 'failed',
      external_effects: 'none',
      summary: 'SYNTHETIC failed execution report carrying an available local text file; no external action occurred.',
      deliverables: [deliverable],
      opportunities: [],
      execution_refs: [],
    },
  }
  await command({ type: 'create_experiment', opportunity_id: null, proposal: proposal('accepted-material-pending-attempt') })
  current = await workspace()
  secondExperiment.id = current.experiments.at(-1).id
  await command({ type: 'decide_proposal', experiment_id: secondExperiment.id, version: 1, approved: true, reason: 'SYNTHETIC regression fixture approval for local state testing.' })
  await command({ type: 'prepare_handoff', experiment_id: secondExperiment.id, version: 1, context: 'SYNTHETIC fixture: no external executor is called.' })
  current = await workspace()
  secondExperiment.attempt = current.attempts.find(attempt => attempt.experiment_id === secondExperiment.id && attempt.proposal_version === 1)
  const failedText = JSON.stringify(secondExperiment.report)
  await command({ type: 'import_task_return', attempt_id: secondExperiment.attempt.id, payload: secondExperiment.report, original_text: failedText })
  current = await workspace()
  const failedReturn = current.attempts.find(attempt => attempt.id === secondExperiment.attempt.id).returns[0]
  await command({ type: 'review_return', attempt_id: secondExperiment.attempt.id, return_id: failedReturn.input.return_id, accepted: true, note: 'SYNTHETIC local material acceptance fixture despite a failed report.' })
  await command({ type: 'prepare_handoff', experiment_id: secondExperiment.id, version: 1, context: 'SYNTHETIC second pending task to verify accepted material remains available.' })
  current = await workspace()
  const secondPendingAttempt = current.attempts.filter(attempt => attempt.experiment_id === secondExperiment.id && attempt.proposal_version === 1).at(-1)
  assert.ok(secondPendingAttempt)
  assert.equal(secondPendingAttempt.returns.length, 0)
  assert.equal(current.attempts.find(attempt => attempt.id === secondExperiment.attempt.id).returns[0].input.status, 'failed')
  assert.equal(current.attempts.find(attempt => attempt.id === secondExperiment.attempt.id).reviews[0].accepted, true)

  await page.goto(`${base}/experiments?experiment=${encodeURIComponent(secondExperiment.id)}`)
  await page.reload()
  let secondWorkspace = panel('Experiment workspace')
  await secondWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await secondWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), secondExperiment.id)
  await panel('Current proposal', secondWorkspace).getByRole('heading', { name: 'Current proposal', exact: true }).waitFor()
  await secondWorkspace.getByRole('heading', { name: 'Record actual action', exact: true }).waitFor()
  result = panel('Actual actions and observations', secondWorkspace)
  await result.getByText('Previously accepted materials for this proposal version remain available; a later preparation task is still pending or has no accepted return.', { exact: true }).waitFor()
  const secondActionForm = result.locator('details').filter({ hasText: 'Record an actual action · proposal v1' })
  assert.equal(await secondActionForm.getByRole('button', { name: 'Record actual action', exact: true }).count(), 1)
  metrics.supplemental_regressions.accepted_failed_material_ready_after_later_pending_attempt = true

  // The legacy task card still exports briefs and imports the same JSON return from a file.
  const secondTaskCard = panel('Experiment preparation task')
  const downloadPath = await secondTaskCard.getByRole('link', { name: 'Download task brief', exact: true }).getAttribute('href')
  const downloadedBrief = await page.request.get(new URL(downloadPath, base).toString())
  assert.equal(downloadedBrief.status(), 200)
  assert.equal(await downloadedBrief.text(), secondPendingAttempt.brief_markdown)
  metrics.supplemental_regressions.supplemental_task_brief_downloads += 1
  await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined }))
  await secondTaskCard.getByRole('button', { name: 'Copy task brief', exact: true }).click()
  await secondTaskCard.getByText('Copy did not work. Select the task brief text below and copy it.', { exact: true }).waitFor()
  assert.equal(await secondTaskCard.getByLabel('Task brief text', { exact: true }).inputValue(), secondPendingAttempt.brief_markdown)
  metrics.supplemental_regressions.clipboard_fallback_visible = true

  const secondActionReference = 'SYNTHETIC second experiment action for local state regression.'
  await input('Actual action reference', secondActionReference, secondActionForm)
  await input('What actually happened', 'This synthetic record tests form isolation and reports no external event.', secondActionForm)
  await secondActionForm.getByLabel('Material source', { exact: true }).selectOption('accepted')
  await submit('Record actual action', secondActionForm)
  current = await workspace()
  let second = current.experiments.find(item => item.id === secondExperiment.id)
  const secondAction = second.actions.find(action => action.version === 1)
  assert.ok(secondAction)
  result = panel('Actual actions and observations', secondWorkspace)
  await recordObservation(result, secondAction.id, 'second experiment first observation')
  result = panel('Actual actions and observations', secondWorkspace)
  await recordObservation(result, secondAction.id, 'second experiment second observation for collision test')
  current = await workspace()
  second = current.experiments.find(item => item.id === secondExperiment.id)
  const secondObservation = second.observations.find(observation => observation.evidence.includes('second experiment second observation for collision test'))
  assert.ok(secondObservation)
  const secondRecordsBeforeSwitch = { actions: second.actions, observations: second.observations, next_steps: second.next_steps, proposals: second.proposals, decisions: second.decisions }

  await page.goto(`${base}/experiments?experiment=${encodeURIComponent(experimentId)}`)
  await page.reload()
  experimentWorkspace = panel('Experiment workspace')
  await experimentWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await experimentWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), experimentId)
  await waitForExperiment(experimentId, v2Action, experimentWorkspace)
  result = panel('Actual actions and observations', experimentWorkspace)
  const appendedArticle = result.locator('article.receipt').filter({ hasText: 'SYNTHETIC second appended observation on the same action' })
  await appendedArticle.waitFor()
  await input('Next decision reason', 'UNSAVED e1 next-step text must not appear in experiment e2.', appendedArticle)
  await result.getByLabel('Observed action', { exact: true }).selectOption(primaryAction.id)
  await result.getByLabel('Observed business outcome', { exact: true }).selectOption('success')
  for (const name of ['Actual observations and evidence', 'Comparison with original criteria', 'Proposed learning']) {
    await input(name, `UNSAVED e1 ${name} must not appear in experiment e2.`, result)
  }
  proposalPanel = panel('Current proposal', experimentWorkspace)
  await proposalPanel.getByRole('button', { name: 'Revise proposal', exact: true }).click()
  const unsavedProposal = 'UNSAVED e1 proposal text must not appear in experiment e2.'
  await input('Proposed action', unsavedProposal, proposalPanel)

  await experimentWorkspace.getByLabel('Select experiment', { exact: true }).selectOption(secondExperiment.id)
  await waitForExperiment(secondExperiment.id, second.proposals.at(-1).content.action, experimentWorkspace)
  const secondProposalPanel = panel('Current proposal', experimentWorkspace)
  assert.equal(await secondProposalPanel.getByRole('button', { name: 'Save new version', exact: true }).count(), 0)
  assert.equal(await page.getByText(unsavedProposal, { exact: true }).count(), 0)
  const secondObservationArticle = panel('Actual actions and observations', experimentWorkspace).locator('article.receipt').filter({ hasText: 'SYNTHETIC second experiment second observation for collision test' })
  await secondObservationArticle.waitFor()
  assert.equal(await secondObservationArticle.getByLabel('Next decision reason', { exact: true }).inputValue(), '')
  const secondResult = panel('Actual actions and observations', experimentWorkspace)
  for (const name of ['Observed action', 'Observed business outcome', 'Actual observations and evidence', 'Comparison with original criteria', 'Proposed learning']) {
    assert.equal(await secondResult.getByLabel(name, { exact: true }).inputValue(), '', `Switching experiments must reset the ${name} draft`)
  }
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  second = current.experiments.find(item => item.id === secondExperiment.id)
  assert.equal(experiment.actions[0].id, second.actions[0].id, 'Fixture should use the same experiment-local action identifier')
  assert.deepEqual(experiment.observations.map(item => item.id), second.observations.map(item => item.id), 'Fixture should use the same experiment-local observation identifiers')
  assert.deepEqual({ actions: second.actions, observations: second.observations, next_steps: second.next_steps, proposals: second.proposals, decisions: second.decisions }, secondRecordsBeforeSwitch, 'Switching experiments must not change the second experiment records')
  metrics.supplemental_regressions.colliding_local_action_and_observation_ids_checked = true

  await experimentWorkspace.getByLabel('Select experiment', { exact: true }).selectOption(experimentId)
  await waitForExperiment(experimentId, v2Action, experimentWorkspace)
  await appendedArticle.waitFor()
  assert.equal(await appendedArticle.getByLabel('Next decision reason', { exact: true }).inputValue(), '')
  result = panel('Actual actions and observations', experimentWorkspace)
  for (const name of ['Observed action', 'Observed business outcome', 'Actual observations and evidence', 'Comparison with original criteria', 'Proposed learning']) {
    assert.equal(await result.getByLabel(name, { exact: true }).inputValue(), '', `Returning to the original experiment must reset the ${name} draft`)
  }
  proposalPanel = panel('Current proposal', experimentWorkspace)
  await proposalPanel.getByRole('button', { name: 'Revise proposal', exact: true }).click()
  assert.equal(await proposalPanel.getByLabel('Proposed action', { exact: true }).inputValue(), v2Action)
  assert.notEqual(await proposalPanel.getByLabel('Proposed action', { exact: true }).inputValue(), unsavedProposal)
  metrics.supplemental_regressions.experiment_switch_resets_unsaved_proposal_and_observation_drafts = true
  const v3Action = `${v2Action} A later synthetic regression version checks fresh approval and historical boundaries.`
  await input('Proposed action', v3Action, proposalPanel)
  await page.waitForTimeout(1100)
  await submit('Save new version', proposalPanel)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const v3 = experiment.proposals.find(item => item.version === 3)
  assert.ok(v3)
  assert.equal(v3.content.action, v3Action)
  second = current.experiments.find(item => item.id === secondExperiment.id)
  assert.deepEqual({ actions: second.actions, observations: second.observations, next_steps: second.next_steps, proposals: second.proposals, decisions: second.decisions }, secondRecordsBeforeSwitch, 'Revising the original experiment after switching must not change the second experiment records')
  assert.ok(v3.created_at > v2Approval.recorded_at + 1)
  assert.equal(experiment.decisions.some(decision => decision.version === 3), false)
  assert.equal(current.attempts.find(attempt => attempt.id === preparationAttempt.id).proposal_version, 2)
  await experimentWorkspace.getByRole('heading', { name: 'Needs decision', exact: true }).waitFor()
  proposalPanel = panel('Current proposal', experimentWorkspace)
  assert.equal(await proposalPanel.getByRole('button', { name: 'Create preparation handoff', exact: true }).count(), 0)

  result = panel('Actual actions and observations', experimentWorkspace)
  await result.getByText('Record a completed action for an older version', { exact: true }).click()
  const historicalCompletedAt = v3.created_at - 1
  assert.ok(historicalCompletedAt > v2Approval.recorded_at)
  const completedInput = result.getByLabel('Completion date and time', { exact: true })
  assert.equal(await completedInput.getAttribute('step'), '1')
  await completedInput.fill(localDateTime(historicalCompletedAt))
  await input('Historical action reference', 'SYNTHETIC founder-attested completed v2 record; no real outreach occurred.', result)
  await input('What happened then', 'A synthetic local preparation record; no participant or customer event is represented.', result)
  await result.getByLabel('Material source', { exact: true }).selectOption('accepted')
  await submit('Record historical action', result)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  const historicalAction = experiment.actions.find(action => action.version === 2 && action.historical)
  assert.ok(historicalAction)
  assert.equal(historicalAction.completed_at, historicalCompletedAt)
  assert.equal(experiment.decisions.some(decision => decision.version === 3), false)
  assert.equal(current.attempts.filter(attempt => attempt.experiment_id === experimentId).length, 1, 'A historical record must not create a task')
  metrics.supplemental_regressions.historical_seconds_preserved = true

  proposalPanel = panel('Current proposal', experimentWorkspace)
  await proposalPanel.getByLabel('Decision', { exact: true }).selectOption('approve')
  await input('Proposal decision reason', 'SYNTHETIC browser fixture: approve v3 for self-preparation only.', proposalPanel)
  await submit('Record proposal decision', proposalPanel)
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  assert.equal(experiment.decisions.find(decision => decision.version === 3)?.approved, true)
  assert.equal(current.attempts.some(attempt => attempt.experiment_id === experimentId && attempt.proposal_version === 3), false)
  result = panel('Actual actions and observations', experimentWorkspace)
  const selfPreparedActionForm = result.locator('details').filter({ hasText: 'Record an actual action · proposal v3' })
  await input('Actual action reference', 'SYNTHETIC self-prepared action fixture; no external event occurred.', selfPreparedActionForm)
  await input('What actually happened', 'A synthetic local preparation record was entered without an agent handoff.', selfPreparedActionForm)
  await selfPreparedActionForm.getByLabel('Material source', { exact: true }).selectOption('self')
  await submit('Record actual action', selfPreparedActionForm)
  await experimentWorkspace.getByRole('heading', { name: 'Observe against original criteria', exact: true }).waitFor()
  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  assert.ok(experiment.actions.some(action => action.version === 3 && action.self_prepared && !action.historical))
  assert.equal(current.attempts.some(attempt => attempt.experiment_id === experimentId && attempt.proposal_version === 3), false)
  metrics.supplemental_regressions.self_prepared_current_action_reaches_observation = true

  const unknownExperiment = { id: null, attempt: null }
  await command({ type: 'create_experiment', opportunity_id: null, proposal: proposal('unknown-effects-blocker') })
  current = await workspace()
  unknownExperiment.id = current.experiments.at(-1).id
  await command({ type: 'decide_proposal', experiment_id: unknownExperiment.id, version: 1, approved: true, reason: 'SYNTHETIC blocker fixture only.' })
  await command({ type: 'prepare_handoff', experiment_id: unknownExperiment.id, version: 1, context: 'SYNTHETIC unknown-effects barrier fixture.' })
  current = await workspace()
  unknownExperiment.attempt = current.attempts.find(attempt => attempt.experiment_id === unknownExperiment.id)
  const unknownReturn = { status: 'partial', external_effects: 'unknown', summary: 'SYNTHETIC unknown-effects blocker fixture; effect requires reconciliation.', deliverables: [], opportunities: [], execution_refs: [] }
  const unknownText = JSON.stringify(unknownReturn)
  await command({ type: 'import_task_return', attempt_id: unknownExperiment.attempt.id, payload: unknownReturn, original_text: unknownText })
  current = await workspace()
  const attemptsBeforeReconciliation = current.attempts.length
  await page.goto(`${base}/experiments?experiment=${encodeURIComponent(unknownExperiment.id)}`)
  await page.reload()
  let unknownWorkspace = panel('Experiment workspace')
  await unknownWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await unknownWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), unknownExperiment.id)
  const unknownProposalPanel = panel('Current proposal', unknownWorkspace)
  await unknownProposalPanel.getByRole('heading', { name: 'Current proposal', exact: true }).waitFor()
  await unknownWorkspace.getByRole('heading', { name: 'Reconcile effects', exact: true }).waitFor()
  assert.equal(await unknownProposalPanel.getByRole('button', { name: 'Create preparation handoff', exact: true }).count(), 0)
  assert.equal(await panel('Actual actions and observations', unknownWorkspace).getByRole('button', { name: 'Record actual action', exact: true }).count(), 0)
  await page.goto(`${base}/handoffs?attempt=${encodeURIComponent(unknownExperiment.attempt.id)}`)
  const unknownTask = panel('Experiment preparation task')
  const unknownArticle = unknownTask.locator('article.receipt').filter({ hasText: unknownReturn.summary })
  const reconciliationDetails = unknownArticle.locator('details').filter({ hasText: 'Reconcile unknown external effects' })
  if (!(await reconciliationDetails.evaluate(details => details.open))) {
    await reconciliationDetails.getByText('Reconcile unknown external effects', { exact: true }).click()
  }
  await unknownArticle.getByLabel('Verified external effects', { exact: true }).selectOption('none')
  await input('Reconciliation evidence', 'SYNTHETIC fixture confirms no external write occurred.', unknownArticle)
  await submit('Record reconciliation', unknownArticle)
  current = await workspace()
  assert.equal(current.attempts.length, attemptsBeforeReconciliation, 'Reconciliation must not schedule or retry an attempt')
  assert.equal(current.attempts.find(attempt => attempt.id === unknownExperiment.attempt.id).reconciliations.length, 1)
  await page.goto(`${base}/experiments?experiment=${encodeURIComponent(unknownExperiment.id)}`)
  await page.reload()
  unknownWorkspace = panel('Experiment workspace')
  await unknownWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await unknownWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), unknownExperiment.id)
  const reconciledProposalPanel = panel('Current proposal', unknownWorkspace)
  await reconciledProposalPanel.getByRole('heading', { name: 'Current proposal', exact: true }).waitFor()
  await reconciledProposalPanel.getByRole('button', { name: 'Create preparation handoff', exact: true }).waitFor()
  assert.equal(await unknownWorkspace.getByRole('heading', { name: 'Reconcile effects', exact: true }).count(), 0)
  assert.equal(await reconciledProposalPanel.getByRole('button', { name: 'Create preparation handoff', exact: true }).count(), 1)
  metrics.supplemental_regressions.unknown_effect_blocks_action_and_preparation_until_reconciled = true
  metrics.supplemental_regressions.reconciliation_does_not_retry = true

  await navigate('Opportunities', '/opportunities')
  const emptyResearchCases = [
    ['unknown', null, 'Research outcome unknown'],
    ['partial', null, 'Research return incomplete'],
    ['failed', null, 'Research failed'],
    ['succeeded', 'SYNTHETIC explicit no-actionable reason for status-label regression only.', 'No actionable opportunity'],
  ]
  for (const [status, reason, expectedHeading] of emptyResearchCases) {
    await submit('Create research handoff', panel('Request opportunity research'))
    current = await workspace()
    const attempt = current.attempts.filter(item => item.kind === 'research').at(-1)
    const task = panel('Opportunity research task')
    const payload = {
      status,
      external_effects: 'none',
      summary: `SYNTHETIC ${status} zero-opportunity label fixture; no external research or customer event occurred.`,
      deliverables: [],
      opportunities: [],
      ...(reason ? { no_opportunity_reason: reason } : {}),
      execution_refs: [],
    }
    const text = JSON.stringify(payload)
    const imported = await pasteReturn(task, text)
    assert.equal(imported.status(), 200, await imported.text())
    await page.getByText(expectedHeading, { exact: true }).waitFor()
    metrics.supplemental_regressions.zero_opportunity_status_headings_checked.push({ status, expected_heading: expectedHeading })
  }
  await page.getByText('Research outcome unknown', { exact: true }).waitFor()
  await page.getByText('Research return incomplete', { exact: true }).waitFor()
  assert.equal(await page.getByText('No actionable opportunity', { exact: true }).count(), 1)

  await submit('Create research handoff', panel('Request opportunity research'))
  current = await workspace()
  const invalidResearchAttempt = current.attempts.filter(attempt => attempt.kind === 'research').at(-1)
  const beforeInvalidReturn = current
  const invalidSuccessfulReturn = {
    status: 'succeeded',
    external_effects: 'none',
    summary: 'SYNTHETIC invalid zero-opportunity fixture; the required reason is intentionally absent.',
    deliverables: [],
    opportunities: [],
    execution_refs: [],
  }
  const invalidSuccessfulReturnText = JSON.stringify(invalidSuccessfulReturn)
  const invalidSuccessfulTask = panel('Opportunity research task')
  const invalidSuccessfulResponse = await pasteReturn(invalidSuccessfulTask, invalidSuccessfulReturnText)
  assert.equal(invalidSuccessfulResponse.status(), 422, await invalidSuccessfulResponse.text())
  await page.getByRole('alert').filter({ hasText: /reason for no actionable opportunity/i }).first().waitFor()
  assert.equal(await invalidSuccessfulTask.getByLabel('Returned JSON', { exact: true }).inputValue(), invalidSuccessfulReturnText)
  const afterInvalidReturn = await workspace()
  assert.equal(afterInvalidReturn.revision, beforeInvalidReturn.revision)
  assert.deepEqual(afterInvalidReturn, beforeInvalidReturn, 'A rejected successful zero-opportunity return must leave workspace records unchanged')
  assert.equal(afterInvalidReturn.attempts.find(attempt => attempt.id === invalidResearchAttempt.id).returns.length, 0)
  metrics.supplemental_regressions.successful_zero_opportunity_without_reason_rejected = true

  await submit('Create research handoff', panel('Request opportunity research'))
  current = await workspace()
  const suggestionAttempt = current.attempts.filter(attempt => attempt.kind === 'research').at(-1)
  const briefBeforeSuggestion = current.brief
  const historyBeforeSuggestion = current.brief_history
  const briefSuggestion = {
    product: briefBeforeSuggestion.product,
    customer: '',
    capabilities: '',
    objective: 'SYNTHETIC suggested objective for founder review; no customer need or outcome is asserted.',
    time_budget: '',
    money_budget: '',
    channels: '',
    constraints: briefBeforeSuggestion.constraints,
    materials: [],
  }
  const suggestionReturn = {
    status: 'unknown',
    external_effects: 'none',
    summary: 'SYNTHETIC unknown zero-opportunity return carrying an unadopted brief suggestion.',
    deliverables: [],
    opportunities: [],
    execution_refs: [],
    brief_suggestion: briefSuggestion,
  }
  const suggestionReturnText = JSON.stringify(suggestionReturn)
  const suggestionTask = panel('Opportunity research task')
  const suggestionImport = await pasteReturn(suggestionTask, suggestionReturnText)
  assert.equal(suggestionImport.status(), 200, await suggestionImport.text())
  const afterSuggestionImport = await workspace()
  assert.deepEqual(afterSuggestionImport.brief, briefBeforeSuggestion, 'Import must not apply a suggested brief')
  assert.deepEqual(afterSuggestionImport.brief_history, historyBeforeSuggestion, 'Import must not add brief history')
  const suggestionReceipt = afterSuggestionImport.attempts.find(attempt => attempt.id === suggestionAttempt.id).returns[0]
  assert.equal(suggestionReceipt.original_text, suggestionReturnText)
  assert.deepEqual(suggestionReceipt.original, suggestionReturn)
  const suggestionArticle = suggestionTask.locator('article.receipt').filter({ hasText: suggestionReturn.summary })
  const suggestionHeading = suggestionArticle.getByRole('heading', { level: 3, name: 'Suggested business brief · not applied', exact: true })
  await suggestionHeading.waitFor()
  const suggestionPanel = suggestionHeading.locator('xpath=..')
  assert.equal(await suggestionPanel.getByLabel('Current business objective', { exact: true }).inputValue(), briefSuggestion.objective)
  const founderReviewedObjective = 'SYNTHETIC founder-reviewed objective based on a suggestion; no market or customer claim is asserted.'
  await input('Current business objective', founderReviewedObjective, suggestionPanel)
  await submit('Save business brief', suggestionPanel)
  current = await workspace()
  assert.equal(current.brief.product, briefBeforeSuggestion.product)
  assert.equal(current.brief.constraints, briefBeforeSuggestion.constraints)
  assert.equal(current.brief.objective, founderReviewedObjective)
  for (const field of ['customer', 'capabilities', 'time_budget', 'money_budget', 'channels']) assert.equal(current.brief[field], '')
  assert.deepEqual(current.brief.materials, [])
  assert.equal(current.brief_history.length, historyBeforeSuggestion.length + 1)
  assert.deepEqual(current.brief_history.at(-1), current.brief)
  assert.equal(current.attempts.find(attempt => attempt.id === suggestionAttempt.id).returns[0].original_text, suggestionReturnText)
  metrics.supplemental_regressions.brief_suggestion_review_apply_preserves_unknowns_and_source = true

  current = await workspace()
  const oldResearchAttempt = current.attempts.filter(attempt => attempt.kind === 'research').at(-1)
  const oldResearchReturnCount = oldResearchAttempt.returns.length
  const oldResearchTask = panel('Opportunity research task')
  const oldResearchBrief = await oldResearchTask.getByLabel('Task brief text', { exact: true }).inputValue()
  await input('Returned JSON', '{invalid task A JSON', oldResearchTask)
  await oldResearchTask.getByRole('button', { name: 'Paste return', exact: true }).click()
  await oldResearchTask.getByRole('alert').filter({ hasText: 'Invalid JSON' }).waitFor()
  await submit('Create research handoff', panel('Request opportunity research'))
  current = await workspace()
  const newResearchAttempt = current.attempts.filter(attempt => attempt.kind === 'research').at(-1)
  assert.notEqual(newResearchAttempt.id, oldResearchAttempt.id)
  assert.equal(current.attempts.find(attempt => attempt.id === oldResearchAttempt.id).returns.length, oldResearchReturnCount, 'Unsent task A text must not import a return')
  assert.equal(newResearchAttempt.returns.length, 0)
  const newResearchTask = panel('Opportunity research task')
  assert.equal(await newResearchTask.getByLabel('Returned JSON', { exact: true }).inputValue(), '')
  assert.equal(await newResearchTask.getByRole('alert').count(), 0)
  metrics.supplemental_regressions.new_research_task_resets_unsent_paste_and_old_task_remains_accessible = true

  const allHandoffs = page.getByRole('link', { name: 'All handoffs and older tasks', exact: true })
  await allHandoffs.click()
  await page.waitForURL(url => new URL(url).pathname === '/handoffs')
  await page.goto(`${base}/handoffs?attempt=${encodeURIComponent(oldResearchAttempt.id)}`)
  await page.getByText('Selected handoff is shown first so you can resume its return or review.', { exact: true }).waitFor()
  const selectedOldResearchTask = panel('Opportunity research task')
  assert.equal(await selectedOldResearchTask.getByLabel('Task brief text', { exact: true }).inputValue(), oldResearchBrief)
  assert.equal(await selectedOldResearchTask.getByRole('link', { name: 'Download task brief', exact: true }).getAttribute('href'), `/api/handoffs/${oldResearchAttempt.id}`)
  current = await workspace()
  const latestPreparation = current.attempts.filter(attempt => attempt.kind === 'preparation').at(-1)
  assert.ok(latestPreparation)
  const handoffsPreparationTask = panel('Experiment preparation task')
  const handoffsDownloadPath = await handoffsPreparationTask.getByRole('link', { name: 'Download task brief', exact: true }).getAttribute('href')
  assert.equal(handoffsDownloadPath, `/api/handoffs/${latestPreparation.id}`)
  const handoffsDownload = await page.request.get(new URL(handoffsDownloadPath, base).toString())
  assert.equal(handoffsDownload.status(), 200)
  assert.equal(await handoffsDownload.text(), latestPreparation.brief_markdown)
  metrics.supplemental_regressions.supplemental_task_brief_downloads += 1
  const failedLegacyPayload = { ...secondExperiment.report, attempt_id: secondExperiment.attempt.id, return_id: failedReturn.input.return_id }
  const legacyImport = page.waitForResponse(r => new URL(r.url()).pathname === '/api/workspace' && r.request().method() === 'POST')
  await page.getByLabel('Import return file', { exact: true }).setInputFiles({ name: 'legacy-failed-return.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(failedLegacyPayload)) })
  assert.equal((await legacyImport).status(), 200)
  metrics.supplemental_regressions.supplemental_file_imports += 1
  current = await workspace()
  assert.equal(current.attempts.find(attempt => attempt.id === secondExperiment.attempt.id).returns.length, 1)
  const routeRegressionEvents = await routeChanges()
  metrics.supplemental_regressions.legacy_handoffs_file_import_and_download = true

  await page.goto(`${base}/experiments?experiment=${encodeURIComponent(experimentId)}`)
  await page.reload()
  const finalWorkspace = panel('Experiment workspace')
  await finalWorkspace.getByLabel('Select experiment', { exact: true }).waitFor()
  assert.equal(await finalWorkspace.getByLabel('Select experiment', { exact: true }).inputValue(), experimentId)
  await panel('Current proposal', finalWorkspace).getByRole('heading', { name: 'Current proposal', exact: true }).waitFor()
  await panel('Actual actions and observations', finalWorkspace).getByRole('heading', { name: 'Actual actions and observations', exact: true }).waitFor()
  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'light' })
  metrics.supplemental_regressions.mobile_overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)
  assert.equal(metrics.supplemental_regressions.mobile_overflow, false, 'The phone-width layout must not overflow')
  await page.setViewportSize({ width: 1280, height: 900 })

  current = await workspace()
  experiment = current.experiments.find(item => item.id === experimentId)
  metrics.supplemental_regressions.supplemental_route_changes = routeRegressionEvents.slice(primaryRouteChanges.length)
  await verifyArticleToDraft()
  metrics.page_errors = pageErrors
  assert.deepEqual(pageErrors, [])
  metrics.completed = true
  console.log('PASS: synthetic primary founder flow and separately measured return, version, historical, multiple-experiment, status-label, reconciliation, file-compatibility, and responsive regressions, plus the synthetic ArtiPub article-to-draft journey.')
} finally {
  metrics.page_errors = pageErrors
  try {
    const changes = await routeChanges()
    metrics.supplemental_regressions.supplemental_route_changes = primaryFrozen ? changes.slice(primaryRouteChanges.length) : changes
    if (!primaryFrozen) metrics.measured_primary_journey.primary_route_changes = changes
  } catch { /* retain events captured before a navigation failure */ }
  metrics.measured_primary_journey.primary_route_change_count = metrics.measured_primary_journey.primary_route_changes.length
  metrics.measured_primary_journey.manual_proposal_edit_count = metrics.measured_primary_journey.prefilled_proposal_fields_edited.length
  metrics.measured_primary_journey.measured_transfer_steps = metrics.measured_primary_journey.clipboard_task_copies + metrics.measured_primary_journey.pasted_task_returns + metrics.measured_primary_journey.local_deliverable_file_uploads
  try { await captureStage('regression-final', [1280, 390], ['light', 'dark'], true) } catch { /* retain report and trace when best-effort capture cannot run */ }
  try { await context.tracing.stop({ path: 'test-results/browser-trace.zip' }) } catch { /* best-effort trace artifact */ }
  await writeFile('test-results/founder-friction.json', `${JSON.stringify(metrics, null, 2)}\n`)
  await browser.close()
}

async function verifyArticleToDraft() {
  const studio = await context.newPage()
  studio.setDefaultTimeout(10000)
  studio.on('pageerror', error => pageErrors.push(error.message))
  const publishingNav = studio.getByRole('navigation', { name: 'Publishing', exact: true })
  const businessNav = studio.getByRole('navigation', { name: 'Business loop', exact: true })
  const title = 'SYNTHETIC Draft Packaging Walkthrough'
  const revisedTitle = `${title} (edited)`
  const markdown = '# Synthetic preview heading\n\nA **bold** sentence with *emphasis* and `inline code`.\n\n- One test item\n\n> Draft evidence stays local.\n\n```js\nconst sample = 1\n```\n\n---\n\n[Reference](https://example.com/)\n\n<strong>Literal HTML</strong>\n'
  const editedMarkdown = `${markdown}\nThe saved edit is in the bundle.\n`
  const evidence = metrics.artipub_article_to_draft

  try {
    await studio.emulateMedia({ colorScheme: 'light' })
    await studio.goto(base)
    await studio.getByRole('heading', { name: 'Article Library', exact: true }).waitFor()
    assert.equal(await studio.title(), 'Kirzner · ArtiPub Publishing Studio')
    await studio.getByText('Draft-first publishing', { exact: true }).waitFor()
    await studio.getByRole('link', { name: 'Create your first article', exact: true }).waitFor()
    assert.equal(await publishingNav.getByRole('link').count(), 4)
    assert.equal(await businessNav.getByRole('link').count(), 5)
    await studio.getByRole('button', { name: 'Collapse sidebar' }).click()
    await publishingNav.getByRole('link', { name: 'Articles', exact: true }).waitFor()
    assert.equal(await studio.getByText('Draft-first publishing', { exact: true }).isVisible(), false)
    await studio.getByRole('button', { name: 'Expand sidebar' }).click()
    await captureStage('artipub-library', [1280, 390], ['light', 'dark'], false, studio)

    await publishingNav.getByRole('link', { name: 'New Article', exact: true }).click()
    await studio.waitForURL('**/articles/new')
    await input('Title', title, studio)
    await input('Summary', 'Synthetic browser fixture for local draft packaging.', studio)
    await input('Category', 'Engineering', studio)
    await input('Tags', 'synthetic, draft', studio)
    await input('Markdown body', markdown, studio)
    await studio.getByRole('button', { name: 'Split', exact: true }).click()
    const preview = studio.getByRole('region', { name: 'Markdown preview', exact: true })
    await preview.getByRole('heading', { name: 'Synthetic preview heading', exact: true }).waitFor()
    assert.equal(await preview.locator('pre code').textContent(), 'const sample = 1')
    assert.equal(await preview.getByRole('link', { name: 'Reference', exact: true }).getAttribute('href'), 'https://example.com/')
    assert.equal(await preview.locator('strong').count(), 1)
    await preview.getByText('<strong>Literal HTML</strong>', { exact: true }).waitFor()
    await studio.getByRole('button', { name: 'Preview', exact: true }).click()
    assert.equal(await studio.getByLabel('Markdown body', { exact: true }).count(), 0)

    const created = studio.waitForResponse(response =>
      new URL(response.url()).pathname === '/api/articles' && response.request().method() === 'POST')
    await studio.getByRole('button', { name: 'Save Article', exact: true }).click()
    const createResponse = await created
    assert.equal(createResponse.status(), 201, await createResponse.text())
    const { id } = await createResponse.json()
    await studio.waitForURL(`**/articles/${id}`)
    await studio.getByRole('status').filter({ hasText: 'Article saved.' }).waitFor()

    await studio.getByRole('link', { name: 'Back to articles', exact: true }).click()
    await studio.waitForURL('**/articles')
    await input('Search articles', 'engineering', studio)
    const savedArticle = studio.getByRole('region', { name: title, exact: true })
    await savedArticle.getByRole('heading', { name: title, exact: true }).waitFor()
    await savedArticle.getByRole('link', { name: 'Edit', exact: true }).click()
    assert.equal(await studio.getByLabel('Title', { exact: true }).inputValue(), title)
    await input('Title', revisedTitle, studio)
    await input('Markdown body', editedMarkdown, studio)
    await studio.getByRole('checkbox', { name: 'Zhihu', exact: true }).check()
    await studio.getByRole('checkbox', { name: 'V2EX', exact: true }).check()
    await studio.getByText('Manual only — never automated', { exact: true }).waitFor()
    const packaged = studio.waitForResponse(response =>
      new URL(response.url()).pathname === `/api/articles/${id}/package` && response.request().method() === 'POST')
    await studio.getByRole('button', { name: 'Package Selected Platforms', exact: true }).click()
    const packageResponse = await packaged
    assert.equal(packageResponse.status(), 200, await packageResponse.text())
    const { packages, workspace_revision } = await packageResponse.json()
    assert.deepEqual(packages.map(item => [item.platform, item.supervised_draft]), [['v2ex', false], ['zhihu', true]])
    await studio.getByText(`Local · rev ${workspace_revision}`, { exact: true }).waitFor()
    const results = studio.getByRole('region', { name: 'Packaged results', exact: true })
    for (const [platform, name, mode] of [['zhihu', 'Zhihu', 'supervised_draft'], ['v2ex', 'V2EX', 'manual_only']]) {
      const result = results.getByRole('article', { name, exact: true })
      const metadata = packages.find(item => item.platform === platform)
      await result.getByText(metadata.attempt_id, { exact: true }).waitFor()
      await result.getByText(metadata.package_digest, { exact: true }).waitFor()
      assert.equal(await result.locator(`[data-mode="${mode}"]`).count(), 1)
    }

    const zhihu = results.getByRole('article', { name: 'Zhihu', exact: true })
    await zhihu.getByRole('button', { name: 'Inspect Bundle', exact: true }).click()
    const bundle = zhihu.getByRole('region', { name: 'Bundle preview', exact: true })
    await bundle.getByText('The saved edit is in the bundle.', { exact: true }).waitFor()
    await bundle.getByRole('button', { name: 'Copy Markdown', exact: true }).click()
    await bundle.getByRole('status').filter({ hasText: 'Markdown copied.' }).waitFor()
    assert.ok((await studio.evaluate(() => navigator.clipboard.readText())).includes('The saved edit is in the bundle.'))
    await bundle.getByRole('button', { name: 'Checklist', exact: true }).click()
    await bundle.getByRole('region', { name: 'Publishing checklist', exact: true }).waitFor()

    await studio.setViewportSize({ width: 390, height: 844 })
    await studio.getByRole('button', { name: 'Split', exact: true }).click()
    await studio.getByRole('button', { name: 'Toggle navigation', exact: true }).click()
    await businessNav.waitFor()
    const editorOverflow = await studio.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)
    assert.equal(editorOverflow, false, 'The editor, bundle inspector, and open mobile drawer must fit at 390px')
    await studio.getByRole('button', { name: 'Toggle navigation', exact: true }).click()
    await captureStage('artipub-editor', [1280, 390], ['light', 'dark'], false, studio)

    await studio.getByRole('link', { name: 'Back to articles', exact: true }).click()
    const updatedArticle = studio.getByRole('region', { name: revisedTitle, exact: true })
    await updatedArticle.getByText('Zhihu · Packaged', { exact: true }).waitFor()
    await updatedArticle.getByText('V2EX · Packaged', { exact: true }).waitFor()
    await studio.setViewportSize({ width: 390, height: 844 })
    const libraryOverflow = await studio.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)
    evidence.mobile_overflow = editorOverflow || libraryOverflow
    assert.equal(evidence.mobile_overflow, false, 'The populated library must fit at 390px')

    await studio.getByRole('button', { name: 'Switch to dark mode', exact: true }).click()
    await studio.reload()
    await studio.getByRole('button', { name: 'Switch to light mode', exact: true }).waitFor()
    assert.equal(await studio.evaluate(() => document.documentElement.classList.contains('dark')), true)
    evidence.completed = true

    await studio.evaluate(() => localStorage.removeItem('kirzner-theme'))
    await studio.emulateMedia({ colorScheme: 'light' })
    await studio.setViewportSize({ width: 1280, height: 900 })
    await studio.reload()
    await verifyPublishing(studio, publishingNav, revisedTitle, packages)
  } finally {
    await studio.evaluate(() => localStorage.removeItem('kirzner-theme')).catch(() => {})
    await studio.close()
  }
}

async function verifyPublishing(studio, publishingNav, title, packages) {
  const evidence = metrics.artipub_publishing
  await publishingNav.getByRole('link', { name: 'Publishing', exact: true }).click()
  await studio.waitForURL('**/publishing')
  await studio.getByRole('heading', { name: 'Publishing Dashboard', exact: true }).waitFor()

  const zhihuPackage = packages.find(item => item.platform === 'zhihu')
  const v2exPackage = packages.find(item => item.platform === 'v2ex')
  const zhihu = studio.getByRole('article', { name: `${title} · Zhihu · ${zhihuPackage.attempt_id}`, exact: true })
  const v2ex = studio.getByRole('article', { name: `${title} · V2EX · ${v2exPackage.attempt_id}`, exact: true })
  await zhihu.getByText('Draft-first', { exact: true }).waitFor()
  await v2ex.getByText('Manual only', { exact: true }).waitFor()
  await input('Search packages', zhihuPackage.attempt_id, studio)
  await v2ex.waitFor({ state: 'detached' })
  await zhihu.waitFor()
  await input('Search packages', '', studio)
  const platformFilter = studio.getByLabel('Platform', { exact: true })
  await platformFilter.selectOption('v2ex')
  await zhihu.waitFor({ state: 'detached' })
  await v2ex.getByRole('button', { name: 'Inspect & Actions', exact: true }).click()
  assert.equal(await v2ex.getByText('Prepare in editor', { exact: true }).count(), 0)
  assert.equal(await v2ex.getByText('Verify saved draft', { exact: true }).count(), 0)
  assert.equal(await v2ex.getByRole('region', { name: 'Supervised draft lifecycle' }).count(), 0)
  await v2ex.getByRole('button', { name: 'Record confirmed public URL', exact: true }).waitFor()
  await platformFilter.selectOption('')

  await zhihu.getByRole('button', { name: 'Inspect & Actions', exact: true }).click()
  const bundle = zhihu.getByRole('region', { name: 'Bundle preview', exact: true })
  await bundle.getByRole('button', { name: 'Copy Markdown', exact: true }).click()
  await bundle.getByRole('status').filter({ hasText: 'Markdown copied.' }).waitFor()
  await bundle.getByText('checklist.md', { exact: true }).click()
  await bundle.getByRole('region', { name: 'Publishing checklist', exact: true }).waitFor()
  await bundle.getByText('supervised-draft.json', { exact: true }).click()

  const draft = zhihu.getByRole('region', { name: 'Supervised draft lifecycle', exact: true })
  await draft.getByText('Record unknown or conflict', { exact: true }).click()
  const unknown = draft.locator('details[open]')
  await unknown.getByLabel('Reason', { exact: true }).selectOption('populated_conflict')
  await unknown.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  await input('Unknown outcome note', 'Synthetic editor conflict fixture.', unknown)
  await submit('Record unknown outcome', unknown)
  await zhihu.locator('[data-state="unknown"]').waitFor()
  assert.equal(await draft.getByText('Prepare in editor', { exact: true }).count(), 0)
  assert.equal(await zhihu.getByRole('button', { name: 'Record confirmed public URL', exact: true }).count(), 0)
  await draft.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  await input('Reconciliation note', 'Synthetic conflict reconciled.', draft)
  await input('Read-back evidence', 'Synthetic read-back confirmed an empty editor.', draft)
  await submit('Reconcile unknown', draft)
  await zhihu.locator('[data-state="reconciled"]').waitFor()

  await draft.locator('summary').filter({ hasText: /^Prepare in editor$/ }).click()
  const prepare = draft.locator('details[open]')
  await prepare.getByLabel('Overwrite check', { exact: true }).selectOption('empty')
  await prepare.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  await input('Preparation note', 'Synthetic editor preparation, with zero external actions.', prepare)
  await submit('Prepare in editor', prepare)
  await zhihu.locator('[data-state="prepared_in_editor"]').waitFor()

  await draft.locator('summary').filter({ hasText: /^Verify saved draft$/ }).click()
  const verify = draft.locator('details[open]').filter({ has: studio.getByLabel('Saved draft ID', { exact: true }) })
  assert.equal(await verify.getByLabel('Read-back digest', { exact: true }).inputValue(), zhihuPackage.package_digest)
  await input('Saved draft ID', 'synthetic-zhihu-draft', verify)
  await input('Saved draft URL', 'https://example.com/synthetic-zhihu-draft', verify)
  await input('Verification note', 'Synthetic draft read-back, with zero external actions.', verify)
  await verify.getByLabel('Evidence kind', { exact: true }).selectOption('synthetic')
  await studio.setViewportSize({ width: 390, height: 844 })
  evidence.mobile_overflow.publishing = await studio.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)
  assert.equal(evidence.mobile_overflow.publishing, false, 'The expanded Publishing Dashboard must fit at 390px')
  await submit('Verify saved draft', verify)
  await zhihu.locator('[data-state="verified_draft"]').waitFor()
  await zhihu.getByText('synthetic-zhihu-draft', { exact: true }).waitFor()
  assert.equal(await zhihu.getByRole('link', { name: /^Draft URL/ }).getAttribute('href'), 'https://example.com/synthetic-zhihu-draft')

  const record = zhihu.getByRole('region', { name: 'Operator publication record', exact: true })
  const publicUrl = 'https://example.com/synthetic-zhihu-post'
  await input('Public HTTPS URL', publicUrl, record)
  const recording = studio.waitForResponse(response =>
    new URL(response.url()).pathname === '/api/publish/record' && response.request().method() === 'POST')
  await record.getByRole('button', { name: 'Record confirmed public URL', exact: true }).click()
  const response = await recording
  assert.equal(response.status(), 200, await response.text())
  const recorded = await response.json()
  assert.equal(recorded.action.publish_attempt_id, zhihuPackage.attempt_id)
  await zhihu.locator('[data-state="confirmed_public"]').waitFor()
  assert.equal(await zhihu.getByRole('link', { name: /^Public URL/ }).getAttribute('href'), publicUrl)
  const states = studio.getByRole('group', { name: 'Lifecycle state', exact: true })
  await states.getByRole('button', { name: 'Confirmed public', exact: true }).click()
  await v2ex.waitFor({ state: 'detached' })
  await states.getByRole('button', { name: 'All', exact: true }).click()
  await v2ex.waitFor()
  assert.equal(await studio.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false,
    'The published URL must wrap at 390px')
  await captureStage('artipub-publishing', [1280, 390], ['light', 'dark'], false, studio)

  await studio.getByRole('link', { name: 'View Platforms', exact: true }).click()
  await studio.waitForURL('**/platforms')
  await studio.getByRole('heading', { name: 'Platforms Overview', exact: true }).waitFor()
  const supervised = studio.getByRole('region', { name: 'Supervised Draft-First CN Platforms (8)', exact: true })
  const manual = studio.getByRole('region', { name: 'Manual-Only Targets (2)', exact: true })
  const catalog = [
    ['Zhihu', supervised], ['WeChat Official Account', supervised], ['Juejin', supervised], ['CSDN', supervised],
    ['SegmentFault', supervised], ['CNBlogs', supervised], ['Jianshu', supervised], ['OSCHINA', supervised],
    ['V2EX', manual], ['Generic Markdown', manual],
  ]
  for (const [name, group] of catalog) {
    const platform = group.getByRole('region', { name, exact: true })
    await platform.getByRole('heading', { name, exact: true }).waitFor()
    assert.equal(await platform.getByRole('link', { name: 'Open Editor', exact: true }).count(), group === supervised ? 1 : 0)
    assert.equal(await platform.getByRole('link', { name: 'Write & Package', exact: true }).getAttribute('href'), '/articles/new')
    for (const [state, count] of [
      ['packaged', name === 'V2EX' ? 1 : 0], ['verified_draft', 0], ['confirmed_public', name === 'Zhihu' ? 1 : 0],
    ]) {
      assert.equal(await platform.locator(`[data-state="${state}"] dd`).textContent(), String(count))
    }
  }
  await manual.getByText('Manual-only by policy — never automated, even as a draft.', { exact: true }).waitFor()
  await studio.setViewportSize({ width: 390, height: 844 })
  evidence.mobile_overflow.platforms = await studio.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)
  assert.equal(evidence.mobile_overflow.platforms, false, 'The Platforms Overview must fit at 390px')
  await captureStage('artipub-platforms', [1280, 390], ['light', 'dark'], false, studio)
  evidence.completed = true
}
