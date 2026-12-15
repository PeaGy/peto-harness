/**
 * Peto: the account card's Peto Web usage, shown in place of wallet balances on Peto accounts. A 5-hour session and a
 * week, shared with Peto Web Chat, replaced the daily step count on 2026-12-11 (owner's pick "A mới", mockup
 * https://claude.ai/artifact/JjfEJPW1765DUtJULJJTUb). Devices are listed on Peto Web, Settings → Tài khoản.
 */
import { IconRightUpOutlineRegular } from '@deepseek-ai/dsh-client-ui-primitives/client'
import type { Translate } from '@deepseek-ai/dsh-client-ui-slots/client'
import type { AccountDetails, AccountUsageWindow } from '@deepseek-ai/dsh-deepseek-account/types'
import type { AccountKey } from './locales.ts'
import { formatPercent, formatReset, formatTokens, usageLevel, weekElapsed } from './peto-usage.ts'
import base from './AccountSection.module.css'
import css from './PetoUsage.module.css'

/** Inputs of the usage card. */
export interface PetoUsageProps {
  /** Balance query outcome; absent while loading. */
  balance: AccountDetails['balance'] | undefined
  /** Peto Web Settings → Mức dùng. */
  usageUrl: string
  /** Peto Web Settings → Tài khoản, where devices are listed. */
  manageUrl: string
  t: Translate<AccountKey>
}

/** One window: name and reset on the left, the meter, the share on the right. */
function UsageRow({ title, window, mark, t }: {
  title: string
  window: AccountUsageWindow
  /** Where "now" falls in the window, 0 to 100. */
  mark?: number | undefined
  t: Translate<AccountKey>
}) {
  const time = formatReset(window.resetsAt)
  const percent = formatPercent(window.usedPercent)
  return <div className={css.window} data-usage-level={usageLevel(window)}>
    <div className={css.windowLabel}>
      <span>{title}</span>
      <span className={css.detail}>{time === undefined ? t('petoNotStarted') : t('petoResets', { time })}</span>
    </div>
    <div className={css.track} role="meter" aria-label={title} aria-valuemin={0} aria-valuemax={100}
      aria-valuenow={Math.min(100, Math.round(window.usedPercent))} aria-valuetext={t('petoUsed', { percent })}>
      <div className={css.fill} style={{ width: `${String(Math.min(100, window.usedPercent))}%` }} />
      {mark !== undefined && <div className={css.now} style={{ left: `${String(mark)}%` }} title={t('petoNow')} />}
    </div>
    <span className={css.percent}>{percent}</span>
  </div>
}

/** @param props - the usage, the two Peto Web pages and localized copy. @returns the usage and devices cards. */
export function PetoUsage({ balance, usageUrl, manageUrl, t }: PetoUsageProps) {
  const usage = balance?.status === 'ready' ? balance.usage : undefined
  const external = (href: string, label: string) => <a className={`${base.linkButton} ${css.link}`} href={href}
    target="_blank" rel="noopener noreferrer">{label}<IconRightUpOutlineRegular size={12} /></a>
  const devices = <div className={base.balanceCard}>
    <div className={base.row}>
      <div className={css.devicesCopy}>
        <span>{t('petoDevices')}</span>
        <span className={css.detail}>{t('petoDevicesDescription')}</span>
      </div>
      <div className={base.links}>{external(manageUrl, t('petoManageDevices'))}</div>
    </div>
  </div>
  if (usage === undefined) return <>
    <div className={base.balanceCard}>
      <div className={base.row}>
        <span>{t('petoUsage')}</span>
        <span className={base.unavailable}>{t(balance === undefined ? 'loading' : 'petoUsageUnavailable')}</span>
      </div>
    </div>
    {devices}
  </>
  const blockedTime = formatReset(usage.blocked?.resetsAt)
  return <>
    <div className={base.balanceCard}>
      <div className={css.summary}>
        <div className={css.head}>
          <span className={css.title}>{t('petoUsage')}</span>
          <span className={css.plan}>{usage.plan}</span>
        </div>
        {usage.blocked !== undefined && <p className={css.blocked} role="status">
          {t(usage.blocked.scope === 'session' ? 'petoBlockedSession' : usage.blocked.scope === 'week' ? 'petoBlockedWeek' : 'petoBlockedGlobal')}
          {blockedTime !== undefined && ` ${t('petoBlockedUntil', { time: blockedTime })}`}
        </p>}
        {usage.unlimited
          ? <span className={base.secondary}>{t('petoUnlimited')}</span>
          : <>
            <UsageRow title={t('petoSession')} window={usage.session} t={t} />
            <UsageRow title={t('petoWeek')} window={usage.week} mark={weekElapsed(usage.week.startedAt, usage.week.resetsAt)} t={t} />
          </>}
        <span className={css.detail}>{t('petoUsageShared')}</span>
      </div>
      <div className={base.divider} />
      <div className={base.row}>
        <span className={base.secondary}>{t('petoTokens', { tokens: formatTokens(usage.tokens) })}</span>
        <div className={base.links}>{external(usageUrl, t('petoUsageOnWeb'))}</div>
      </div>
    </div>
    {devices}
  </>
}
