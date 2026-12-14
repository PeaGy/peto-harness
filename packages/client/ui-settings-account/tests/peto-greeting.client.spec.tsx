// @vitest-environment jsdom
/** Peto: the blank home greets the account by time of day. */
import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { GlobalStandardProps } from '@deepseek-ai/dsh-client-ui-slots/client'
import type { AccountDetails, AccountView } from '@deepseek-ai/dsh-deepseek-account/types'
import type {} from '../src/client/index.ts'
import type { AccountSnapshot } from '../src/client/AccountSection.tsx'
import { de, en, es, fr, ja, pt, ru, zh, type AccountKey } from '../src/client/locales.ts'
import { dayPart, PetoGreeting } from '../src/client/PetoGreeting.tsx'

type Dictionary = Record<AccountKey, string>

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { cleanup(); vi.useRealTimers() })

const at = (hour: number, minute = 0) => new Date(2026, 11, 12, hour, minute)

function translator(dictionary: Dictionary) {
  return (key: string, params?: Record<string, unknown>): string =>
    dictionary[key as AccountKey].replace(/\{(\w+)\}/g, (_match, name: string) => params?.[name] as string)
}

function greet(options: { status?: AccountView['status']; profile?: AccountDetails['profile']; dictionary?: Dictionary } = {}) {
  const snapshot: AccountSnapshot = {
    view: options.status === undefined ? undefined
      : { status: options.status, attempt: null, links: { usageUrl: 'https://peto.example/', topUpUrl: 'https://peto.example/' } },
    details: options.profile === undefined ? undefined : { profile: options.profile }, avatar: undefined, failed: false,
  }
  const view = render(<PetoGreeting {...({} as GlobalStandardProps)}
    useAccount={selector => selector(snapshot)} t={translator(options.dictionary ?? en)} />)
  return view.container.textContent
}

const named = (name: string | null): NonNullable<AccountDetails['profile']> =>
  ({ status: 'ready', value: { id: 'device', name, contact: null, avatarUrl: null } } as NonNullable<AccountDetails['profile']>)

describe('part of the day', () => {
  it.each([[0, 'night'], [4, 'night'], [5, 'morning'], [11, 'morning'], [12, 'afternoon'], [17, 'afternoon'], [18, 'evening'], [23, 'evening']] as const)(
    '%i:59 is %s', (hour, part) => { expect(dayPart(at(hour, 59))).toBe(part) })
})

describe('home greeting', () => {
  it.each([
    [8, 'Good morning, Peargy'], [14, 'Good afternoon, Peargy'], [20, 'Good evening, Peargy'], [2, 'Still up, Peargy?'],
  ])('names the signed-in account at %i:00', (hour, text) => {
    vi.setSystemTime(at(hour))
    expect(greet({ status: 'credential-stored', profile: named('  Peargy ') })).toBe(text)
  })

  it.each([
    ['no account state', {}],
    ['a signed-out account', { status: 'signed-out' as const, profile: named('Peargy') }],
    ['a profile still loading', { status: 'credential-stored' as const }],
    ['a failed profile', { status: 'credential-stored' as const, profile: { status: 'failed' as const } }],
    ['an unnamed account', { status: 'credential-stored' as const, profile: named(null) }],
  ])('leaves the name out with %s', (_case, options) => {
    vi.setSystemTime(at(20))
    expect(greet(options)).toBe('Good evening')
    cleanup()
    vi.setSystemTime(at(3))
    expect(greet(options)).toBe('Still up?')
  })

  it('follows the clock while the home stays open', () => {
    vi.setSystemTime(at(11, 59))
    greet()
    expect(screen.getByText('Good morning')).toBeTruthy()
    act(() => { vi.advanceTimersByTime(60_000) })
    expect(screen.getByText('Good afternoon')).toBeTruthy()
  })

  it('fills every placeholder in every language', () => {
    for (const dictionary of [zh, ja, es, fr, de, ru, pt] as Dictionary[]) {
      for (const hour of [3, 8, 14, 20]) {
        vi.setSystemTime(at(hour))
        const text = greet({ status: 'credential-stored', profile: named('Peargy'), dictionary })
        expect(text).toContain('Peargy')
        expect(text).not.toMatch(/[{}]/)
        cleanup()
      }
    }
  })
})
