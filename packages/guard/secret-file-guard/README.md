---
description: "Guard that asks the user before an agent's tool call opens a .env, key, or credential file, for users and maintainers choosing, configuring, or debugging it."
kind: "package-reference"
---

# @deepseek-ai/dsh-secret-file-guard

English | [中文](README.zh.md)

## Summary

This package keeps passwords and API keys from reaching the AI model unnoticed. The sandbox limits where an agent writes, not what it reads, so without this guard a `.env` read runs silently and its content enters the conversation. With it, you see an approval card naming the file before the call runs, and refusing keeps the content on your machine. The `dsh` base bundle enables it. Full access turns every prompt off, this one included.

## Table of Contents

- [Use this package](#use-this-package)
- [Understand the implementation](#understand-the-implementation)
- [Further Exploration](#further-exploration)
- [Model Experience](#model-experience)
- [Known Limitations and Deferred Work](#known-limitations-and-deferred-work)
- [Dev Note](#dev-note)

-----

<a id="use-this-package"></a>
## Use this package

The base bundle mounts the guard with defaults, so there is nothing to set up. Each approval covers one call. A profile patch can replace any list; the generated defaults are in [`src/index.ts`](src/index.ts).

| Field | Default | Meaning |
|---|---|---|
| `files` | `.env`, `.env.*`, private keys, package-manager and Git credentials | File names that need approval |
| `directories` | `.ssh`, `.aws`, `.gnupg` | Directories whose whole content needs approval |
| `allow` | `.env.example` and similar, `*.pub` | File names that never need approval |
| `pathArguments` | `path`, `file`, `uri`, and similar | Tool arguments that carry paths |
| `commandArguments` | `command`, `cmd`, `script`, `terminal_send.text` | Tool arguments that carry shell text |
| `globArguments` | `include` | Tool arguments that filter which files a content search reads |

Names ignore case, and `*` matches any run of characters. An argument name applies to every tool, MCP tools included; `tool.argument` limits it to one tool.

| Session | What happens |
|---|---|
| Read only, Workspace write | The approval card appears |
| Full access | The call runs without a prompt |
| No interface to answer, such as `headless` | The call is refused |

-----

<a id="understand-the-implementation"></a>
## Understand the implementation

<details>
<summary>Implementation internals — click to expand</summary>

The guard listens on `tools/pre-execute`, lets later listeners decide first, and turns an allowed call into `ask` when an argument names a secret. The tool pipeline then owns the approval request, its audit events, and the refusal text. Calls without an agent pass through because their results reach no model.

Matching in [`src/match.ts`](src/match.ts) is lexical and never opens a file. Paths match on whole segments after removing the trailing dots and stream suffixes that Windows ignores. Commands are split into words; a word containing brackets is treated as code, where only fixed names such as `.env` count, so `item.key` in an inline script does not prompt. A search filter counts when it could select a hidden `.env`, because ripgrep skips hidden files unless a filter selects them. [`src/locales.ts`](src/locales.ts) holds the prompt in each interface language.

</details>

-----

<a id="further-exploration"></a>
## Further Exploration

Read these pages for the pipeline around the guard.

- [Tools subsystem reference](../../../docs/subsystems/tools.md) — the `tools/pre-execute` waterfall and the `ask` decision.
- [Approval service](../../interaction/user-approval/README.md) — how a prompt is answered, refused, or recorded.
- [Guard group map](../README.md) — the sibling guards.

-----

<a id="model-experience"></a>
## Model Experience

### Refused call

#### What the model sees

Nothing changes until a call names a secret file. A refused call returns the tool pipeline's standard error instead of the file content.

##### Refused call result

```markdown
Error: the user rejected tool "<toolName>"
```

#### Token effect

One short error result per refused call; no schema or prompt text is added.

#### KV Cache effect

Append-only; the result follows the reusable request prefix.

## Known Limitations and Deferred Work

<a id="known-limitations-and-deferred-work"></a>

- **Not a security boundary** — a script that opens the file itself, a variable holding the path, a renamed copy, or a link is not recognized. The guard stops ordinary reads, not a determined program.
- **Broad searches can still match key files** — a content search over a directory reads non-hidden files such as `server.pem` without a prompt; hidden files such as `.env` are skipped.
- **Mentioning a file is enough** — a command that only names `.env`, such as adding it to `.gitignore`, also prompts.
- **No remembered answer** — every call that names a secret file asks again.

<a id="dev-note"></a>
### Dev Note

<details>
<summary>Working context for maintainers — click to expand</summary>

None.

</details>
