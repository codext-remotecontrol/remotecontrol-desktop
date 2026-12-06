import type { Locale } from './i18n'

export function formatRelative(ts: number, locale: Locale, now = Date.now()): string {
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' })
  const diff = (ts - now) / 1000
  const abs = Math.abs(diff)
  if (abs < 45) return rtf.format(0, 'second')
  if (abs < 45 * 60) return rtf.format(Math.round(diff / 60), 'minute')
  if (abs < 22 * 3600) return rtf.format(Math.round(diff / 3600), 'hour')
  if (abs < 6 * 86400) return rtf.format(Math.round(diff / 86400), 'day')
  if (abs < 30 * 86400) return rtf.format(Math.round(diff / (7 * 86400)), 'week')
  return new Intl.DateTimeFormat(locale, {
    day: 'numeric',
    month: 'short',
    year: abs > 300 * 86400 ? 'numeric' : undefined,
  }).format(ts)
}

export function formatBytes(n: number, locale: Locale): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let v = n
  let i = 0
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000
    i++
  }
  const digits = i === 0 || v >= 100 ? 0 : 1
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: digits, minimumFractionDigits: 0 }).format(v)} ${units[i]}`
}

export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000))
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = total % 60
  const mm = String(m).padStart(2, '0')
  const ss = String(s).padStart(2, '0')
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`
}

export function formatBitrate(kbps: number, locale: Locale): string {
  if (kbps >= 1000) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(kbps / 1000)} Mbit/s`
  }
  return `${Math.round(kbps)} kbit/s`
}

const UNSAFE_CHARS = /[\u0000-\u001f\u007f-\u009f\u200e\u200f\u061c\u202a-\u202e\u2066-\u2069]/g

/** Text from the other side: no control or bidi override characters, collapsed spaces, limited length. */
export function safeText(text: string, max: number): string {
  const cleaned = text.replace(/\s+/g, ' ').replace(UNSAFE_CHARS, '').trim()
  const chars = Array.from(cleaned)
  return chars.length > max ? `${chars.slice(0, max).join('')}\u2026` : cleaned || '?'
}

export function formatRtt(ms: number): string {
  if (!ms) return '- ms'
  return ms < 10 ? `${ms.toFixed(1)} ms` : `${Math.round(ms)} ms`
}

export function formatDateTime(ts: number, locale: Locale): string {
  return new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(ts)
}

export type Strength = 'short' | 'weak' | 'fair' | 'good' | 'strong'

export function passwordStrength(pw: string): Strength {
  if (pw.length < 8) return 'short'
  let classes = 0
  if (/[a-z]/.test(pw)) classes++
  if (/[A-Z]/.test(pw)) classes++
  if (/\d/.test(pw)) classes++
  if (/[^A-Za-z0-9]/.test(pw)) classes++
  const unique = new Set(pw).size
  let score = 0
  if (pw.length >= 10) score++
  if (pw.length >= 14) score++
  if (classes >= 2) score++
  if (classes >= 3) score++
  if (unique < pw.length / 2) score--
  if (/^(.)\1+$/.test(pw) || /^(?:0123|1234|abcd|qwer|pass)/i.test(pw)) score = Math.min(score, 0)
  if (score <= 0) return 'weak'
  if (score === 1) return 'fair'
  if (score <= 3) return 'good'
  return 'strong'
}

/** Digits of an authenticator code as typed or pasted ("123 456", "123-456"), at most six. */
export function authCode(input: string): string {
  return input.replace(/\D/g, '').slice(0, 6)
}
