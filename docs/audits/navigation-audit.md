# Navigation audit

At widths up to 760 px, drilled-down pages show an explicit link to their parent route and top-level pages show no back button. Above 760 px, drilled-down pages show clickable breadcrumbs at every level and no back button. At 390 px and 1280 px, respectively, all 12 top-level screens were included in the requested browser assertions; redirect aliases and query states are listed below.

The baseline source is frozen at `a6fb14e43f1c52cac1c0c888a596a618c9b82621`. Chromium and the installed application binary were present, but that binary returned `Build the frontend with npm --prefix frontend run build` for every page because it has no bundled frontend. Local builds are disallowed, so a clean baseline could not be captured. The invalid error-page images were discarded. Baseline behavior below is recorded from the source at that commit, not screenshot-verified. Fixed-branch statuses describe the implementation and CI journey assertions; browser verification remains pending CI.

The four failing baseline states addressed here are the found article, missing article, matching experiment, and matching handoff detail. The missing article had an always-visible back link without a desktop breadcrumb; the other three had no parent navigation.

| Route / State | Level | Baseline (`a6fb14e4`) Back (390 px) | Baseline Back (1280 px) | Baseline Breadcrumb (1280 px) | Baseline Status (390 px / 1280 px) | Fixed Branch Status (390 px / 1280 px) |
| --- | --- | --- | --- | --- | --- | --- |
| `/` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/articles` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/campaigns` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/monitoring` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/credentials` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/brief` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/opportunities` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/experiments` bare | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/handoffs` bare | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/results` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/platforms` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/settings` | Top-level | None | None | None | Pass / Pass | Pass / Pass |
| `/articles/new` → `/articles` | Redirect | None | None | None | Pass / Pass | Pass / Pass |
| `/publishing` → `/` | Redirect | None | None | None | Pass / Pass | Pass / Pass |
| `/articles/<id>` found | Drilled-down | None | None | None | Fail / Fail | Pass / Pass |
| `/articles/nonexistent-id` | Drilled-down | Parent link visible | Parent link visible | None | Fail / Fail | Pass / Pass |
| `/experiments` unknown `?experiment=` | Top-level fallback | None | None | None | Pass / Pass | Pass / Pass |
| `/experiments?experiment=<id>` matching | Drilled-down | None | None | None | Fail / Fail | Pass / Pass |
| `/handoffs` unknown `?attempt=` | Top-level fallback | None | None | None | Pass / Pass | Pass / Pass |
| `/handoffs?attempt=<id>` matching | Drilled-down | None | None | None | Fail / Fail | Pass / Pass |

The baseline status for a drilled-down state is failing when it lacks the required mobile parent link or desktop clickable breadcrumbs. The fixed-branch entries describe expected behavior from the implementation; CI browser results have not yet been observed.
