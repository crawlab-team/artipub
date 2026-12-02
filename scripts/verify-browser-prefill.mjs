// Synthetic DOM fixtures. Every browser request is fulfilled locally or aborted.
import assert from 'node:assert/strict'
import {
  adapters, fillEditor, HumanVerification, loadPlaywrightCore, OwnerInput, prefillReceipt,
} from './browser-prefill.mjs'

const { chromium } = await loadPlaywrightCore()
const draft = { title: '合成草稿标题', body: '合成草稿正文 🙂', tags: [], images: [] }
const tag = '测试话题'
const autosaved = '已有的自动保存正文'
const png = {
  name: 'synthetic.png',
  mimeType: 'image/png',
  buffer: Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=',
    'base64',
  ),
}

function documentHtml(content, bodyAttributes = '') {
  return `<!doctype html><meta charset="utf-8">
    <link rel="icon" href="data:,">
    <style>[contenteditable] { min-height: 2em; border: 1px solid; }</style>
    <body${bodyAttributes}>${content}</body>`
}

function tags(placeholder, appliedClass) {
  return `<input id="tags" role="combobox" placeholder="${placeholder}">
    <button type="button" id="tag-option" role="option" hidden>${tag}</button>
    <span class="${appliedClass}"><span id="applied-tag"></span></span>
    <script>
      const tags = document.querySelector('#tags')
      const option = document.querySelector('#tag-option')
      tags.addEventListener('input', () => { option.hidden = tags.value !== ${JSON.stringify(tag)} })
      option.addEventListener('click', () => {
        document.querySelector('#applied-tag').textContent = option.textContent
        tags.value = ''
        option.hidden = true
      })
    </script>`
}

const fixtures = {
  juejin: {
    fields: '<input id="title" placeholder="请输入文章标题">',
    body: (text) => `<div class="bytemd-editor"><div id="body" class="cm-content" contenteditable="true">${text}</div></div>`,
    tags: tags('请输入标签', 'tag-item'),
    publish: '确认发布',
  },
  zhihu: {
    fields: '<textarea id="title" class="WriteIndex-titleInput"></textarea>',
    body: (text) => `<div class="DraftEditor-root"><div id="body" contenteditable="true">${text}</div></div>`,
    tags: tags('搜索话题', 'topic-item'),
    publish: '发布文章',
  },
  xiaohongshu: {
    fields: '<input id="title" placeholder="填写标题">',
    body: (text) => `<div id="post-textarea" contenteditable="true">${text}</div>`,
    publish: '发布',
  },
  wechat_oa: {
    fields: '<input id="title"><iframe id="ueditor_0" src="/synthetic-ueditor"></iframe>',
    body: () => '',
    publish: '保存为草稿',
  },
}

function photoFirst(editor) {
  return `<button type="button" id="photo-tab">上传图文</button>
    <div id="upload"></div>
    <div class="img-preview"></div>
    <template id="editor">${editor}</template>
    <script>
      const upload = document.querySelector('#upload')
      document.querySelector('#photo-tab').addEventListener('click', () => {
        upload.innerHTML = '<input type="file" accept="image/png">'
      }, { once: true })
      upload.addEventListener('change', (event) => {
        const reader = new FileReader()
        reader.addEventListener('load', () => {
          const preview = document.createElement('img')
          preview.src = reader.result
          document.querySelector('.img-preview').append(preview)
          document.body.append(document.querySelector('#editor').content.cloneNode(true))
        })
        reader.readAsDataURL(event.target.files[0])
      })
    </script>`
}

function fixtureRoutes(platform, scenario) {
  const { url } = adapters[platform]
  const { fields, body, tags, publish } = fixtures[platform]
  const savedBody = scenario === 'autosave' ? autosaved : ''
  const verification = scenario === 'verification' && platform !== 'juejin'
    ? '<div id="synthetic-captcha">Synthetic CAPTCHA</div>'
    : ''
  const editor = `${fields}${body(savedBody)}${tags ?? ''}
    <button data-final type="button">${publish}</button>
    <button data-final type="button">${platform === 'wechat_oa' ? '发布' : '保存草稿'}</button>`
  const routes = new Map()
  if (platform === 'wechat_oa') {
    const editorPath = '/cgi-bin/appmsg?t=media/appmsg_edit'
    routes.set(url, documentHtml(`<a href="${editorPath}">新建图文</a>`))
    routes.set(new URL(editorPath, url).href, documentHtml(`${verification}${editor}`))
    routes.set(new URL('/synthetic-ueditor', url).href, documentHtml(savedBody, ' contenteditable="true"'))
  } else if (platform === 'juejin' && scenario === 'verification') {
    // Use a new document navigation so Playwright routes the login request too.
    routes.set(url, documentHtml('<script>addEventListener("load", () => location.replace("/login"))</script>'))
    routes.set(new URL('/login', url).href, documentHtml(editor))
  } else {
    const content = platform === 'xiaohongshu' && scenario === 'ready'
      ? photoFirst(editor)
      : editor
    routes.set(url, documentHtml(`${verification}${content}`))
  }
  return routes
}

async function verify(browser, platform, scenario) {
  const adapter = adapters[platform]
  const fixture = fixtures[platform]
  const context = await browser.newContext({ serviceWorkers: 'block' })
  const routes = fixtureRoutes(platform, scenario)
  const unexpected = []
  try {
    await context.route('**/*', (route) => {
      const url = route.request().url()
      if (!routes.has(url) || route.request().method() !== 'GET') {
        unexpected.push(url)
        return route.abort()
      }
      return route.fulfill({ contentType: 'text/html; charset=utf-8', body: routes.get(url) })
    })
    await context.addInitScript(() => {
      window.finalClicks = 0
      document.addEventListener('click', (event) => {
        if (event.target.closest('[data-final]')) window.finalClicks += 1
      }, { capture: true })
    })
    context.setDefaultTimeout(5000)
    context.setDefaultNavigationTimeout(10000)
    const page = await context.newPage()
    const payload = {
      ...draft,
      tags: fixture.tags ? [tag] : [],
      images: platform === 'xiaohongshu' ? [png] : [],
    }
    const ready = scenario === 'ready'
    const verification = scenario === 'verification'
    const status = ready ? 'ready_for_owner_confirm'
      : verification ? 'needs_human_verification' : 'needs_owner_input'
    if (!ready) {
      await assert.rejects(() => fillEditor(page, adapter, payload), verification ? HumanVerification : OwnerInput)
      await assertEditor(page, platform, '', verification ? '' : autosaved)
    }
    const receipt = await prefillReceipt(page, platform, payload)
    assert.deepEqual(receipt, {
      status, platform, url: adapter.url, ...(ready ? { steps_remaining: 1 } : {}),
    })
    await assertEditor(page, platform, ready ? draft.title : '', ready ? draft.body : verification ? '' : autosaved)
    if (ready) {
      assert.equal(await page.getByRole('button', { name: fixture.publish, exact: true }).isEnabled(), true)
      if (fixture.tags) {
        assert.equal(await page.getByRole('combobox').inputValue(), '')
        assert.equal(await page.locator('#applied-tag').innerText(), tag)
      }
      if (platform === 'xiaohongshu') {
        assert.equal(await page.locator('.img-preview img').count(), 1)
        assert.equal(await page.locator('.img-preview img').evaluate((img) => img.naturalWidth), 1)
      }
    }
    assert.deepEqual(unexpected, [], 'every fixture request must be fulfilled locally')
    console.log(`${platform}: ${status} (synthetic DOM)`)
  } finally {
    await context.close()
  }
}

async function assertEditor(page, platform, title, body) {
  assert.equal(await page.evaluate(() => window.finalClicks), 0)
  assert.equal(await page.locator('#title').inputValue(), title)
  const editorBody = platform === 'wechat_oa'
    ? page.frameLocator('#ueditor_0').locator('body')
    : page.locator(platform === 'xiaohongshu' ? '#post-textarea' : '#body')
  assert.equal(await editorBody.innerText(), body)
}

// Match the existing browser journey's Chromium flags on GitHub Actions.
const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH || '/usr/bin/chromium',
  headless: true,
  args: ['--no-sandbox'],
})
try {
  for (const platform of Object.keys(fixtures)) {
    for (const scenario of ['ready', 'verification', 'autosave']) {
      try {
        await verify(browser, platform, scenario)
      } catch (error) {
        throw new Error(`${platform}: ${scenario} synthetic DOM fixture failed`, { cause: error })
      }
    }
  }
} finally {
  await browser.close()
}
