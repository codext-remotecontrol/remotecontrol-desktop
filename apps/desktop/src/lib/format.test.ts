import { describe, expect, it } from 'vitest'
import { authCode, formatBytes, formatDuration, formatRelative, passwordStrength, safeText } from './format'
import { resolveLocale, translate } from './i18n'

describe('format', () => {
  it('keeps the digits of an authenticator code', () => {
    expect(authCode('123 456')).toBe('123456')
    expect(authCode('12-34-56-78')).toBe('123456')
    expect(authCode('abc')).toBe('')
  })

  it('formats durations', () => {
    expect(formatDuration(0)).toBe('00:00')
    expect(formatDuration(192_000)).toBe('03:12')
    expect(formatDuration(3_723_000)).toBe('1:02:03')
  })

  it('formats sizes', () => {
    expect(formatBytes(999, 'en')).toBe('999 B')
    expect(formatBytes(1_500_000, 'en')).toBe('1.5 MB')
    expect(formatBytes(1_500_000, 'de')).toBe('1,5 MB')
  })

  it('formats relative times', () => {
    const now = 1_800_000_000_000
    expect(formatRelative(now - 2 * 3600_000, 'en', now)).toBe('2 hours ago')
    expect(formatRelative(now - 86400_000, 'de', now)).toBe('gestern')
  })

  it('rates passwords', () => {
    expect(passwordStrength('abc')).toBe('short')
    expect(passwordStrength('aaaaaaaa')).toBe('weak')
    expect(passwordStrength('password1')).toBe('weak')
    expect(passwordStrength('tulpesegel')).toBe('fair')
    expect(passwordStrength('tulpe-segel')).toBe('good')
    expect(passwordStrength('Tulpe-Segel-Wind-42')).toBe('strong')
  })
})

describe('safeText', () => {
  it('removes bidi overrides and control characters', () => {
    expect(safeText('Anna\u202Egpj.exe', 64)).toBe('Annagpj.exe')
    expect(safeText(' Daniel\n\tMac ', 64)).toBe('Daniel Mac')
    expect(safeText('x'.repeat(70), 64)).toBe('x'.repeat(64) + '\u2026')
    expect(safeText('\u2066', 64)).toBe('?')
  })
})

describe('i18n', () => {
  it('resolves the locale', () => {
    expect(resolveLocale('system', 'de-DE')).toBe('de')
    expect(resolveLocale('system', 'fr-FR')).toBe('en')
    expect(resolveLocale('en', 'de-DE')).toBe('en')
  })

  it('interpolates variables', () => {
    expect(translate('en', 'header.update', { version: '2.0.1' })).toBe('Update to 2.0.1')
    expect(translate('de', 'overlay.controlling', { name: 'Anna' })).toBe('Anna steuert diesen Computer')
  })
})
