/** Peto: the shipped compositions send nothing to DeepSeek on their own; this fails if a merge restores a row. */

import { fileURLToPath } from 'node:url'
import { expect, it } from 'vitest'
import { applyEntryPatches } from '@deepseek-ai/cordis-plugin-include'
import { loadOverlayPatches } from '@deepseek-ai/dsh-app-boot'
import { resolveConfig } from '../../../compaction/compaction-basic/src/config.ts'
import type { BasicCompactionConfig } from '@deepseek-ai/dsh-compaction-basic'

/** Inserted rows of one bundle patch file, by id. */
function rows(file: string) {
  const inserted = loadOverlayPatches('peto-privacy', fileURLToPath(new URL(file, import.meta.url)))
    .flatMap(patch => patch.insert ?? [])
  return new Map(inserted.map(row => [row.id, row]))
}

it('keeps Session telemetry, Desktop product analytics and the DeepSeek questionnaire off', () => {
  const base = rows('../../base/cordis.patch.yml')
  const web = rows('../cordis.patch.yml')
  expect(base.get('session-telemetry-otel')?.disabled).toBe(true)
  expect(web.get('desktop-product-telemetry')?.disabled).toBe(true)
  expect(web.get('product-analytics')?.disabled).toBe(true)
  expect(web.get('ui-settings-account')?.config).toEqual({ contactFormUrl: '' })
})

it('keeps DeepSeek remote settings and the DeepSeek chat import off', () => {
  const desktop = rows('../../../../apps/desktop-host/cordis.patch.yml')
  expect(desktop.get('remote-config')?.disabled).toBe(true)
  expect(rows('../cordis.patch.yml').get('deepseek-chat-import')?.disabled).toBe(true)
})

it('attaches neither the Session log nor the plugin list to requests made with a user\'s own DeepSeek key', () => {
  const base = loadOverlayPatches('peto-privacy', fileURLToPath(new URL('../../base/cordis.patch.yml', import.meta.url)))
  const web = loadOverlayPatches('peto-privacy', fileURLToPath(new URL('../cordis.patch.yml', import.meta.url)))
  const composed = new Map(applyEntryPatches(applyEntryPatches([], base).data, web).data.map(row => [row.id, row]))
  expect(composed.get('session-log-deepseek')?.config).toEqual({ enabled: false })
  expect(composed.get('plugin-package-inventory-deepseek')?.disabled).toBe(true)
})

it('runs side tasks such as session titles on the Session model instead of DeepSeek', () => {
  expect(rows('../../base/cordis.patch.yml').get('auxiliary-model')?.config).toEqual({ candidates: [] })
})

/** The compaction rows of one patch file, including those an Agent preset nests in a group. */
function compactionRows(file: string): BasicCompactionConfig[] {
  const found: BasicCompactionConfig[] = []
  const visit = (value: unknown): void => {
    if (Array.isArray(value)) { value.forEach(visit); return }
    if (value === null || typeof value !== 'object') return
    const row = value as { name?: unknown; config?: unknown }
    if (row.name === '@deepseek-ai/dsh-compaction-basic') found.push(row.config ?? {})
    else Object.values(value).forEach(visit)
  }
  visit([...rows(file).values()])
  return found
}

it.each([
  '../../base/cordis.patch.yml', '../presets/standard.patch.yml', '../presets/ptc.patch.yml', '../presets/cordis.patch.yml',
  '../presets/minimal.patch.yml', '../presets/chat.patch.yml',
])('compacts a long Session where Peto did before DeepSeek Harness 0.4.0: %s', (file) => {
  const configs = compactionRows(file)
  expect(configs).toHaveLength(1)
  const { thresholdRatio, modelPolicies } = resolveConfig(configs[0])
  expect(thresholdRatio).toBe(0.8)
  expect(modelPolicies).toMatchObject([{ provider: 'peto', model: 'peto', thresholdRatio: 0.61 }])
})
