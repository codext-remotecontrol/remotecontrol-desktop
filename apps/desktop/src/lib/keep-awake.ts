import type { MessageKey } from './i18n'
import type { KeepAwake } from './types'

type T = (key: MessageKey, vars?: Record<string, string | number>) => string

/** What is in the way, if anything. The state arrives a moment after the setting. */
export function keepAwakeNote({ state, error }: KeepAwake, on: boolean, t: T): string | undefined {
  if (state === 'failed') return t('awake.failed', { message: error ?? '' })
  if (!on) return undefined
  if (state === 'low-battery') return t('awake.lowBattery')
  if (state === 'lid-sleeps') return t('awake.lidSleeps')
  return undefined
}
