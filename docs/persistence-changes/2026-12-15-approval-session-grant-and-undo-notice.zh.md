---
description: "记录持久化类型更改及其兼容性确认。"
kind: persistence-change
---

# 2026-12-15-approval-session-grant-and-undo-notice

[English](2026-12-15-approval-session-grant-and-undo-notice.md) | 中文

## 概述

为 `approval/decided` 添加可选字段 `sessionGrant`（`created` 或 `used`），并添加消息来源 `workspace-undo`，其通知告诉智能体用户撤销了文件工具的编辑。

## 目录

- [声明](#declaration)
- [兼容性](#compatibility)
- [验证](#verification)
- [开发备注](#dev-note)

<a id="declaration"></a>
## 声明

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
## 兼容性

已有记录仍然有效：它们不含这两项新增内容，没有 `sessionGrant` 的决定就是一次性决定。同一格式的旧读取方可以接受新记录：现有 Session 校验不限制 `approval/decided` 的字段或消息来源种类，审批投影不折叠这两者，消费方对未知来源种类走默认分支。`outcome` 仍只有四个取值，因此创建或使用会话授权的决定读作 `allowed-once`。授权从不从日志恢复，所以无论新旧读取方都不能把记录变成权限。

<a id="verification"></a>
## 验证

node node_modules/vitest/vitest.mjs run packages/interaction/user-approval packages/deliverables/workspace-changes packages/core/session packages/session/session-persistence-jsonl：全部测试通过，包括只审计而不恢复的授权，以及撤销通知。

<a id="dev-note"></a>
## 开发备注

无。
