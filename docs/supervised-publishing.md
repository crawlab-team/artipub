# Supervised multi-platform publishing

**Status:** Architecture decision for Phases 1 and 2. This extends the existing local
manual publication handoff; it does not authorize remote publication.

## Decision and safety boundary

The Exception queue and Article radar record owner draft choices with
`review_draft` on `POST /api/workspace`. Each choice references the original
publication attempt and its current evidence event. An approval, hold, or
change request appends a decision to the verified attempt. A read-back request
keeps the outcome Unknown until the executor records evidence with
`reconcile_draft`. Publication still requires a separate live URL receipt.

Phase 1 prepares and verifies remote drafts under direct operator supervision.
Kirzner never makes content public, clicks Publish or Schedule, or schedules a
post. `confirmed_public` is recorded only after the operator manually submits
the post and supplies its live HTTPS URL, consistent with the existing
`publish record` contract.

The operator controls their own visible, logged-in browser. The implementation
must not use Patchright, stealth scripts, automation-suppression flags,
exported cookies or session state, stored platform credentials, or QR, SMS, or
CAPTCHA bypass. Login, challenges, draft submission, and final publication
remain operator actions.

`dreammis/social-auto-upload` is a behavioral and design reference only and is
never a runtime dependency. Reusing any of its formatting code requires an
explicit MIT and third-party notice review and an update to
`THIRD_PARTY_NOTICES.md` before reuse.

CI verifies the Rust CLI and HTTP `/api/workspace` integration tests in
`tests/publish_handoff.rs`, plus the frontend TypeScript/Vite build and
`frontend/tests/journey.mjs`. Interactive browser-clicking of
`SupervisedDraftPanel` forms and live behavior on real Zhihu or WeChat Official
Account editors remain unverified. A live supervised check requires prior
explicit owner approval naming the exact steps and target account. It must stay
draft-only, with zero Publish or Schedule clicks and no Patchright, stealth
tooling, exported cookies, or stored credentials.

## Lifecycle

Each lifecycle record is tied to one `publish_package` attempt, approved
proposal version, platform, and deterministic package digest.

| State | Meaning |
| --- | --- |
| `prepared_in_editor` | Content and assets were prepared in the visible editor for this approved proposal version and package digest. This does not prove that a remote draft persisted. |
| `verified_draft` | Read-back confirms a persisted remote draft matching the prepared content/digest and a remote draft identifier. This is separate from publication. |
| `confirmed_public` | The operator records completion of manual browser submission with an explicit live HTTPS URL. It is not inferred from editor state or draft read-back. |
| `unknown` | An editor or read-back result is ambiguous. Stop and reconcile with the operator; never retry blindly. |

Proposal edits preserve prior decisions, package attempts, and lifecycle
history, but invalidate prior preparation and verification for the current
execution. A current transition requires approval of the current proposal
version, as preparation already does. Every state records its version and
package digest so historical evidence remains attributable.

If the editor or remote draft contains populated content that does not match
the package, refuse to overwrite it and require operator action. Kirzner owns
deterministic normalization, packaging, manifests, state records, and the
read-back contract. The external operator and visible browser own the login
session, challenges, and final publish action.

## Storage and interfaces

Keep lifecycle data on the existing `Attempt` with `kind = "publish_package"`
and its `publish_package` reference (`article_id` or `video_id`, `platform`, `digest`). Add
an optional, append-only lifecycle history to that record, containing state,
proposal version, package digest, timestamp, and only the evidence appropriate
to the state (for example, editor-preparation evidence, remote draft ID and
read-back match, or operator-supplied public URL). Optional operator text uses
the event's `note` field. Preserve older serialized
workspace documents with an absent history default. Do not add a second draft
or publication table: SQLite currently stores the aggregate in
`business_workspaces`; the same JSON aggregate and migration-free field
extension should be used by any PostgreSQL store. Keep the existing action as
the business record created by `confirmed_public`, linked through
`publish_attempt_id`.

The current CLI exposes `article import`, `publish package`, and
`publish record`. Extend it with explicit transitions, for example:

```text
kirzner publish prepare --attempt <id> --version <n> --package-digest <sha256> \
  --overwrite-check <empty|matching_digest|populated_conflict> \
  --evidence-kind <synthetic|operator_live> --evidence <text>
kirzner publish verify-draft --attempt <id> --version <n> --package-digest <sha256> \
  --draft-id <id> [--draft-url <https-url>] --readback-digest <sha256> --evidence-kind <synthetic|operator_live>
kirzner publish unknown --attempt <id> --version <n> --package-digest <sha256> \
  --evidence-kind <synthetic|operator_live> --reason <text>
kirzner publish reconcile-draft --attempt <id> --evidence-kind <synthetic|operator_live> \
  --note <text> --readback-evidence <text>
kirzner publish record --experiment <id> --version <n> --package-digest <sha256> --url <https-url>
```

`prepare`, `verify-draft`, and `unknown` validate attempt/version/digest
and current approval. `prepare` requires an explicit overwrite check and
refuses `populated_conflict`; `verify-draft` requires matching read-back
digest and a draft ID. `unknown` blocks further preparation or verification
until `reconcile-draft` records an operator note and read-back evidence. These
events are append-only on the package attempt, and identical CLI or workspace
API mutations are idempotent. The HTTP API accepts the same transitions as
`type: "prepare_draft"`, `"verify_draft"`, `"unknown_draft"`, and
`"reconcile_draft"` workspace mutations. `record` remains
operator-supplied HTTPS evidence; it must not imply that Kirzner visited or
verified the URL. An ambiguous transition enters `unknown`; resolution requires
explicit operator reconciliation before preparation can continue.

The local HTTP/UI should expose the same four transitions on the existing
experiment/publish-attempt view. Show version, platform, digest, and lifecycle
history; provide operator controls to record preparation, draft read-back,
unknown outcome, and public URL. The server enforces the same checks as the CLI.
Keep the existing manual package/checklist and recording flow available for
other platforms; no duplicate workspace or publication record is introduced.

## Platform contracts and priority

**Zhihu first.** Upgrade the existing `zhihu` adapter and its
`https://zhuanlan.zhihu.com/write` handoff. Prepare content, observe autosave,
refuse populated non-matching content, then read back and verify draft URL/ID,
title, and content digest. Scheduling is out of scope. Existing topic
suggestions and manual cover selection remain operator choices.

Zhihu packages include a deterministic `supervised-draft.json` contract with
the editor URL, proposal version, expected title, lifecycle states, browser
boundary, overwrite policy, and read-back checks. Its `package_digest` is the
canonical digest of `manifest.json`, `article.md`, `checklist.md`, and assets;
the contract file is excluded from that digest because it contains the digest
itself. Other platform packages keep their existing file set. The Zhihu
checklist guides the operator through conflict detection, preparation,
read-back verification or unknown-outcome reconciliation, and separate
operator-only public confirmation.

**WeChat Official Account second.** Add a `wechat_oa` adapter for
WeChat-compatible HTML and inline styling plus a cover/image asset manifest.
Specify supervised draft preparation and read-back evidence. Live editor
autosave persistence is unverified until owner-approved live proof. Admin QR
login and Publish remain fully operator-controlled.

## Phase 2: WeChat Channels (video-only)

`wechat_channels` packages local MP4 or MOV files for supervised drafts in
the [WeChat Channels editor](https://channels.weixin.qq.com/platform/post/create).
Approve the experiment proposal first, then run:

```sh
kirzner publish video-package --experiment experiment-1 --version 1 \
  --platform wechat_channels --video clip.mp4 --title "Product walkthrough" \
  --description "A short demo" --tags "demo, walkthrough" --cover cover.png --out packages
```

The command prints the attempt ID, package digest, and output directory.
Packaging checks the MP4/MOV file-type box and caps video size at 2 GiB.
The editor validates codec, bitrate, and duration during upload. The bundle
contains the video file name, size, and SHA-256 in `manifest.json`, the
optional cover (JPEG, PNG, or WebP signature, up to 10 MiB), and the
supervised draft contract and checklist. Keep the original video for the editor. The
video ID is derived from the video SHA-256. Use a separate output root
when packaging changed metadata or a new proposal version for the same video.
Image notes and Markdown article packages are outside this target's scope.
`GET /api/platforms` defaults to article targets. Request
`?content_kind=video` for WeChat Channels or `?content_kind=all` for the full catalog.

In the visible browser, the operator selects the local video and optional
cover, checks the editor for conflicting content, and records preparation.
Use the explicit **Save Draft** action, reopen the draft, and verify the
draft ID, metadata, playable video and supplied cover. Record ambiguity with
`publish unknown`. Live persistence remains unverified pending an
owner-approved check. The package performs no external uploads, uses no
stealth tooling or exported cookies, and cannot publish or schedule a post.
Only the operator can click Publish and supply a public URL to `publish record`.
Recording a WeChat Channels public URL requires `verified_draft` for that package.

## Verification and scope cut

The verified CI coverage is recorded in [validation.md](validation.md).
Interactive browser-clicking and live platform behavior remain unverified;
report any owner-approved live check separately with its exact account and
steps.

The validation boundary and draft-only owner-approved live check runbook are
maintained in [validation.md](validation.md).

If the schedule requires a cut, deliver Zhihu end to end first, then WeChat OA.
This keeps Milestones 2–4 independently shippable by 2026-12-06.
