import type { MessageKey } from '@/i18n/en'

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

type Translate = (key: MessageKey, vars?: Record<string, string | number>) => string

const midnight = (ts: number) => new Date(ts).setHours(0, 0, 0, 0)

/** "5 min ago", "yesterday", "Monday", "12 Dec". */
export function ago(ts: number, now: number, locale: string, t: Translate): string {
  const passed = now - ts
  if (passed < MINUTE) return t('time.now')
  if (passed < HOUR) return t('time.minutes', { n: Math.floor(passed / MINUTE) })
  // Rounded because of the days with 23 or 25 hours.
  const days = Math.round((midnight(now) - midnight(ts)) / DAY)
  if (days === 0) {
    const hours = Math.floor(passed / HOUR)
    return hours === 1 ? t('time.hour') : t('time.hours', { n: hours })
  }
  if (days === 1) return t('time.yesterday')
  if (days < 7) return new Intl.DateTimeFormat(locale, { weekday: 'long' }).format(ts)
  const sameYear = new Date(ts).getFullYear() === new Date(now).getFullYear()
  return new Intl.DateTimeFormat(locale, {
    day: 'numeric',
    month: 'short',
    year: sameYear ? undefined : 'numeric',
  }).format(ts)
}

/** The relay only knows the UTC day of the last visit, sent as its first moment. */
export function agoDay(utcDay: number, now: number, locale: string, t: Translate): string {
  const day = new Date(utcDay)
  const local = new Date(day.getUTCFullYear(), day.getUTCMonth(), day.getUTCDate()).getTime()
  return local >= midnight(now) ? t('time.today') : ago(local, now, locale, t)
}

export function bytes(n: number, locale: string): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = n
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit++
  }
  const maximumFractionDigits = unit === 0 || value >= 100 ? 0 : 1
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits }).format(value)} ${units[unit]}`
}

export function duration(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000))
  const pad = (n: number) => String(n).padStart(2, '0')
  const hours = Math.floor(total / 3600)
  const rest = `${pad(Math.floor((total % 3600) / 60))}:${pad(total % 60)}`
  return hours > 0 ? `${hours}:${rest}` : rest
}
