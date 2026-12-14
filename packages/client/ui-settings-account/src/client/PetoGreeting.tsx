/**
 * Peto: the blank home greets the signed-in account by time of day, as Peto Web Chat does, in place of DeepSeek's
 * slogan. The hour comes from this computer's clock.
 */
import { useEffect, useState } from 'react'
import type { HostObservable, InjectFace, PropsLocale, PropsRuntime } from '@deepseek-ai/dsh-client-ui-slots/client'
import type {} from '@deepseek-ai/dsh-client-ui-chat/client'
import type { AccountSnapshot } from './AccountSection.tsx'
import type { AccountKey } from './locales.ts'
import css from './PetoGreeting.module.css'

/** Part of the day a greeting belongs to. */
export type DayPart = 'morning' | 'afternoon' | 'evening' | 'night'

/** How often an open home checks whether the part of the day changed. */
const CHECK_INTERVAL_MS = 60_000

/**
 * Map a local time to its part of the day.
 * @param date - moment read in the local time zone.
 * @returns the part of the day.
 */
export function dayPart(date: Date): DayPart {
  const hour = date.getHours()
  if (hour < 5) return 'night'
  if (hour < 12) return 'morning'
  return hour < 18 ? 'afternoon' : 'evening'
}

const PLAIN: Record<Exclude<DayPart, 'night'>, AccountKey> = {
  morning: 'petoGreetingMorning', afternoon: 'petoGreetingAfternoon', evening: 'petoGreetingEvening',
}

/** Account state supplied by the account plugin. */
export interface PetoGreetingInjected {
  readonly hooks: { readonly account: HostObservable<AccountSnapshot> }
}

/** Props of the home greeting. */
export type PetoGreetingProps = PropsRuntime<'conversation.hero.headline'> & PropsLocale<'settings.account'> & InjectFace<PetoGreetingInjected>

/**
 * Show the greeting; it names the account once its profile is known.
 * @param props - account selector and localized copy.
 * @returns the greeting text.
 */
export function PetoGreeting({ useAccount, t }: PetoGreetingProps) {
  const name = useAccount(({ view, details }) => view?.status === 'credential-stored' && details?.profile?.status === 'ready'
    ? details.profile.value.name?.trim() ?? '' : '')
  const [part, setPart] = useState(() => dayPart(new Date()))
  useEffect(() => {
    const timer = setInterval(() => { setPart(dayPart(new Date())) }, CHECK_INTERVAL_MS)
    return () => { clearInterval(timer) }
  }, [])
  const text = part === 'night'
    ? name === '' ? t('petoGreetingNight') : t('petoGreetingNightNamed', { name })
    : name === '' ? t(PLAIN[part]) : t('petoGreetingNamed', { greeting: t(PLAIN[part]), name })
  return <span className={css.greeting}>{text}</span>
}
