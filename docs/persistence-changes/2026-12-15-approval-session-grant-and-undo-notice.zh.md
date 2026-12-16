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
## 兼容性

已有记录仍然有效：它们不含这两项新增内容，没有 `sessionGrant` 的决定就是一次性决定。同一格式的旧读取方可以接受新记录：现有 Session 校验不限制 `approval/decided` 的字段或消息来源种类，审批投影不折叠这两者，消费方对未知来源种类走默认分支。`outcome` 仍只有四个取值，因此创建或使用会话授权的决定读作 `allowed-once`。授权从不从日志恢复，所以无论新旧读取方都不能把记录变成权限。

<a id="verification"></a>
## 验证

node node_modules/vitest/vitest.mjs run packages/interaction/user-approval packages/deliverables/workspace-changes packages/core/session packages/session/session-persistence-jsonl：全部测试通过，包括只审计而不恢复的授权，以及撤销通知。

<a id="dev-note"></a>
## 开发备注

无。
