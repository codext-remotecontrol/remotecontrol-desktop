import type { Locale, MessageKey } from './i18n'
import { formatId } from './id'
import type { AuthMode, CloseCode, HistoryEntry } from './types'

export type HistoryFilter = 'all' | 'incoming' | 'outgoing'

/** active: still running · ended: a session that ended · failed: never connected · interrupted: the app stopped */
export type HistoryState = 'active' | 'ended' | 'failed' | 'interrupted'

type T = (key: MessageKey, vars?: Record<string, string | number>) => string

export function filterHistory(list: HistoryEntry[], filter: HistoryFilter): HistoryEntry[] {
  return filter === 'all' ? list : list.filter((e) => e.direction === filter)
}

export function historyState(e: HistoryEntry): HistoryState {
  if (e.endedAt == null && e.endReason == null) return 'active'
  if (e.outcome != null && e.outcome !== 'connected') return 'failed'
  if (e.endReason === 'interrupted' || e.outcome == null) return 'interrupted'
  return 'ended'
}

/** How long the session ran; null when it never connected or its end is unknown. */
export function sessionDuration(e: HistoryEntry, now = Date.now()): number | null {
  if (e.outcome !== 'connected') return null
  if (e.endedAt != null) return Math.max(0, e.endedAt - e.startedAt)
  return historyState(e) === 'active' ? Math.max(0, now - e.startedAt) : null
}

/** "< 1 min", "12 min", "1 hr 5 min" (localized units). */
export function formatSpan(ms: number, locale: Locale): string {
  const unit = (n: number, u: 'minute' | 'hour') =>
    new Intl.NumberFormat(locale, { style: 'unit', unit: u, unitDisplay: 'short' }).format(n)
  const minutes = Math.floor(ms / 60_000)
  if (minutes < 1) return `< ${unit(1, 'minute')}`
  if (minutes < 60) return unit(minutes, 'minute')
  const h = Math.floor(minutes / 60)
  const m = minutes % 60
  return m ? `${unit(h, 'hour')} ${unit(m, 'minute')}` : unit(h, 'hour')
}

export function authModeKey(mode: AuthMode): MessageKey {
  return `history.auth.${mode}`
}

export function outcomeKey(code: CloseCode): MessageKey {
  return `history.result.${code}`
}

export function endReasonKey(e: HistoryEntry): MessageKey {
  switch (e.endReason) {
    case 'closed-by-viewer':
    case 'peer-left':
      return 'history.end.byOther'
    case 'closed-by-host':
      return e.direction === 'incoming' ? 'history.end.here' : 'history.end.byOther'
    case 'closed-by-me':
      return 'history.end.byYou'
    case 'network':
      return 'history.end.network'
    case 'timeout':
      return 'history.end.timeout'
    case 'error':
      return 'history.end.error'
    case 'interrupted':
      return 'history.end.interrupted'
    case 'handover':
      return 'history.end.handover'
    default:
      return 'history.end.ended'
  }
}

/** The second line of a history row: the id (unless it is the name), then what happened. */
export function historyLine(
  e: HistoryEntry,
  t: T,
  locale: Locale,
  now = Date.now(),
): { parts: string[]; tone: 'normal' | 'active' | 'failed' } {
  const id = e.deviceId ? formatId(e.deviceId) : null
  const parts = id && id !== e.name ? [id] : []
  const state = historyState(e)
  if (state === 'active') {
    parts.push(t(e.outcome === 'connected' ? 'history.active' : 'history.connecting'))
    return { parts, tone: 'active' }
  }
  if (state === 'failed') {
    parts.push(t(outcomeKey(e.outcome as CloseCode)))
    return { parts, tone: 'failed' }
  }
  const duration = sessionDuration(e, now)
  if (duration != null) parts.push(formatSpan(duration, locale))
  if (state === 'interrupted') parts.push(t('history.end.interrupted'))
  else if (e.authMode) parts.push(t(authModeKey(e.authMode)))
  return { parts, tone: 'normal' }
}
