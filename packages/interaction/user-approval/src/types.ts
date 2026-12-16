/**
 * Wire-safe approval identifiers and outcome vocabulary, free of
 * cordis/service imports so browser type chains can
 * consume them without loading this package's Context augmentation.
 * @module @deepseek-ai/dsh-user-approval/types
 */

import type { Branded } from '@deepseek-ai/dsh-brand'
import type { Scoped } from '@deepseek-ai/dsh-scope'
import type { Agent } from '@deepseek-ai/dsh-agent/types'
import type { ToolCallId } from '@deepseek-ai/dsh-llm/types'

/**
 * Pairs one `approval/asked` audit event with its `approval/decided`.
 * Service-issued (one fresh id per {@link ApprovalService.request} call).
 */
export type ApprovalRequestId = Branded<'ApprovalRequestId'>

/**
 * Brand a string as an {@link ApprovalRequestId}.
 * @param id - the raw id string to brand.
 * @returns the same string carrying the brand.
 */
export function ApprovalRequestId(id: string): ApprovalRequestId {
  return id as ApprovalRequestId
}

/**
 * Closed approval outcomes: a one-shot grant, explicit rejection, withdrawn
 * request, or unavailable answerer. Callers fail closed on `unavailable`.
 */
export type ApprovalOutcome = 'allowed-once' | 'rejected' | 'cancelled' | 'unavailable'

/**
 * What an answerer may return. `allowed-session` allows the request and every later request of the same session
 * that its {@link ApprovalSessionGrant} covers; the asker still receives `allowed-once` for each of them.
 */
export type ApprovalAnswer = ApprovalOutcome | 'allowed-session'

/** What one `allowed-session` answer covers, as the prompt states it to the user. */
export type ApprovalGrantScope =
  /** One program with its leading subcommand, such as `dotnet build`, with any further arguments. */
  | { readonly kind: 'command'; readonly command: string }
  /** The same command text in the same directory. */
  | { readonly kind: 'exact-command' }
  /** File changes by the file tools in one directory and everything below it. */
  | { readonly kind: 'directory'; readonly directory: string }

/** The session grant an asker offers with a request. */
export interface ApprovalSessionGrant {
  /** What the user allows by answering `allowed-session`. */
  readonly scope: ApprovalGrantScope
  /**
   * Opaque identities compared only for equality. An `allowed-session` answer remembers the first; a request is
   * covered when any of its keys is remembered, so a key list can name wider grants that include the request.
   */
  readonly keys: readonly [string, ...string[]]
}

declare module '@deepseek-ai/dsh-session/types' {
  interface SessionEventMap {
    /**
     * An approval question was put to the answerer chain — log-only audit
     * (like `hook/*`; NOT a surface event, carries no `surfaceOp`). `id` pairs
     * it with the `approval/decided` that always follows; `toolName` is the
     * tool the question is about, `callId` the exact tool call when the asker
     * had one, `reason` the asker's human-readable explanation (e.g. a hook's
     * permission-decision reason).
     */
    'approval/asked': {
      id: ApprovalRequestId
      toolName: string
      callId?: ToolCallId
      reason?: string
    }
    /**
     * The outcome of a prior `approval/asked` (same `id`) — log-only audit.
     * Exactly one per ask, appended when the outcome is known: a decision, a
     * cancellation, or the fail-closed `'unavailable'`. `sessionGrant` is
     * present when the decision concerns a session grant: `created` when the
     * user allowed the request for the rest of the session, `used` when an
     * earlier grant decided it without a prompt.
     */
    'approval/decided': {
      id: ApprovalRequestId
      outcome: ApprovalOutcome
      sessionGrant?: 'created' | 'used'
    }
  }
}

/** Client-safe payload declared for the approval answerer waterfall. */
export interface ApprovalRequestEvent {
  /** Agent identity projected to the corresponding Client Context in transit. */
  readonly agent: Agent
  /** Tool whose operation requires a decision. */
  readonly toolName: string
  /** Exact tool call being decided, when available. */
  readonly callId?: ToolCallId
  /** Human-readable reason supplied by the asker. */
  readonly reason?: string
  /** Localized presentation only; never persisted in approval audit events. */
  readonly displayReason?: { readonly en: string; readonly [locale: string]: string }
  /** The session grant the user may choose; absent when only a one-shot decision is possible. */
  readonly sessionGrant?: ApprovalSessionGrant
  /** Cancellation lifetime of the pending request. */
  readonly signal?: AbortSignal
}

declare module '@deepseek-ai/cordis' {
  interface Events {
    /**
     * Ask composed answerers for one decision. Return an outcome to claim the
     * request or call `next()` to delegate. `allowed-session` is meaningful only
     * for a request that offers `sessionGrant`; otherwise it counts as
     * `allowed-once`. Scope-filtered dispatch
     * (`@deepseek-ai/dsh-scope`): agent-scoped listeners receive only that agent.
     * @param req - pending approval request.
     * @mode waterfall
     */
    'approval/request'(
      this: Scoped<Agent>,
      req: ApprovalRequestEvent,
      next: () => Promise<ApprovalAnswer>,
    ): Promise<ApprovalAnswer>
  }
}
