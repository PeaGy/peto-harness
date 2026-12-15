/**
 * Re-read shared state when the user comes back to this window. Another process on the same Harness home, such as the
 * `peto` command, can create Sessions that this Host never announces.
 */

/**
 * Call `refresh` each time the window gains focus or its page becomes visible again.
 * A Client without a page has nothing to return to and only gets an empty disposer.
 * @param refresh - idempotent re-read; one return can report both events.
 * @returns the disposer that stops listening.
 */
export function refreshOnReturn(refresh: () => void): () => void {
  if (typeof window === 'undefined') return () => {}
  const visible = (): void => { if (document.visibilityState === 'visible') refresh() }
  window.addEventListener('focus', refresh)
  document.addEventListener('visibilitychange', visible)
  return () => {
    window.removeEventListener('focus', refresh)
    document.removeEventListener('visibilitychange', visible)
  }
}
