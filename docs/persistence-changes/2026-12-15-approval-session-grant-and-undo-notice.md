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
    previous: "2026-11-25-latest-reminder-source"
    after: "67bf980232b9f14b2dba5dd2aa0124eb1742aa768931f4992a97eea0ae72dae5"
    decision: same-version
  - root: "event:approval/decided"
    previous: "2026-09-11-initial"
    after: "67b5057eb6b70f42907204a8d6fe36e2fa548a2962d7e00109ec22a01fd277c3"
    decision: same-version
  - root: "event:developer/message"
    previous: "2026-11-25-latest-reminder-source"
    after: "9476f12909f1caab5507732aaad9768578e80ea3947889a5fed90c3cec1b69a3"
    decision: same-version
  - root: "event:session/title-llm-request"
    previous: "2026-11-25-latest-reminder-source"
    after: "38889a792b0948ac8da96160c1167e2e859dc5c0d8fbe6e54d90fbc11daa15b2"
    decision: same-version
  - root: "event:user/message"
    previous: "2026-11-25-latest-reminder-source"
    after: "7af9fc1050e8620162c2828353fa0f2cabb75b184d1a110a0f7c64403ab524e7"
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
