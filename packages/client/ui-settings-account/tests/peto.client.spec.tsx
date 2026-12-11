// @vitest-environment jsdom
/** Peto: Peto accounts show Peto Web usage in the account card, the quota notice and onboarding instead of wallets. */
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { useState } from 'react'
import { afterEach, expect, it, vi } from 'vitest'
import type { GlobalStandardProps } from '@deepseek-ai/dsh-client-ui-slots'
import type { QuotaNoticeOwnerProps } from '@deepseek-ai/dsh-client-ui-chat/client'
import type { AccountDetails, AccountUsage, AccountView } from '@deepseek-ai/dsh-deepseek-account/types'
import type { ThemeSnapshot } from '@deepseek-ai/dsh-client-ui-theme/client'
import type {} from '../src/client/index.ts'
import { AccountSection, type AccountSectionInjected, type AccountSnapshot } from '../src/client/AccountSection.tsx'
import { AccountQuotaNotice } from '../src/client/AccountQuotaNotice.tsx'
import { DesktopOnboarding } from '../src/client/DesktopOnboarding.tsx'
import type { DesktopOnboardingProps, DesktopOnboardingState } from '../src/client/onboarding-contract.ts'
import { formatPercent, formatReset, formatTokens, usageLevel, weekElapsed } from '../src/client/peto-usage.ts'
import { en, type AccountKey } from '../src/client/locales.ts'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const MANAGE = 'https://peto.example/?settings=tai-khoan'
const USAGE_URL = 'https://peto.example/?settings=muc-dung'
const SESSION_RESET = '2026-12-11T11:20:00.000Z'
const WEEK_START = '2026-12-06T06:00:00.000Z'
const WEEK_RESET = '2026-12-13T06:00:00.000Z'
const USAGE: AccountUsage = {
  plan: 'Free', unlimited: false, tokens: 1_234_567,
  session: { usedPercent: 42.4, resetsAt: SESSION_RESET },
  week: { usedPercent: 18, startedAt: WEEK_START, resetsAt: WEEK_RESET },
}

/** Translate like the locale service: look the key up and fill `{name}` placeholders. */
function translate(key: string, params?: Record<string, unknown>): string {
  return (key in en ? en[key as AccountKey] : key).replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params?.[name]
    return typeof value === 'string' || typeof value === 'number' ? String(value) : match
  })
}

function view(status: AccountView['status']): AccountView {
  return { status, attempt: null, links: { usageUrl: USAGE_URL, topUpUrl: 'https://peto.example/', manageUrl: MANAGE } }
}

const theme: ThemeSnapshot = {
  preference: 'dark', fontSizes: { text: 14, code: 11, terminal: 13 }, fontFamilies: { text: '', code: '', terminal: '' },
  active: { id: 'dark', colorScheme: 'dark', tokens: {} }, themes: [], revision: 0,
}

function section(status: AccountView['status'], details?: Partial<AccountDetails>) {
  const snapshot: AccountSnapshot = { view: view(status), details, avatar: undefined, failed: false }
  const operations: AccountSectionInjected = {
    hooks: {
      account: { getSnapshot: () => snapshot, subscribe: () => () => {} },
      theme: { getSnapshot: () => theme, subscribe: () => () => {} },
    },
    hasRunningAccountTasks: vi.fn(async () => false), showLogin: vi.fn(), setOnboarding: vi.fn(),
    refreshAccount: vi.fn(() => Promise.resolve()), avatarFailed: vi.fn(),
    start: vi.fn(() => Promise.resolve()), cancel: vi.fn(() => Promise.resolve()), signOut: vi.fn(() => Promise.resolve()),
  }
  render(<AccountSection {...({} as GlobalStandardProps)} {...operations}
    useAccount={selector => selector(snapshot)} useTheme={selector => selector(theme)} close={() => {}} t={translate} />)
}

const profile: AccountDetails['profile'] = { status: 'ready', value: { id: null, name: 'Peargy', contact: null, avatarUrl: null } }
const ready = (usage: AccountUsage): AccountDetails['balance'] => ({ status: 'ready', value: [], bonusWallets: [], usage })

it('shows the session and week with reset times, the plan, today\'s tokens and both Peto Web pages', () => {
  section('credential-stored', { profile, balance: ready(USAGE) })
  const card = screen.getByRole('region', { name: en.nav })
  expect(within(card).getByText('Peargy')).toBeTruthy()
  expect(within(card).getByRole('status').textContent).toBe(en.petoAccount)
  expect(within(card).getByRole('link', { name: en.petoWeb }).getAttribute('href')).toBe('https://peto.example/')
  expect(within(card).getByText('Free')).toBeTruthy()
  const session = within(card).getByRole('meter', { name: en.petoSession })
  expect(session.getAttribute('aria-valuenow')).toBe('42')
  expect(session.getAttribute('aria-valuetext')).toBe('42% used')
  expect(card.textContent).toContain(`Resets ${formatReset(SESSION_RESET)}`)
  expect(card.textContent).toContain(`Resets ${formatReset(WEEK_RESET)}`)
  const week = within(card).getByRole('meter', { name: en.petoWeek })
  expect(week.getAttribute('aria-valuenow')).toBe('18')
  expect(week.querySelector('[title="Now"]')).not.toBeNull()
  expect(card.textContent).toContain(`Peto Agent today · ${formatTokens(1_234_567)} tokens`)
  expect(within(card).getByRole('link', { name: en.petoUsageOnWeb }).getAttribute('href')).toBe(USAGE_URL)
  expect(within(card).getByRole('link', { name: en.petoManageDevices }).getAttribute('href')).toBe(MANAGE)
  // 11/12/2026: no daily steps, step costs or balance rows any more.
  expect(card.textContent).not.toMatch(/step/i)
  expect(within(card).queryByText(en.balance)).toBeNull()
  expect(within(card).queryByText(en.topUp)).toBeNull()
  expect([...card.querySelectorAll('[data-usage-level]')].map(row => row.getAttribute('data-usage-level'))).toEqual(['plenty', 'plenty'])
})

it('warns when a window runs low and says what is used up and until when', () => {
  section('credential-stored', { profile, balance: ready({ ...USAGE, session: { ...USAGE.session, usedPercent: 85 } }) })
  expect([...document.querySelectorAll('[data-usage-level]')].map(row => row.getAttribute('data-usage-level'))).toEqual(['low', 'plenty'])
  cleanup()
  section('credential-stored', { profile, balance: ready({
    ...USAGE, week: { ...USAGE.week, usedPercent: 100 }, blocked: { scope: 'week', resetsAt: WEEK_RESET },
  }) })
  const card = screen.getByRole('region', { name: en.nav })
  expect([...card.querySelectorAll('[data-usage-level]')].map(row => row.getAttribute('data-usage-level'))).toEqual(['plenty', 'out'])
  expect(card.textContent).toContain(`${en.petoBlockedWeek} Peto models are paused until ${formatReset(WEEK_RESET)}.`)
  cleanup()
  const { resetsAt: _resetsAt, ...notStarted } = USAGE.session
  section('credential-stored', { profile, balance: ready({ ...USAGE, session: { ...notStarted, usedPercent: 0 } }) })
  expect(screen.getByText(en.petoNotStarted)).toBeTruthy()
})

it('shows owner accounts without bars', () => {
  section('credential-stored', { profile, balance: ready({ ...USAGE, plan: 'Owner', unlimited: true }) })
  expect(screen.getByText(en.petoUnlimited)).toBeTruthy()
  expect(screen.getByText('Owner')).toBeTruthy()
  expect(screen.queryAllByRole('meter')).toHaveLength(0)
})

it('keeps both Peto Web links when the usage cannot be read, and waits while it loads', () => {
  section('credential-stored', { profile, balance: { status: 'failed' } })
  expect(screen.getByText(en.petoUsageUnavailable)).toBeTruthy()
  expect(screen.getByRole('link', { name: en.petoManageDevices }).getAttribute('href')).toBe(MANAGE)
  cleanup()
  section('credential-stored', {})
  expect(screen.getByRole('status').textContent).toBe(en.loading)
  expect(screen.getAllByText(en.loading)).toHaveLength(2)
})

it('invites a signed-out user to sign in with Peto Web instead of offering an API key', () => {
  section('signed-out')
  expect(screen.getByText(en.petoSignedOutDescription)).toBeTruthy()
  expect(screen.queryByText(en.settingsSignedOutDescription)).toBeNull()
})

function quota(details: Partial<AccountDetails>) {
  const snapshot: AccountSnapshot = { view: view('credential-stored'), details, avatar: undefined, failed: false }
  const dismiss = vi.fn()
  const owner: QuotaNoticeOwnerProps = { code: 'ACCOUNT_QUOTA', message: 'Request quota exhausted.', dismiss, keepOpen: vi.fn(() => vi.fn()) }
  render(<AccountQuotaNotice {...({} as GlobalStandardProps)} {...owner} matched={owner} openPlatformPage={vi.fn()}
    useAccount={selector => selector(snapshot)} usePlatformPage={selector => selector(null)} t={translate} />)
  return dismiss
}

it('explains a reached usage limit with its reset time and offers no top-up', () => {
  const dismiss = quota({ balance: ready({ ...USAGE, blocked: { scope: 'session', resetsAt: SESSION_RESET } }) })
  const dialog = screen.getByRole('dialog', { name: en.petoQuotaTitle })
  expect(dialog.textContent).toContain(`reached its usage limit. It resets ${formatReset(SESSION_RESET)}.`)
  expect(within(dialog).getByRole('link', { name: en.petoUsageOnWeb }).getAttribute('href')).toBe(USAGE_URL)
  expect(within(dialog).queryByRole('button', { name: en.quotaTopUp })).toBeNull()
  fireEvent.click(within(dialog).getAllByRole('button', { name: en.close }).at(-1)!)
  expect(dismiss).toHaveBeenCalledOnce()
  cleanup()
  quota({})
  expect(screen.getByRole('dialog', { name: en.petoQuotaTitle }).textContent).toContain(en.petoQuotaDescriptionLater)
})

function onboarding() {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  const update = vi.fn(async (_change: Parameters<DesktopOnboardingProps['update']>[0]) => true)
  function App() {
    const [state, setState] = useState<DesktopOnboardingState>({
      status: 'ready', visible: true, error: null, creditFunded: false,
      progress: { version: 1, step: 'credit', purpose: null, process: null, completion: null, usage: 'compact', developerTools: false },
    })
    return <DesktopOnboarding locale="en" state={state} t={key => en[key]} complete={vi.fn(async () => true)} retry={vi.fn(async () => true)}
      update={async (change) => {
        const saved = await update(change)
        setState(current => ({ ...current, progress: { ...current.progress, ...change } }))
        return saved
      }}
      account={{ view: view('credential-stored'), avatar: undefined, failed: false, details: { balance: ready(USAGE) } }}
      openPlatformPage={vi.fn()} />
  }
  render(<App />)
  return update
}

it('introduces the shared usage during onboarding without credits or recharge', async () => {
  const update = onboarding()
  expect(screen.getByRole('heading', { name: en.petoOnboardingTitle })).toBeTruthy()
  expect(screen.getByText(en.petoOnboardingDescription)).toBeTruthy()
  expect(screen.queryByRole('button', { name: en.onboardingTopUp })).toBeNull()
  expect(document.querySelector('img')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: en.onboardingSkip }))
  expect(screen.getByRole('dialog', { name: en.onboardingSkipTitle })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: en.onboardingKeepSetting }))
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: en.onboardingContinue })) })
  expect(update).toHaveBeenCalledWith({ step: 'purpose' })
})

it('derives usage levels and formats shares, resets, the week mark and token counts', () => {
  expect([0, 79.9, 80, 99, 100, 130].map(usedPercent => usageLevel({ usedPercent }))).toEqual(['plenty', 'plenty', 'low', 'low', 'out', 'out'])
  expect([0, 0.3, 42.4, 130].map(formatPercent)).toEqual(['0%', '<1%', '42%', '100%'])
  expect(formatReset(undefined)).toBeUndefined()
  expect(formatReset('not a time')).toBeUndefined()
  const now = new Date('2026-12-11T08:00:00.000Z')
  expect(formatReset(new Date(now.getTime() + 3_600_000).toISOString(), 'en-US', now)).toMatch(/^\d{1,2}:00\s?(AM|PM)$/)
  expect(formatReset(WEEK_RESET, 'en-US', now)).toMatch(/^[A-Z][a-z]{2}, Dec 1[23]/)
  expect(weekElapsed(WEEK_START, WEEK_RESET, new Date('2026-12-09T18:00:00.000Z'))).toBe(50)
  expect(weekElapsed(undefined, WEEK_RESET)).toBeUndefined()
  expect(formatTokens(1_234_567, 'en-US')).toBe('1.2M')
})
