/** Sign-out policy for running Agents whose latest request used the Peto route. */
import type { Context } from '@deepseek-ai/cordis'
import type {} from '@deepseek-ai/dsh-deepseek-account'

/** The parts of a live Agent this policy reads, restated so the package does not depend on the agents service. */
interface RunningAgent {
  readonly status: string
  readonly session: { requestContext(): { readonly provider: string } | undefined }
  cancel(cause: { readonly kind: 'hook'; readonly reason: string }, options: { readonly keepInbox: boolean }): unknown
}

/**
 * Report running Peto work to the sign-out confirmation, and end it once the account has signed out. Agents keep their
 * inboxes, as with DeepSeek's account route.
 * @param ctx - route plugin lifetime; the agents and account services may attach later.
 * @param provider - route id this plugin registers.
 */
export function installAccountTasks(ctx: Context, provider: string): void {
  const running = (): RunningAgent[] => {
    const agents = ctx.get('agents') as unknown as { list(): readonly RunningAgent[] } | undefined
    return (agents?.list() ?? []).filter(agent => agent.status === 'running'
      && agent.session.requestContext()?.provider === provider)
  }
  ctx.on('deepseek-account/signed-out', () => {
    for (const agent of running()) agent.cancel({ kind: 'hook', reason: 'deepseek-account/signed-out' }, { keepInbox: true })
  })
  ctx.inject(['deepseekAccount'], (scope) => {
    scope.effect(() => scope.deepseekAccount.registerRunningTaskReport(() => running().length > 0),
      'llm-peto-account: running task report')
  })
}
