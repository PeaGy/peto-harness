/** Composer adapter for one pending tool-approval waterfall. */
import type { ApprovalComposerProps, ApprovalGrantScope } from './contract/slots.ts'

/** Checkbox copy stating what the rest of the session allows. */
function rememberLabel(scope: ApprovalGrantScope, t: ApprovalComposerProps['t']): string {
  switch (scope.kind) {
    case 'command': return t('rememberCommand', { command: scope.command })
    case 'exact-command': return t('rememberExactCommand')
    case 'directory': return t('rememberDirectory', { directory: scope.directory })
  }
}

/**
 * Render the shared card for one tool approval, with a checkbox that extends an allowed request to the rest of the
 * session when the asker offers that. A refusal always applies to this request only.
 * @param props Selector-matched request and standard Slot props.
 * @returns The approval composer takeover.
 */
export function ApprovalPanel(props: ApprovalComposerProps) {
  const approval = props.matched
  const reason = approval.displayReason === undefined ? approval.reason : props.resolveReason(approval.displayReason)
  return props.renderFactorySlot('conversation.approval.card', {
    requestKey: approval.key,
    title: reason ?? props.t('escalation', { toolName: approval.toolName }),
    ...(approval.callId === undefined ? {} : { callId: approval.callId }),
    canAnswer: () => approval.answerable,
    onAllow: () => approval.answer('allowed-once'),
    onReject: () => approval.answer('rejected'),
    ...(approval.sessionScope === undefined ? {} : {
      remember: {
        label: rememberLabel(approval.sessionScope, props.t),
        onAllow: () => approval.answer('allowed-session'),
        onReject: () => approval.answer('rejected'),
      },
    }),
  })
}
