---
description: "在智能体的工具调用打开 .env、密钥或凭据文件之前询问用户的防护插件，供选择、配置或调试它的用户和维护者参考。"
kind: "package-reference"
---

# @deepseek-ai/dsh-secret-file-guard

[English](README.md) | 中文

## 概述

本包防止密码和 API 密钥在不知不觉中传给 AI 模型。沙箱限制智能体写入的位置，但不限制读取，因此没有此防护时，读取 `.env` 会静默执行，内容随即进入对话。启用后，调用运行前会出现写明文件名的审批卡片，拒绝即可让内容留在本机。`dsh` 基础组合包默认启用它。完全访问会关闭所有提示，包括本提示。

## 目录

- [使用本包](#use-this-package)
- [理解实现](#understand-the-implementation)
- [延伸阅读](#further-exploration)
- [模型体验](#model-experience)
- [已知限制与延期工作](#known-limitations-and-deferred-work)
- [开发备注](#dev-note)

-----

<a id="use-this-package"></a>
## 使用本包

基础组合包以默认配置挂载此防护，无需设置。每次批准只覆盖一次调用。profile 补丁可以替换任意列表；默认值见 [`src/index.ts`](src/index.ts)。

| 字段 | 默认值 | 含义 |
|---|---|---|
| `files` | `.env`、`.env.*`、私钥、包管理器和 Git 凭据 | 需要批准的文件名 |
| `directories` | `.ssh`、`.aws`、`.gnupg` | 全部内容都需要批准的目录 |
| `allow` | `.env.example` 等、`*.pub` | 从不需要批准的文件名 |
| `pathArguments` | `path`、`file`、`uri` 等 | 携带路径的工具参数 |
| `commandArguments` | `command`、`cmd`、`script`、`terminal_send.text` | 携带 shell 文本的工具参数 |
| `globArguments` | `include` | 筛选内容搜索所读文件的工具参数 |

名称不区分大小写，`*` 匹配任意长度的字符。参数名适用于所有工具，包括 MCP 工具；`tool.argument` 只适用于一个工具。

| 会话 | 结果 |
|---|---|
| 只读、工作区写入 | 出现审批卡片 |
| 完全访问 | 调用直接运行，不提示 |
| 没有可作答的界面，例如 `headless` | 调用被拒绝 |

-----

<a id="understand-the-implementation"></a>
## 理解实现

<details>
<summary>实现细节——点击展开</summary>

此防护监听 `tools/pre-execute`，先让后续监听器决定，再在参数指向机密文件时把允许的调用改为 `ask`。之后由工具流水线负责审批请求、审计事件和拒绝文本。没有智能体的调用直接放行，因为其结果不会到达模型。

[`src/match.ts`](src/match.ts) 中的匹配只看文本，从不打开文件。路径按完整片段匹配，并先去掉 Windows 会忽略的结尾句点和流后缀。命令会拆成单词；含括号的单词视为代码，只匹配 `.env` 这类固定名称，因此内联脚本中的 `item.key` 不会触发提示。搜索筛选条件只要可能选中隐藏的 `.env` 就会触发，因为 ripgrep 会跳过隐藏文件，除非筛选条件选中它们。[`src/locales.ts`](src/locales.ts) 保存各界面语言的提示文本。

</details>

-----

<a id="further-exploration"></a>
## 延伸阅读

以下页面介绍此防护所在的流水线。

- [工具子系统参考](../../../docs/subsystems/tools.zh.md) — `tools/pre-execute` 瀑布流和 `ask` 决策。
- [审批服务](../../interaction/user-approval/README.zh.md) — 提示如何被回答、拒绝或记录。
- [防护组导航](../README.zh.md) — 同组的其他防护。

-----

<a id="model-experience"></a>
## 模型体验

### 被拒绝的调用

#### 模型看到什么

在调用指向机密文件之前没有任何变化。被拒绝的调用返回工具流水线的标准错误，而不是文件内容。

##### 被拒绝调用的结果

```markdown
Error: the user rejected tool "<toolName>"
```

#### Token 影响

每次被拒绝的调用产生一条简短的错误结果；不增加 schema 或提示文本。

#### KV Cache 影响

仅追加；结果位于可复用的请求前缀之后。

## 已知限制与延期工作

<a id="known-limitations-and-deferred-work"></a>

- **不是安全边界** — 自行打开文件的脚本、保存路径的变量、改名的副本或链接都无法识别。此防护阻止普通读取，而不是蓄意绕过的程序。
- **大范围搜索仍可能匹配密钥文件** — 对目录的内容搜索会直接读取 `server.pem` 等非隐藏文件，不会提示；`.env` 等隐藏文件会被跳过。
- **提到文件名就会触发** — 只写出 `.env` 的命令也会提示，例如把它加入 `.gitignore`。
- **不记住答案** — 每次指向机密文件的调用都会重新询问。

<a id="dev-note"></a>
### 开发备注

<details>
<summary>维护者的工作上下文——点击展开</summary>

无。

</details>
