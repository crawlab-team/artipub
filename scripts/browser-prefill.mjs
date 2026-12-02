import { access, readFile, realpath } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'

async function exists(url) {
  try {
    await access(url)
    return true
  } catch (error) {
    if (error?.code === 'ENOENT' || error?.code === 'ENOTDIR') return false
    throw error
  }
}

async function loadPlaywrightCore() {
  const override = process.env.KIRZNER_PLAYWRIGHT_CORE_PATH
  const overrideEntry = override ? pathToFileURL(override) : undefined
  if (overrideEntry && await exists(overrideEntry)) return await import(overrideEntry.href)

  let packageEntry
  try {
    packageEntry = import.meta.resolve('playwright-core')
  } catch (error) {
    if (error?.code !== 'ERR_MODULE_NOT_FOUND') throw error
  }
  if (packageEntry) return await import(packageEntry)

  const frontendEntry = new URL('../frontend/node_modules/playwright-core/index.mjs', import.meta.url)
  if (await exists(frontendEntry)) return await import(frontendEntry.href)

  const candidates = ['playwright-core', frontendEntry.href]
  if (overrideEntry) candidates.unshift(overrideEntry.href)
  throw new Error(`Cannot load playwright-core. Searched ${candidates.join(', ')}. ` +
    'Set KIRZNER_PLAYWRIGHT_CORE_PATH to the installed package entry file, or install playwright-core in a node_modules directory accessible from this script.')
}

const adapters = {
  juejin: {
    url: 'https://juejin.cn/editor/drafts/new',
    editorPath: /^\/editor\/drafts(?:\/|$)/,
    title: ['input[placeholder="请输入文章标题"]', 'input[placeholder="请输入标题"]', 'input.title-input'],
    body: ['textarea[placeholder="请输入正文"]', '.bytemd-editor .cm-content[contenteditable="true"]',
      '.CodeMirror-code[contenteditable="true"]', '.rich-editor [contenteditable="true"]'],
    toolbar: ['.bytemd-toolbar', '.editor-toolbar'],
    previews: '.bytemd-preview img, .rich-editor img',
    publish: /^(确认发布|立即发布)$/,
  },
  zhihu: {
    url: 'https://zhuanlan.zhihu.com/write',
    editorPath: /^\/(write|p\/\d+\/edit)(?:\/|$)/,
    title: ['textarea.WriteIndex-titleInput', 'textarea[placeholder="请输入标题"]'],
    body: ['.DraftEditor-root [contenteditable="true"]', '.WriteIndex-content [contenteditable="true"]'],
    toolbar: ['.RichText-toolbar', '.Editable-toolbar'],
    previews: '.DraftEditor-root img, .WriteIndex-content .RichText img',
    publish: /^(发布文章|发布)$/,
  },
  xiaohongshu: {
    url: 'https://creator.xiaohongshu.com/publish/publish',
    editorPath: /^\/publish\/publish\/?$/,
    title: ['input[placeholder*="填写标题"]', 'input[placeholder*="输入标题"]'],
    body: ['#post-textarea[contenteditable="true"]', '#post-textarea [contenteditable="true"]',
      '.tiptap[contenteditable="true"]'],
    previews: '.img-preview img, .image-preview img, .upload-image-preview img',
    publish: /^发布$/,
    photoFirst: true,
  },
  wechat_oa: {
    url: 'https://mp.weixin.qq.com/',
    editorPath: /^\/cgi-bin\/appmsg\/?$/,
    title: ['#title', 'input[placeholder="请在这里输入标题"]'],
    body: ['#ueditor_0 [contenteditable="true"]', '#ueditor_0_holder [contenteditable="true"]',
      '#js_editor_area [contenteditable="true"]'],
    frame: '#ueditor_0',
    toolbar: ['#edui1_toolbarbox', '#js_editor_area .edui-toolbar'],
    previews: '#ueditor_0_holder img, #js_editor_area .edui-editor-iframeholder img',
    publish: /^(保存为草稿|保存草稿)$/,
  },
}

const verificationSelector = [
  'iframe[src*="captcha" i]', 'iframe[src*="challenges.cloudflare.com" i]',
  '[id*="captcha" i]', '[class*="captcha" i]', '[id*="slider-verify" i]',
  'img[alt*="扫码"]', 'img[alt*="二维码"]', 'input[placeholder*="验证码"]',
  'input[autocomplete="one-time-code"]', 'form input[type="password"]',
  'img[class*="login"][class*="qrcode" i]', '[class*="login"] img[src*="qrcode" i]',
].map((selector) => selector + ':visible').join(', ')
const verificationText = /^(请完成安全验证|请完成验证|请拖动滑块|请进行安全验证|请进行身份验证|请先登录|扫码登录|微信扫码登录|扫码验证|短信验证|请输入验证码|人机验证|安全验证|登录后继续)$/
const authUrl = /(?:^|[./_-])(login(?:page)?|passport|oauth|captcha|challenge|verify|signin)(?:[./_?&=-]|$)/i
const imageInput = 'input[type="file"][accept*="image"], input[type="file"][accept*=".png" i]'

class HumanVerification extends Error {}
class OwnerInput extends Error {}

const pause = (page) => page.waitForTimeout(130 + Math.floor(Math.random() * 240))

async function checkVerification(page, adapter) {
  const current = new URL(page.url())
  if (authUrl.test(current.hostname + current.pathname)
      || await page.locator(verificationSelector).count()
      || await page.getByText(verificationText).filter({ visible: true }).count()) {
    throw new HumanVerification()
  }
  if (current.origin !== new URL(adapter.url).origin) throw new OwnerInput()
}

async function editorCheck(page, adapter) {
  await checkVerification(page, adapter)
  if (!adapter.editorPath.test(new URL(page.url()).pathname)) throw new OwnerInput()
}

async function unique(locator) {
  const count = await locator.count()
  if (count > 1) throw new OwnerInput()
  return count === 1 ? locator : null
}

async function field(scope, selectors) {
  for (const selector of selectors) {
    const found = await unique(scope.locator(selector).filter({ visible: true }))
    if (found) return found
  }
  return null
}

function readText(locator) {
  return locator.evaluate((element) =>
    element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement
      ? element.value
      : element.innerText ?? element.textContent ?? '')
}

function normalize(text) {
  return text.replaceAll('\r\n', '\n').replaceAll('\u00a0', ' ').trim()
}

async function type(page, adapter, locator, text) {
  await pause(page)
  await editorCheck(page, adapter)
  await locator.click()
  // Insert in short groups to support IME text and emoji without simulating key
  // combinations that could submit the editor form.
  const chunks = Array.from(text)
  for (let offset = 0; offset < chunks.length; offset += 96) {
    await pause(page)
    await editorCheck(page, adapter)
    if (!await locator.evaluate((element) => element.contains(element.ownerDocument.activeElement))) {
      throw new OwnerInput()
    }
    await page.keyboard.insertText(chunks.slice(offset, offset + 96).join(''))
  }
  if (normalize(await readText(locator)) !== normalize(text)) throw new OwnerInput()
}

async function wechatDraft(page, adapter) {
  if (adapter.editorPath.test(new URL(page.url()).pathname)) return
  const links = page.getByRole('link', { name: /^(新建图文|图文消息|写新文章)$/ })
  const link = await unique(links.filter({ visible: true }))
  if (!link) throw new OwnerInput()
  const href = await link.getAttribute('href')
  if (!href) throw new OwnerInput()
  const destination = new URL(href, adapter.url)
  if (destination.origin !== new URL(adapter.url).origin
      || !adapter.editorPath.test(destination.pathname)
      || destination.searchParams.get('t') !== 'media/appmsg_edit'
      || destination.searchParams.has('appmsgid')) {
    throw new OwnerInput()
  }
  await pause(page)
  await checkVerification(page, adapter)
  await page.goto(destination.href, { waitUntil: 'domcontentloaded' })
}

async function attachImages(page, adapter, images) {
  if (!images.length) return
  await editorCheck(page, adapter)
  const previews = page.locator(adapter.previews).filter({ visible: true })
  const before = await previews.count()
  if (before) throw new OwnerInput()
  let input = await unique(page.locator(imageInput))
  if (!input && adapter.toolbar) {
    const toolbar = await field(page, adapter.toolbar)
    const photo = toolbar && await unique(toolbar.getByRole('button', { name: /^(图片|插入图片|上传图片)$/ }))
    if (!photo) throw new OwnerInput()
    await pause(page)
    await editorCheck(page, adapter)
    await photo.click()
    input = await unique(page.locator(imageInput))
  }
  if (!input) throw new OwnerInput()
  if (images.length > 1 && await input.getAttribute('multiple') === null) throw new OwnerInput()
  await pause(page)
  await editorCheck(page, adapter)
  await input.setInputFiles(images)
  for (let attempt = 0; attempt < 40; attempt += 1) {
    await editorCheck(page, adapter)
    if (await previews.count() === before + images.length
        && await previews.evaluateAll((nodes) => nodes.every((node) => node.complete && node.naturalWidth > 0))) {
      return
    }
    await page.waitForTimeout(500)
  }
  throw new OwnerInput()
}

async function fillTags(page, adapter, tags) {
  if (!tags.length) return
  const input = await field(page, ['input[placeholder="请输入标签"]', 'input[placeholder="添加标签"]',
    'input[placeholder="搜索标签"]', 'input[placeholder="搜索话题"]'])
  if (!input || normalize(await readText(input))) throw new OwnerInput()
  for (const tag of tags) {
    await type(page, adapter, input, tag)
    const option = await unique(page.getByRole('option', { name: tag, exact: true }))
    if (!option) throw new OwnerInput()
    await pause(page)
    await editorCheck(page, adapter)
    await option.click()
    const applied = page.locator('[data-tag], .tag-item, .topic-item').filter({ visible: true })
      .getByText(tag, { exact: true })
    if (!await applied.count() || normalize(await readText(input))) throw new OwnerInput()
  }
}

async function fillEditor(page, adapter, draft) {
  await page.goto(adapter.url, { waitUntil: 'domcontentloaded' })
  await pause(page)
  await checkVerification(page, adapter)
  if (adapter.frame) await wechatDraft(page, adapter)
  await editorCheck(page, adapter)

  let title = await field(page, adapter.title)
  let body = await field(page, adapter.body)
  if (adapter.frame && !body) {
    const frame = await unique(page.locator('iframe' + adapter.frame).filter({ visible: true }))
    if (frame) body = await field(frame.contentFrame(), ['body[contenteditable="true"]'])
  }
  if (adapter.photoFirst && !title && !body && draft.images.length) {
    const photoTab = await unique(page.getByText('上传图文', { exact: true }).filter({ visible: true }))
    if (!photoTab) throw new OwnerInput()
    await pause(page)
    await editorCheck(page, adapter)
    await photoTab.click()
    await attachImages(page, adapter, draft.images)
    title = await field(page, adapter.title)
    body = await field(page, adapter.body)
  } else if (adapter.photoFirst && draft.images.length) {
    // The existing editor may be an autosaved draft.
    throw new OwnerInput()
  }

  if (!title || !body || normalize(await readText(title)) || normalize(await readText(body))) {
    throw new OwnerInput()
  }
  await type(page, adapter, title, draft.title)
  await type(page, adapter, body, draft.body)
  if (!adapter.photoFirst) await attachImages(page, adapter, draft.images)
  await fillTags(page, adapter, draft.tags)
  await editorCheck(page, adapter)
  const final = await unique(page.getByRole('button', { name: adapter.publish }).filter({ visible: true }))
  const images = page.locator(adapter.previews).filter({ visible: true })
  if (!final || !await final.isEnabled()
      || (draft.images.length && await images.count() !== draft.images.length)
      || normalize(await readText(title)) !== normalize(draft.title)
      || normalize(await readText(body)) !== normalize(draft.body)) {
    throw new OwnerInput()
  }
  // The owner decides whether to use the final button. The runner only reads it.
}

async function prefillReceipt(page, platform, draft, isStopped) {
  const adapter = adapters[platform]
  let status
  try {
    await fillEditor(page, adapter, draft)
    status = 'ready_for_owner_confirm'
  } catch (error) {
    if (page.isClosed() || isStopped?.()) return null
    if (!(error instanceof HumanVerification)) {
      // A challenge can appear during a field operation or a redirect.
      try {
        await checkVerification(page, adapter)
      } catch (check) {
        error = check
      }
    }
    status = error instanceof HumanVerification
      ? 'needs_human_verification'
      : 'needs_owner_input'
  }
  return {
    status, platform, url: adapter.url,
    ...(status === 'ready_for_owner_confirm' ? { steps_remaining: 1 } : {}),
  }
}

async function main() {
  const { chromium } = await loadPlaywrightCore()
  const [statePath, draftPath, platform] = process.argv.slice(2)
  if (!statePath || !draftPath || !Object.hasOwn(adapters, platform)) return 1
  const draft = JSON.parse(await readFile(draftPath, 'utf8'))
  let browser
  let stopped = false
  const stop = () => {
    stopped = true
    if (browser) void browser.close().catch(() => {})
  }
  process.stdin.once('end', stop).resume()
  try {
    browser = await chromium.launch({
      headless: false,
      chromiumSandbox: true,
      executablePath: process.env.CHROMIUM_PATH || undefined,
    })
    if (stopped) return 1
    const state = JSON.parse(await readFile(statePath, 'utf8'))
    state.origins ??= []
    const context = await browser.newContext({ storageState: state })
    delete state.cookies
    delete state.origins
    context.setDefaultTimeout(5000)
    context.setDefaultNavigationTimeout(20000)
    const page = await context.newPage()
    const closed = new Promise((resolve) => {
      page.once('close', resolve)
      browser.once('disconnected', resolve)
    })
    const receipt = await prefillReceipt(page, platform, draft, () => stopped)
    if (!receipt) return 1
    process.stdout.write(JSON.stringify(receipt) + '\n')
    await closed
    return 0
  } finally {
    process.stdin.pause()
    if (browser) await browser.close()
  }
}

const entryPath = process.argv[1] && await realpath(process.argv[1]).catch(() => process.argv[1])
if (entryPath && import.meta.url === pathToFileURL(entryPath).href) {
  // Provider and Playwright error objects can contain private URLs or state.
  try {
    process.exitCode = await main()
  } catch {
    process.exitCode = 1
  }
}

export {
  adapters, checkVerification, fillEditor, HumanVerification, loadPlaywrightCore,
  OwnerInput, prefillReceipt, wechatDraft,
}
