import assert from 'node:assert/strict'
import { mkdir, readFile, stat, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { createHash } from 'node:crypto'
const [verdictPath, bundleDir, outputDir, exitCodeText] = process.argv.slice(2)
assert.ok(verdictPath && bundleDir && outputDir, 'usage: validate-duhem-evidence.mjs verdict.json exported-bundle output-dir [exit-code]')
const expected = ['mobile-360-light', 'mobile-360-dark', 'mobile-390-light', 'mobile-390-dark']
const verdict = JSON.parse(await readFile(verdictPath, 'utf8'))
assert.equal(Number(exitCodeText ?? 0), 0, 'Duhem failed')
assert.equal(verdict.schema_version, '2'); assert.equal(verdict.verdict, 'pass')
assert.match(verdict.run_id ?? '', /^[0-9A-HJKMNP-TV-Z]{26}$/)
assert.equal(verdict.totals?.total, 4); assert.equal(verdict.totals?.passed, 4)
assert.equal(verdict.totals?.failed, 0); assert.equal(verdict.totals?.inconclusive, 0)
for (const k of ['authored', 'selected', 'executed']) assert.equal(verdict.claim_scope?.checks?.[k], 4)
const events = (await readFile(path.join(bundleDir, 'events.jsonl'), 'utf8')).trimEnd().split('\n').map(line => JSON.parse(line))
const finished = new Set(), screenshots = new Map()
let previousSeq = -1
let active, starts = new Set()
for (const e of events) {
  assert.equal(typeof e.kind, 'string'); assert.equal(typeof e.ts, 'string')
  assert.ok(Number.isInteger(e.seq) && e.seq > previousSeq, 'invalid/non-monotonic Duhem event seq'); previousSeq = e.seq
  assert.match(e.ts, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/, 'invalid v0.9.7 event timestamp')
  if (e.kind === 'step_started') {
    assert.ok(expected.includes(e.check_id) && !finished.has(e.check_id))
    assert.ok(active === undefined || active === e.check_id, 'interleaved checks')
    active = e.check_id; assert.ok(Number.isInteger(e.step_index)); starts.add(e.step_index)
  } else if (e.kind === 'step_observation') {
    // v0.9.7 observations omit check_id and belong positionally to the active step_started
    // (onsager-ai/duhem v0.9.7 event.rs#L426-L431, dashboard reader.rs#L892-L910).
    assert.ok(active && starts.has(e.step_index), 'observation without enclosing step_started')
    if (['capture/step-screenshot', 'capture/screenshot'].includes(e.output_name)) {
      assert.match(e.blob_sha256 ?? '', /^[a-f0-9]{64}$/); screenshots.set(active, e.blob_sha256)
    }
  } else if (e.kind === 'check_finished') {
    assert.equal(e.check_id, active); assert.ok(!finished.has(active)); assert.equal(e.verdict, 'pass')
    finished.add(active); active = undefined; starts = new Set()
  } else assert.ok(['native_run_finished','process_observed','run_started','run_heartbeat','claim_scope_declared','env_up_started','env_up_finished','env_ready','env_down_started','env_down_finished','setup_started','setup_step_started','setup_step_observation','setup_step_finished','setup_finished','step_finished','assertion_evaluated','criterion_finished','run_finished','run_aborted'].includes(e.kind), `unknown Duhem v0.9.7 event kind ${e.kind}`)
}
assert.equal(active, undefined); assert.deepEqual([...finished].sort(), [...expected].sort())
const screenshotDir = path.join(outputDir, 'screenshots')
await mkdir(screenshotDir, { recursive: true })
for (const id of expected) {
  const hash = screenshots.get(id); assert.match(hash ?? '', /^[a-f0-9]{64}$/)
  const file = path.join(bundleDir, 'artifacts', hash), info = await stat(file)
  assert.ok(info.isFile() && info.size > 0, `${id}: missing screenshot`)
  const bytes = await readFile(file)
  assert.equal(createHash('sha256').update(bytes).digest('hex'), hash, `${id}: screenshot hash mismatch`)
  assert.ok(bytes.length > 24 && bytes.subarray(0, 8).equals(Buffer.from('89504e470d0a1a0a', 'hex')), `${id}: screenshot is not PNG`)
  await writeFile(path.join(screenshotDir, `${id}.png`), bytes)
}
await writeFile(path.join(outputDir, 'validation.json'), JSON.stringify({ run_id: verdict.run_id, verdict: 'pass', checks: expected, screenshot_count: screenshots.size }, null, 2) + '\n')
console.log(`PASS ${expected.length}/4 checks; screenshots=${screenshots.size}`)
