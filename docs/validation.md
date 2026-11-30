# Validation record

## Supervised publishing validation

### Verified in CI (synthetic)

The `local-mvp` GitHub Actions job runs the following checks against synthetic
data and loopback services:

- Rust state-machine and invariant tests, including the separation between
  draft lifecycle events and public `Action` records.
- Deterministic Zhihu and WeChat Official Account package, HTML, and contract
  tests.
- HTTP workspace mutation round-trips for draft preparation, verification,
  unknown outcomes, and reconciliation.
- Playwright browser end-to-end coverage against the Kirzner UI and a Node
  loopback mock editor. It checks overwrite refusal, matching and mismatching
  read-back, SQLite persistence after reload, WeChat unknown-outcome
  reconciliation, stale proposal protection, and zero public `Action`s.

These checks demonstrate the implemented state transitions and deterministic
package contract. They do not demonstrate behavior in either platform's live
editor.

### Unverified live (owner-gated)

The following remain unverified: live Zhihu editor DOM and autosave behavior,
live WeChat Official Account Draft Box persistence, image upload, admin QR
verification, and outcomes on a real platform account. A live check requires
prior owner approval naming the exact steps and target account. Any approved
check remains draft-only: do not click Publish or Schedule, and do not treat a
draft URL as public confirmation.

### Draft-Only Live Check Runbook

Use this runbook only after the owner has approved the exact steps and target
account. Keep Kirzner's package and checklist open, and use the owner's own
visible, logged-in browser session. Never use browser automation, exported
cookies, or stored credentials for a live platform check.

**Zhihu**

1. Open the approved account's normal Zhihu article editor and inspect the
   editor before entering content. If it contains unrelated content, stop and
   do not overwrite it.
2. Enter the packaged title and content manually. Save or allow the editor's
   normal autosave behavior; do not click Publish or Schedule.
3. Leave and reopen the draft through Zhihu's normal draft interface. Confirm
   the title, normalized content, and draft identity. If persistence or content
   is ambiguous, record an unknown outcome and reconcile before retrying.
4. Record `prepared_in_editor` and, only after successful read-back, record
   `verified_draft` with the observed draft ID/URL and matching package digest.
   Stop with the article still unpublished.

**WeChat Official Account**

1. Open the approved account's normal Official Account editor. Complete any
   admin QR verification yourself. Inspect the editor before entering content;
   stop if it contains unrelated material.
2. Enter the packaged title, summary, and content manually, and upload only the
   approved images. Explicitly save the draft; do not click Publish or
   Schedule.
3. Open Draft Box and read the saved entry back. Confirm title, summary,
   content, images, and draft identity. If the entry is absent or ambiguous,
   record an unknown outcome and reconcile before retrying.
4. Record `prepared_in_editor` and, only after successful Draft Box read-back,
   record `verified_draft` with the observed draft ID/URL and matching package
   digest. Stop with the article still unpublished.
