/** Peto: pure helpers for the usage shown by the account card and the quota notice. */
import type { AccountUsageWindow } from '@deepseek-ai/dsh-deepseek-account/types'

/** A window at or above this share counts as running low. */
export const LOW_PERCENT = 80

/** How much of a window is used. */
export type UsageLevel = 'plenty' | 'low' | 'out'

/**
 * @param window - one usage window.
 * @returns `out` at 100% or more, `low` from {@link LOW_PERCENT}, else `plenty`.
 */
export function usageLevel(window: AccountUsageWindow): UsageLevel {
  if (window.usedPercent >= 100) return 'out'
  return window.usedPercent >= LOW_PERCENT ? 'low' : 'plenty'
}

/**
 * @param percent - share used, possibly over 100 or fractional.
 * @returns "42%", "<1%" for a sliver, "100%" at most.
 */
export function formatPercent(percent: number): string {
  if (percent > 0 && percent < 1) return '<1%'
  return `${String(Math.min(100, Math.round(percent)))}%`
}

/**
 * Format when a window resets, in the viewer's zone: the time alone when it is today, else with the weekday and date.
 * @param resetsAt - ISO instant, absent while the window has not started.
 * @param locale - formatting locale; undefined follows the system.
 * @param now - the current instant.
 * @returns the localized reset, or undefined when unknown.
 */
export function formatReset(resetsAt: string | undefined, locale?: string, now: Date = new Date()): string | undefined {
  if (resetsAt === undefined) return undefined
  const at = new Date(resetsAt)
  if (Number.isNaN(at.getTime())) return undefined
  const today = at.toDateString() === now.toDateString()
  return new Intl.DateTimeFormat(locale, today
    ? { hour: 'numeric', minute: '2-digit' }
    : { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }).format(at)
}

/**
 * Where "now" falls in the week, for the mark on the week bar.
 * @param startedAt - ISO instant the week started.
 * @param resetsAt - ISO instant the week resets.
 * @param now - the current instant.
 * @returns 0 to 100, or undefined when either end is unknown.
 */
export function weekElapsed(startedAt: string | undefined, resetsAt: string | undefined, now: Date = new Date()): number | undefined {
  if (startedAt === undefined || resetsAt === undefined) return undefined
  const start = Date.parse(startedAt), end = Date.parse(resetsAt)
  if (Number.isNaN(start) || Number.isNaN(end) || end <= start) return undefined
  return Math.max(0, Math.min(100, (now.getTime() - start) / (end - start) * 100))
}

/**
 * @param tokens - token count.
 * @param locale - formatting locale; undefined follows the system.
 * @returns a compact count such as `1.2M`.
 */
export function formatTokens(tokens: number, locale?: string): string {
  return new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 1 }).format(tokens)
}
