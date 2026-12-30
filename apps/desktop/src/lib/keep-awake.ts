import type { MessageKey } from './i18n'
import type { AppState } from './types'

type T = (key: MessageKey, vars?: Record<string, string | number>) => string

export type KeepAwakeNote = { tone: 'info' | 'warning'; text: string }

/** What to know besides the hint, if anything. The state arrives a moment after the setting. */
export function keepAwakeNote(
  { keepAwake: { state, hasLid, error }, os }: Pick<AppState, 'keepAwake' | 'os'>,
  on: boolean,
  t: T,
): KeepAwakeNote | undefined {
  if (state === 'failed') return { tone: 'warning', text: t('awake.failed', { message: error ?? '' }) }
  if (!on) return undefined
  if (state === 'low-battery') return { tone: 'warning', text: t('awake.lowBattery') }
  if (state === 'lid-sleeps') return { tone: 'warning', text: t('awake.lidSleeps') }
  // macOS turns the screen off with the lid, which locks it.
  if (hasLid && os !== 'macos') return { tone: 'info', text: t('awake.noLock') }
  return undefined
}
