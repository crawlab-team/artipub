# Validation record

## Supervised publishing validation

### Verified in CI (synthetic)

The `local-mvp` GitHub Actions job verifies the Rust CLI and HTTP
`/api/workspace` integration tests in `tests/publish_handoff.rs`. Coverage
includes deterministic Zhihu and WeChat Official Account packaging, WeChat safe
HTML rendering, `supervised-draft.json` contracts, `populated_conflict`
overwrite refusal, read-back digest mismatch rejection, the `unknown`
reconciliation barrier, proposal-revision version invalidation, and zero
public `Action`s created by draft states. CI also runs the frontend
TypeScript/Vite build and `frontend/tests/journey.mjs`.

### Unverified (not automated in browser / owner-gated live)

Interactive browser-clicking of `SupervisedDraftPanel` forms is not automated.
Live behavior on real Zhihu and WeChat Official Account editors remains
unverified, including Zhihu DOM and autosave behavior, WeChat Draft Box
persistence, cover and inline image upload, admin QR verification, and real
account outcomes. A live check requires prior explicit owner approval naming
the exact steps and target account. It remains draft-only: do not click Publish
or Schedule, and do not treat a draft URL as public confirmation.

### Draft-Only Live Check Runbook

Use this runbook only after the owner has approved the exact steps and target
account. Keep Kirzner's package and checklist open, and use the owner's own
visible, logged-in browser session. Never use Patchright, stealth tooling,
browser automation, exported cookies, or stored credentials for a live platform check.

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
