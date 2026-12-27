/**
 * Localized copy for the Computer Use window border hint pill across the eight
 * baseline DeepSeek Harness locales.
 *
 * @module @deepseek-ai/dsh-cua-animations/locales
 */

/** Localized status strings displayed in the bottom-rim window hint pill. */
export interface HintCopy {
  /** Default text shown while an agent actively keeps the window border lit. */
  readonly automating: string
  /** Compact text shown on narrower windows while an agent actively keeps the window border lit. */
  readonly automatingShort: string
  /** Unified text shown while an agent is blocked on a wait (`agent/paused`). */
  readonly paused: string
  /** Compact text shown on narrower windows while an agent is blocked on a wait (`agent/paused`). */
  readonly pausedShort: string
}

/** Supported baseline locale identifiers for the window hint pill. */
export type HintLocale = 'en' | 'zh' | 'ja' | 'es' | 'fr' | 'de' | 'ru' | 'pt'

/** Default English hint copy used when no locale preference or matching system locale applies. */
export const DEFAULT_HINT_LOCALE: HintLocale = 'en'

/** Complete hint copy catalog keyed by primary BCP 47 language subtag. */
export const HINT_COPY: Readonly<Record<HintLocale, HintCopy>> = {
  en: {
    automating: 'Peto Agent is operating',
    automatingShort: 'Operating',
    paused: 'Peto Agent is paused',
    pausedShort: 'Paused',
  },
  zh: {
    automating: 'Peto Agent 正在操作',
    automatingShort: '操作中',
    paused: 'Peto Agent 已暂停',
    pausedShort: '已暂停',
  },
  ja: {
    automating: 'Peto Agent が操作中です',
    automatingShort: '操作中',
    paused: 'Peto Agent は一時停止中です',
    pausedShort: '一時停止中',
  },
  es: {
    automating: 'Peto Agent está operando',
    automatingShort: 'Operando',
    paused: 'Peto Agent está en pausa',
    pausedShort: 'En pausa',
  },
  fr: {
    automating: 'Peto Agent opère',
    automatingShort: 'Opère',
    paused: 'Peto Agent est en pause',
    pausedShort: 'En pause',
  },
  de: {
    automating: 'Peto Agent steuert',
    automatingShort: 'Steuert',
    paused: 'Peto Agent ist pausiert',
    pausedShort: 'Pausiert',
  },
  ru: {
    automating: 'Peto Agent управляет',
    automatingShort: 'Управляет',
    paused: 'Peto Agent приостановлен',
    pausedShort: 'На паузе',
  },
  pt: {
    automating: 'Peto Agent está operando',
    automatingShort: 'Operando',
    paused: 'Peto Agent está pausado',
    pausedShort: 'Pausado',
  },
}

/**
 * Resolve a BCP 47 language tag (such as `zh-CN` or `en-US`) to its matching
 * supported {@link HintLocale}, falling back to `'en'` when unsupported.
 * @param tag - Candidate BCP 47 language tag, or `undefined`.
 * @returns The matched baseline locale id.
 */
export function resolveHintLocale(tag: string | undefined): HintLocale {
  if (tag === undefined) return DEFAULT_HINT_LOCALE
  const primary = tag.trim().toLowerCase().split(/[-_]/u)[0]
  if (primary !== undefined && Object.hasOwn(HINT_COPY, primary)) {
    return primary as HintLocale
  }
  return DEFAULT_HINT_LOCALE
}
