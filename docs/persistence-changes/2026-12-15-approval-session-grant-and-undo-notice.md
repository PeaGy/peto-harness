---
description: "Records a persistence type transition and its compatibility acknowledgement."
kind: persistence-change
---

# 2026-12-15-approval-session-grant-and-undo-notice

English | [中文](2026-12-15-approval-session-grant-and-undo-notice.zh.md)

## Summary

Adds the optional `sessionGrant` field (`created` or `used`) to `approval/decided`, and the `workspace-undo` message source, whose notice tells the agent that the user undid file-tool edits.

## Table of Contents

- [Declaration](#declaration)
- [Compatibility](#compatibility)
- [Verification](#verification)
- [Dev Note](#dev-note)

<a id="declaration"></a>
## Declaration

```yaml persistence-change
schemaVersion: 1
id: 2026-12-15-approval-session-grant-and-undo-notice
baseline: false
changes:
  - root: "event:agent/inbox/spliced"
    previous: "2026-12-16-browser-screenshot-css-viewport"
    after: "b939b57986ff7f83a6707ec61864b0b26229f01fd99d7ed9249d8c6e29c5e4c0"
    decision: same-version
  - root: "event:approval/decided"
    previous: "2026-09-11-initial"
    after: "67b5057eb6b70f42907204a8d6fe36e2fa548a2962d7e00109ec22a01fd277c3"
    decision: same-version
  - root: "event:developer/message"
    previous: "2026-12-16-browser-screenshot-css-viewport"
    after: "0473eb9a34d22e01bdd3f0584cb4b9f2938b87542c6f0e95bd736ff235cafa06"
    decision: same-version
  - root: "event:session/title-llm-request"
    previous: "2026-12-16-browser-screenshot-css-viewport"
    after: "3c9f35f4ec7d93c66d41f1fd950d3cd3c3b0b902a14c7b2a0f24a62fd451e4bc"
    decision: same-version
  - root: "event:user/message"
    previous: "2026-12-16-browser-screenshot-css-viewport"
    after: "593176f89e978c8d0ec940b0db5d5214bca7067d415814e7f63a3ee7b6d59357"
    decision: same-version
```

<a id="compatibility"></a>
## Compatibility

Existing records stay valid: both additions are absent from them, and a decision without `sessionGrant` is a one-shot decision. Older readers of the same format accept new records: the current Session validation does not restrict `approval/decided` fields or message source kinds, the approval projection folds neither, and consumers fall through unknown source kinds. `outcome` keeps its four values, so a decision that created or used a session grant reads as `allowed-once`. Grants are never restored from the log, so an older or newer reader cannot turn a record into permission.

<a id="verification"></a>
## Verification

node node_modules/vitest/vitest.mjs run packages/interaction/user-approval packages/deliverables/workspace-changes packages/core/session packages/session/session-persistence-jsonl: all tests passed, including grants that are audited but not restored, and the undo notice.

<a id="dev-note"></a>
## Dev Note

None.
