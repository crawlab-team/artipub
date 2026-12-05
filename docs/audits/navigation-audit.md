# Navigation audit

At widths up to 720 px, drilled-down pages show an explicit link to their parent route and top-level pages show no back button. Above 720 px, drilled-down pages show clickable breadcrumbs at every level and no back button. The audit covers 390 px mobile, 728 px desktop boundary, and 1280 px desktop states, including redirect aliases and query states. Shared tokens and the z-index ladder are vendored from `onsager-ai/onsager@01cdf01ad8d23539bb5f52524b4973e7d19d3979`.

The baseline source is frozen at `a6fb14e43f1c52cac1c0c888a596a618c9b82621`. Synthetic baseline screenshots at 390 px and 1280 px were captured against a disposable `a6fb14e4` workspace. Fixed-branch cells below describe the branch implementation and its `browser-journey` assertions; the actual CI run URL and status are tracked on the PR.

Kirzner uses small local components and styles mapped to the pinned shared tokens, including the shared tabbar, menu, popover, topbar, and toast z-index ladder.

The four failing baseline navigation states addressed here are the found article, missing article, matching experiment, and matching handoff detail. The missing article had an always-visible back link without a desktop breadcrumb; the other three had no parent navigation.

| Route / State | Level | Baseline Back (390 px / 1280 px) | Baseline Breadcrumb (1280 px) | Baseline Pass/Fail (390 px / 1280 px) | Baseline Mobile Controls Inline/Folded (390 px) | Branch Back & Breadcrumb | Branch Mobile Controls Inline/Folded (390 px) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `/` | Top-level | None / None | None | Pass / Pass | Fail — exception filters take a separate row | None / None | Inline or folded in the heading |
| `/articles` | Top-level | None / None | None | Pass / Pass | Fail — article filters occupy a standalone row | None / None | Filters folded in the heading |
| `/campaigns` | Top-level | None / None | None | Pass / Pass | Fail — campaign selector, post tabs, and channel picker use separate rows | None / None | Campaign selector, post tabs, channel picker, and copy-view toggle folded inline |
| `/monitoring` | Top-level | None / None | None | Pass / Pass | Fail — series legend and panel switch use separate rows | None / None | Series legend and panel selection folded inline |
| `/credentials` | Top-level | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/brief` | Top-level | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/opportunities` | Top-level | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/experiments` bare | Top-level | None / None | None | Pass / Pass | Fail — experiment selector takes a separate row | None / None | Experiment selector folded inline |
| `/handoffs` bare | Top-level | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/results` | Top-level | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/platforms` | Top-level | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/settings` | Top-level | None / None | None | Pass (form field: "Enabled channels" is a multi-select settings form input inside a form panel, not a page filter or action bar) | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/articles/new` → `/articles` | Redirect | None / None | None | Pass / Pass | Fail — article filters occupy a standalone row | None / None | Filters folded in the heading |
| `/publishing` → `/` | Redirect | None / None | None | Pass / Pass | Fail — exception filters take a separate row | None / None | Inline or folded in the heading |
| `/articles/<id>` found | Drilled-down | None / None | None | Fail / Fail | Fail — article filters occupy a standalone row | Parent link (390 px) / clickable breadcrumb (1280 px) | Article filters folded in the heading |
| `/articles/nonexistent-id` | Drilled-down | Parent link / Parent link | None | Pass / Fail | Pass — no filter row is rendered for the missing item | Parent link (390 px) / clickable breadcrumb (1280 px) | No filter row is rendered for the missing item |
| `/experiments` unknown `?experiment=` | Top-level fallback | None / None | None | Pass / Pass | Fail — experiment selector takes a separate row | None / None | Experiment selector folded inline |
| `/experiments?experiment=<id>` matching | Drilled-down | None / None | None | Fail / Fail | Fail — experiment selector takes a separate row | Parent link (390 px) / clickable breadcrumb (1280 px) | Experiment selector folded inline |
| `/handoffs` unknown `?attempt=` | Top-level fallback | None / None | None | Pass / Pass | Pass — no standalone filter/action row | None / None | No standalone filter/action row |
| `/handoffs?attempt=<id>` matching | Drilled-down | None / None | None | Fail / Fail | Pass — no standalone filter/action row | Parent link (390 px) / clickable breadcrumb (1280 px) | No standalone filter/action row |

A drilled-down baseline state fails when it lacks the required mobile parent link or desktop clickable breadcrumbs. Baseline pass/fail values describe the frozen source; fixed-branch cells describe implementation behavior and CI assertions, not a claim that CI has passed.
