Verified source baseline: `origin/main` at `64d6d3f` (2026-12-01). The
historical live deployment evidence below is from `39fde05b`; it does not
verify the current baseline or the newer external publishing flows. The
standalone `tikazyq/artipub` repository was archived on 2026-12-01 at
`2026-12-01T23:46:19Z`, with a continuation pointer to
[`onsager-ai/kirzner`](https://github.com/onsager-ai/kirzner). Per owner decision, `legacy/artipub`,
`extensions`, `artipub-legacy-final`, legacy npm packages, and Docker Hub images
remain untouched.

# ArtiPub parity checklist

Audit baseline (2026-12-01): Kirzner `origin/main` at `64d6d3f`, ArtiPub
`origin/legacy/artipub` at `c67d6006`, and the distinct TypeScript campaign
predecessor `origin/next` at `7403fef`. Source paths in the tables are relative
to the named branch. UI PR 1 ([#227]) added the article APIs. UI PR 2 ([#229])
adds the shell, library, and editor. The baseline also includes:

- [#245] Bluesky images and reply threads.
- [#246] Magpie UI redesign and standalone monitoring.
- [#247] LinkedIn personal publishing and encrypted OAuth.
- [#248] Campaign handoff packs and tracking.
- [#249] X Pay-Per-Use API and owned metrics.
- [#251] Campaign-track import `--upsert`.
- [#252] Encrypted `browser_session` store and thermal-gated browser pre-fill runner.

These merges establish implementation, not live external validation. LinkedIn
publishing awaits LinkedIn API product approval; X publishing awaits owner
console OAuth credentials. Dedicated `playwright-core` and Chromium runtime
support is provisioned and path-resolved through
`KIRZNER_PLAYWRIGHT_CORE_PATH`. First live creator-editor pre-fill verification
remains pending Linux user-namespace sandbox and AppArmor configuration (with
`chromiumSandbox: true`) and an active desktop display. WeChat Official Account
verified-organization API access remains pending (#243).

Each row counts once. Active items are the `done` and `planned` rows. A
`done` row means the named capability landed or the named operational baseline
was reported. The Handoffs row credits only the existing panel. A supervised
platform row credits its Rust bundle and operator contract. Browser publishing
screens and live screenshot acceptance have their own requirements below.
The screenshots below record the historical live deployment and synthetic
populated CI walkthroughs. Owner screenshot acceptance remains pending.

## Definition of Done

1. Every checklist row is `done` or `dropped` on purpose, with zero
   `planned` items remaining.
2. Every active UI screen is verified side by side against the corresponding
   `legacy/artipub` screen or workflow, with screenshots of Kirzner on the live
   tailnet deployment. Include both editor modes and use the Classic task and
   publish dialogs as the comparison for their dashboard replacements.
3. Preserve historical source and artifacts according to the owner's
   2026-12-01 decision. Do not retire, edit, or delete `legacy/artipub` as part
   of parity work.

## 1. UI screens and shell

The v2 Next.js app uses four tabs under `src/app/page.tsx`. Classic uses the
Umi routes in `frontend/config/routes.ts`. Classic page paths below are under
`frontend/src/pages/`.

| ID | Capability | Legacy ArtiPub Source | Status | Kirzner Evidence / Planned PR & Date / Drop Reason |
| --- | --- | --- | --- | --- |
| UI-01 | Supervised draft verification panel in Handoffs | Classic `ArticleList/ArticleList.tsx` task details and v2 `src/components/publishing-dashboard.tsx` are workflow references. | done | [Handoffs panel](../frontend/src/pages/handoffs.tsx) records preparation, read-back, unknown outcomes and reconciliation. Foundation only. [#220], [#221], [#225]. |
| UI-02 | ArtiPub v2 shell with a collapsible sidebar, topbar and light/dark theme | `src/app/layout.tsx`, `src/components/layout/`, `src/components/theme-provider.tsx`, `src/components/theme-toggle.tsx`; Classic `frontend/src/layouts/BasicLayout.tsx`, `404.tsx`. | done | [#229]. [Tailwind 4 and shadcn shell](../frontend/src/components/shell.tsx) with a desktop icon rail, phone drawer, system-aware theme and all five founder views in secondary navigation. |
| UI-03 | Article Radar at `/articles` | Classic `ArticleList/ArticleList.tsx`. | done | [#229], reorganized in [#234] and [#246]. [Article Radar](../frontend/src/pages/articles.tsx) lists articles with search/filter, status, decisions, and publication activity; `/` now opens the Exception Queue. |
| UI-04 | Article details and package review | v2 `src/components/article-editor.tsx` (Create Article and platform selector); Classic `ArticleEdit/ArticleEdit.tsx` at `/articles/new` and `/articles/edit/:id` (live preview). | done | [#229], reorganized in [#234]. The [Article Radar detail view](../frontend/src/pages/articles.tsx) reviews article packages, decisions, and activity. `/articles/new` redirects to `/articles`; article editing is not a standalone editor screen in the current agent-first UI. |
| UI-05 | Exception Queue and supervised publishing workflow | v2 `src/components/publishing-dashboard.tsx`; Classic `ArticleList/ArticleList.tsx` (per-platform task modal and publish selection modal). | done | Reorganized by [#234], with monitoring redesigned in [#246]. The [Exception Queue](../frontend/src/pages/exception-queue.tsx) surfaces pending decisions and exceptions; [Handoffs](../frontend/src/pages/handoffs.tsx) handles draft review and reconciliation. `/publishing` redirects to `/`; campaign tracking and standalone monitoring are in [Campaigns](../frontend/src/pages/campaigns.tsx) and [Monitoring](../frontend/src/pages/monitoring.tsx). |
| UI-06 | Platforms Overview at `/platforms` | Classic `PlatformList/PlatformList.tsx`; v2 platform selector and `src/lib/types.ts`. | done | UI PR 3 (`feat/artipub-v2-publishing-platforms`). `/platforms` shows live counts, editor links, and policy for eight supervised CN platforms and two manual-only targets. |
| UI-07 | Mock AI Features tab and simulated article optimization, scheduling, publishing and task cancellation | `src/components/ai-features-page.tsx`, `src/lib/ai-processor.ts`, `src/lib/ai-publishing-service.ts`, `README.md`. | dropped | The processor and simulated publishing results supply mock evidence. Kirzner uses explicit external-agent research and handoffs. A real ambiguous outcome is recorded and reconciled through the supervised lifecycle. |
| UI-08 | AI workflow discovery, specifications, code generation, guardian, execution and monitoring | `src/lib/ai-spec-discovery.ts`, `ai-workflow-generator.ts`, `ai-workflow-guardian.ts`, `workflow-engine.ts`, `workflow-management.ts` in `src/lib/`; `WORKFLOW_GUIDE.md`, `docs/automation-workflow/`. | dropped | Executors own tool use, schedules, retries and workflow changes. Kirzner keeps versioned founder decisions, handoffs and recorded outcomes. |
| UI-09 | Settings tab, platform connection controls, AI keys, profile, notifications and reports | v2 `src/components/settings-page.tsx` and account menu in `src/components/layout/topbar.tsx`. | dropped | The ArtiPub v2 credential and notification controls do not carry over: its settings were placeholders and its credential model is not used. Kirzner provides an encrypted `/credentials` store ([#235], [#238]) and operator-owned credentials; profile and notification settings remain outside the local workspace. |
| UI-10 | Classic platform account modal, cookie status and refresh, and Chrome extension helper at `/helper` | `PlatformList/PlatformList.tsx`, `Helper/Helper.tsx`, `extensions/source/Popup/Popup.tsx`, `extensions/README.md`. | dropped | No cookie export, scraping, stored platform passwords or stored platform cookies. Operators sign in in their visible browser. |
| UI-11 | Classic remote article import and progress dialogs | `PlatformList/PlatformList.tsx`. | dropped | Remote scraping is outside the local workspace boundary. The CLI imports local Markdown. |
| UI-12 | Classic engagement counters and simulated v2 publishing analytics | `ArticleList/ArticleList.tsx`, `PlatformList/PlatformList.tsx`, `src/components/publishing-dashboard.tsx`. | dropped | ArtiPub's scraped counters and simulated analytics are not retained. Kirzner has standalone monitoring ([#246]) and owned X metrics ([#249]); founders record business outcomes in Results rather than relying on scraped ArtiPub counters. |
| UI-13 | Classic login and authenticated shell at `/user/login` | `User/login/index.tsx`, `frontend/src/layouts/UserLayout.tsx`, `SecurityLayout.tsx` and `pages/Authorized.tsx` under `frontend/src/`. | dropped | The local workspace uses the loopback and configured-origin boundary instead of multi-user accounts. |
| UI-14 | Classic environments screen at `/environments` | `Environment/EnvironmentList.tsx`. | dropped | Chrome debug flags and WeChat app secrets belong outside Kirzner. |
| UI-15 | Classic paste utility at `/paste` | `Paste/Paste.tsx`. | dropped | The separate textarea utility is superseded by article editing and manual bundle copy. |
| UI-16 | Classic Markdown demo at `/demo` | `Demo/Demo.tsx`. | dropped | The actual editor includes preview. |
| UI-17 | Classic template screen at `/templates` | `TemplateList/TemplateList.tsx`; route commented out in `frontend/config/routes.ts`. | dropped | The old template manager and configured header/footer injection are outside the deterministic handoff workflow. |

## 2. HTTP API

Classic Express mounts its routers without a shared `/api` prefix. The
Kirzner paths below describe the Rust API rather than compatibility routes.

| ID | Capability | Legacy ArtiPub Source | Status | Kirzner Evidence / Planned PR & Date / Drop Reason |
| --- | --- | --- | --- | --- |
| API-01 | Local health, workspace mutations, handoffs, file transfer and HTTP boundary | `backend/src/server.ts`, `backend/src/routes/`. | done | [Rust HTTP router](../src/http.rs) serves `GET /api/health`, `GET/POST /api/workspace`, handoff and continuation reads, `POST /api/files` and `GET /files/{id}`. The binary binds to loopback, and `KIRZNER_ALLOWED_ORIGINS` adds explicit trusted origins. [#224]. |
| API-02 | Article CRUD | `backend/src/routes/article.ts` (`/articles` and `/articles/:id`). | done | [#227]. `GET/POST /api/articles` and `GET/PUT/DELETE /api/articles/{id}`. |
| API-03 | Read-only platform catalog | `backend/src/routes/platform.ts` (list and detail). | done | [#227]. `GET /api/platforms` exposes real adapter capabilities and policy. |
| API-04 | Multi-platform packaging and bundle preview | `backend/src/routes/article.ts` (article task selection and publish). | done | [#227]. `POST /api/articles/{id}/package` and `GET /api/articles/{id}/packages/{platform}`. |
| API-05 | Publication status read API | `backend/src/routes/task.ts`, `backend/src/routes/article.ts` (article task list). | done | [#227]. `GET /api/publish/status` exposes supervised status for the dashboard. |
| API-06 | Cookie ingestion and checks, platform account data, environment mutation and user auth | `backend/src/routes/{cookie,platform,environment,user}.ts`, `backend/src/server.ts` (JWT/Passport). | dropped | The local-only boundary uses no stored platform passwords, cookies or JWT-based user sessions. |
| API-07 | Platform catalog writes | `backend/src/routes/platform.ts` (create, edit and delete). | dropped | The catalog represents the shipped adapter and policy registry. Ad-hoc targets use Generic. |
| API-08 | Classic task CRUD and batching, auto-submit and scheduled runner | `backend/src/routes/{article,task}.ts`, `backend/src/exec.ts`, `backend/src/lib/ArticlePublisher.ts`. | dropped | The article workflow is draft-first and operator-controlled. Scheduling and external execution belong to the executor. |
| API-09 | Remote article listing, scraping and import | `backend/src/routes/platform.ts`, `backend/src/spiders/import/`. | dropped | Local Markdown import replaces scraped remote collection. |
| API-10 | Scraped views, likes and comments in article and task reads | `backend/src/lib/StatsFetcher.ts`, `backend/src/exec.ts`, `backend/src/models/task.ts`. | dropped | The scheduled scraper is retired. Observed outcomes come from explicit founder evidence. |
| API-11 | Template listing and header/footer templates | `backend/src/routes/template.ts`, `backend/src/data.ts`, `backend/src/models/template.ts`. | dropped | Deterministic bundles render the approved source and platform format. The legacy template service is outside that contract. |

## 3. CLI

Classic's `backend/cli.js` and `frontend/cli.js` launch its separate servers.
The backend runner and extension supply Classic automation and cookie sync.
`origin/next` is the separate TypeScript campaign CLI, MCP server and bundled
agent skill.

| ID | Capability | Legacy ArtiPub Source | Status | Kirzner Evidence / Planned PR & Date / Drop Reason |
| --- | --- | --- | --- | --- |
| CLI-01 | Import an article, build a bundle and inspect or record supervised status | Classic `backend/src/exec.ts`, `backend/src/lib/ArticlePublisher.ts` and `backend/src/spiders/import/` are workflow references. | done | [Rust CLI](../src/main.rs) exposes `kirzner article import` and `kirzner publish` with `package`, `prepare`, `verify-draft`, `unknown`, `reconcile-draft`, `record` and `status`. [#219], [#220], [#221], [#222], [#223], [#225]. |
| CLI-02 | Hash-approved GitHub Releases and Bluesky campaigns with read-back reconciliation | `next:src/cli.ts`, `src/campaign.ts`, `src/approval.ts`, `src/run.ts`, `src/github.ts`, `src/bluesky.ts`, `README.md`. | done | `kirzner campaign` with `plan`, `status`, `approve` and `run`, backed by the Rust [campaign module](../src/campaign/mod.rs) on `main`. Campaigns are a separate, explicit executor workflow. |
| CLI-03 | WeChat Channels video-only draft packaging via `wechat_channels` | `next:README.md` (视频号 roadmap). | done | `kirzner publish video-package` creates a deterministic local video handoff and uses the shared supervised draft lifecycle. |
| CLI-04 | Separate frontend/backend start commands, PM2 and MongoDB flags | Classic `frontend/cli.js`, `backend/cli.js` and `backend/ecosystem.config.js`. | dropped | The Rust binary serves the local HTTP API and frontend assets, with embedded SQLite. |
| CLI-05 | Headless Puppeteer auto-publishing and Chrome cookie sync | Classic `backend/src/exec.ts`, `backend/src/spiders/`, `extensions/`. | dropped | The draft-first, no-stealth boundary keeps login, session state and final publication in the operator's visible browser. |
| CLI-06 | TypeScript stdio MCP wrapper and npm-bundled campaign skill | `next:src/mcp.ts`, `skills/kirzner/SKILL.md`, `package.json`. | dropped | The Rust campaign CLI carries the campaign operations. Agents use external execution, and the local product has no bundled MCP server. |

## 4. Platforms

The Classic catalog has 14 entries in `backend/src/data.ts` and
`backend/src/constants.ts`, with corresponding spider files under
`backend/src/spiders/`. The six v2 selector entries in `src/lib/types.ts` are a
subset. `src/lib/spec-discovery-examples.ts` names Medium, DEV.to and Hashnode
as examples outside both catalogs. The `next` roadmap also mentions X,
LinkedIn and Xiaohongshu as future targets.

Supervised adapters ship `supervised-draft.json` and an operator checklist
through the Rust CLI. App integration is tracked in UI-04 and UI-05.
Implementation and synthetic evidence do not establish live platform
behavior. See [validation](validation.md).

| ID | Capability | Legacy ArtiPub Source | Status | Kirzner Evidence / Planned PR & Date / Drop Reason |
| --- | --- | --- | --- | --- |
| PLAT-01 | Zhihu (`zhihu`) | Classic `backend/src/spiders/zhihu.ts`; v2 catalog. | done | Supervised [Zhihu adapter](../src/publish/platforms/zhihu.rs), draft read-back contract and checklist. [#220]. |
| PLAT-02 | WeChat Official Account (`wechat_oa`) | Classic `wechat` in `backend/src/spiders/wechat.ts`. | done | Supervised [WeChat OA adapter](../src/publish/platforms/wechat_oa.rs), HTML and asset manifest, draft read-back contract and checklist. [#221]. |
| PLAT-03 | Juejin (`juejin`) | Classic `backend/src/spiders/juejin.ts`; v2 catalog and workflow example. | done | Supervised [Juejin adapter](../src/publish/platforms/juejin.rs), draft contract and checklist. [#225]. |
| PLAT-04 | CSDN (`csdn`) | Classic `backend/src/spiders/csdn.ts`; v2 catalog. | done | Supervised [CSDN adapter](../src/publish/platforms/csdn.rs), draft contract and checklist. [#225]. |
| PLAT-05 | SegmentFault (`segmentfault`) | Classic `backend/src/spiders/segmentfault.ts`; v2 catalog. | done | Supervised [SegmentFault adapter](../src/publish/platforms/segmentfault.rs), draft contract and checklist. [#225]. |
| PLAT-06 | CNBlogs (`cnblogs`) | Classic `backend/src/spiders/cnblogs.ts`. | done | Supervised [CNBlogs adapter](../src/publish/platforms/cnblogs.rs), draft contract and checklist. [#225]. |
| PLAT-07 | Jianshu (`jianshu`) | Classic `backend/src/spiders/jianshu.ts`; v2 catalog. | done | Supervised [Jianshu adapter](../src/publish/platforms/jianshu.rs), draft contract and checklist. [#225]. |
| PLAT-08 | OSChina (`oschina`) | Classic `backend/src/spiders/oschina.ts`; v2 catalog. | done | Supervised [OSChina adapter](../src/publish/platforms/oschina.rs), draft contract and checklist. [#225]. |
| PLAT-09 | V2EX automation (`v2ex`) | Classic `backend/src/spiders/v2ex.ts`. | dropped | Owner rule forbids all V2EX automation, including draft-first. The [manual-only adapter](../src/publish/platforms/v2ex.rs) (policy `manual_only`) supplies a Markdown bundle and checklist. |
| PLAT-10 | Toutiao (`toutiao`) | Classic `backend/src/spiders/toutiao.ts`. | dropped | Classic browser/cookie automation is unmaintained. Use Generic for manual publishing. |
| PLAT-11 | Aliyun Developer Community (`aliyun`) | Classic `backend/src/spiders/aliyun.ts`. | dropped | Classic browser/cookie automation is unmaintained. Use Generic for manual publishing. |
| PLAT-12 | Baijiahao (`baijiahao`) | Classic `backend/src/spiders/baijiahao.ts`. | dropped | Classic browser/cookie automation is unmaintained. Use Generic for manual publishing. |
| PLAT-13 | Developer Toutiao (`devtoutiao`) | Classic `backend/src/spiders/devtoutiao.ts`. | dropped | Classic browser/cookie automation is unmaintained. Use Generic for manual publishing. |
| PLAT-14 | 51CTO (`51cto`) | Classic `backend/src/spiders/51cto.ts`. | dropped | Classic browser/cookie automation is unmaintained. Use Generic for manual publishing. |
| PLAT-15 | Medium | v2 `src/lib/spec-discovery-examples.ts`. | dropped | Discovery example without a catalog adapter. Use Generic for manual publishing. |
| PLAT-16 | DEV.to | v2 `src/lib/spec-discovery-examples.ts`. | dropped | Discovery example without a catalog adapter. Use Generic for manual publishing. |
| PLAT-17 | Hashnode | v2 `src/lib/spec-discovery-examples.ts`. | dropped | Discovery example without a catalog adapter. Use Generic for manual publishing. |
| PLAT-18 | WeChat Channels (`wechat_channels`) | `next:README.md` (视频号 roadmap); distinct from Classic `wechat`. | done | [Video-only draft contract and checklist](supervised-publishing.md#phase-2-wechat-channels-video-only). Live persistence remains unverified. |
| PLAT-19 | Generic manual Markdown bundle | Kirzner replacement for ad-hoc destinations outside Classic and v2 catalogs. | done | `generic` in the Rust [platform registry](../src/publish/platforms/mod.rs) and [bundle builder](../src/publish/bundle.rs). The owner can prioritize new supervised adapters separately. |
| PLAT-20 | X, LinkedIn and Xiaohongshu | `next:README.md` roadmap only. | done | X Pay-Per-Use publishing ([#249]), LinkedIn personal publishing ([#247]), and supervised Xiaohongshu browser pre-fill ([#252]) are implemented. Live validation remains pending: LinkedIn API product approval, owner X console OAuth credentials, and first creator-editor pre-fill verification pending Linux user-namespace sandbox / AppArmor configuration and an active desktop display. Dedicated `playwright-core` and Chromium runtime support is provisioned through `KIRZNER_PLAYWRIGHT_CORE_PATH`. |

## 5. Data, storage and deployment

| ID | Capability | Legacy ArtiPub Source | Status | Kirzner Evidence / Planned PR & Date / Drop Reason |
| --- | --- | --- | --- | --- |
| DATA-01 | SQLite workspace and append-only draft history | Classic `backend/src/models/`, `backend/src/exec.ts`; v2 in-memory publishing task map in `src/lib/ai-publishing-service.ts`. | done | [SQLite workspace](architecture.md#storage) stores versioned attempts and [append-only lifecycle evidence](supervised-publishing.md#storage-and-interfaces). A new proposal version leaves prior decisions and evidence intact. |
| DATA-02 | Deterministic publication bundles | Classic `backend/src/models/article.ts`, `backend/src/lib/ArticlePublisher.ts`, platform spiders. | done | [Bundle builder](../src/publish/bundle.rs) emits `manifest.json`, `article.md`, assets when present and `checklist.md`, with `article.html` for WeChat OA and `supervised-draft.json` for supervised targets. |
| DATA-03 | Tailnet-only serving process and daily SQLite backup | Classic `Dockerfile`, `docker-compose.yaml`, `nginx/`; v2 Next.js startup in `README.md`. | done | Infra reported a single Rust serving process with separate static frontend assets, loopback behind Tailscale Serve, and an active daily SQLite backup timer with an integrity-checked initial snapshot. The verified deployment used [CI run 46376357014](https://github.com/onsager-ai/kirzner/actions/runs/46376357014) at `39fde05b`; all six post-deploy checks passed. |
| DATA-04 | SQLite `articles` table for browser-authored articles | Classic `backend/src/models/article.ts`. | done | [#227]. Persistent browser-authored article CRUD distinct from imported Markdown artifacts. |
| DATA-05 | Classic MongoDB/Express, Nginx/Compose and extension cookie store, plus the separate v2 Next.js runtime | `backend/src/models/`, `backend/src/server.ts`, `nginx/`, `docker-compose.yaml`, `extensions/`, `next.config.ts`. | dropped | Kirzner keeps one Rust crate with embedded SQLite and one frontend. The operator owns browser session state. |

## Historical live verification screenshots (39fde05b)

The live articles view was captured directly from the live tailnet deployment,
using an empty SQLite database; it showed 0 console errors.
- Synthetic populated article-to-draft walkthrough screenshots from exact deployed commit `39fde05b` ([CI run 46376357014](https://github.com/onsager-ai/kirzner/actions/runs/46376357014)):
  - [Editor, 1280px light](verification/ci-39fde05b-editor-1280-light.png)
  - [Publishing, 1280px light](verification/ci-39fde05b-publishing-1280-light.png)
  - [Platforms, 1280px light](verification/ci-39fde05b-platforms-1280-light.png)
  - [Editor, 1280px dark](verification/ci-39fde05b-editor-1280-dark.png)

The two historical screenshot URLs embedded in `origin/legacy/artipub:README.md` (`8708b705-...` and `f50d7f25-...`) returned HTTP 404 after repository transfer. Therefore, no archived screenshot comparison is claimed. Parity was checked directly against `origin/legacy/artipub` at `c67d6006`, including `src/components/article-editor.tsx`, `publishing-dashboard.tsx`, `layout/*`, `frontend/src/pages/ArticleList`, and `PlatformList`. Owner acceptance of the screenshots remains pending. These screenshots and deployment checks are historical evidence for `39fde05b`, not verification of `64d6d3f` or later external flows.

## ArtiPub lineage and archive status

`crawlab-team/artipub` was transferred and renamed to
[`onsager-ai/kirzner`](https://github.com/onsager-ai/kirzner); the former URL
redirects there (HTTP 301). There is no separate primary ArtiPub repository to
archive. The standalone [`tikazyq/artipub`](https://github.com/tikazyq/artipub)
repository received continuation pointer commit
`361d2f97486b29fd4fc89cbfceb36bb3c53b514a` on `master`:
“This project continues as Kirzner: https://github.com/onsager-ai/kirzner”.
The archive action is complete.

Per the owner's 2026-12-01 decision, leave `legacy/artipub`, `extensions`, the
[`artipub-legacy-final` tag][legacy-tag], legacy npm packages (`artipub`,
`artipub-backend`, `artipub-frontend`), and Docker Hub images untouched. Do not
recommend retiring, editing, or deleting `legacy/artipub`.

[#219]: https://github.com/onsager-ai/kirzner/pull/219
[#220]: https://github.com/onsager-ai/kirzner/pull/220
[#221]: https://github.com/onsager-ai/kirzner/pull/221
[#222]: https://github.com/onsager-ai/kirzner/pull/222
[#223]: https://github.com/onsager-ai/kirzner/pull/223
[#224]: https://github.com/onsager-ai/kirzner/pull/224
[#225]: https://github.com/onsager-ai/kirzner/pull/225
[#227]: https://github.com/onsager-ai/kirzner/pull/227
[#229]: https://github.com/onsager-ai/kirzner/pull/229
[#234]: https://github.com/onsager-ai/kirzner/pull/234
[#235]: https://github.com/onsager-ai/kirzner/pull/235
[#245]: https://github.com/onsager-ai/kirzner/pull/245
[#246]: https://github.com/onsager-ai/kirzner/pull/246
[#247]: https://github.com/onsager-ai/kirzner/pull/247
[#248]: https://github.com/onsager-ai/kirzner/pull/248
[#249]: https://github.com/onsager-ai/kirzner/pull/249
[#251]: https://github.com/onsager-ai/kirzner/pull/251
[#252]: https://github.com/onsager-ai/kirzner/pull/252
[#238]: https://github.com/onsager-ai/kirzner/pull/238
[legacy-tag]: https://github.com/onsager-ai/kirzner/tree/artipub-legacy-final
