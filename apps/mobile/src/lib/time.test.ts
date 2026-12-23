import { describe, expect, test } from 'bun:test'

import { de } from '@/i18n/de'
import { en, type MessageKey } from '@/i18n/en'

import { ago, agoDay, bytes, duration } from './time'

const translate = (messages: Record<MessageKey, string>) => (key: MessageKey, vars?: Record<string, string | number>) =>
  messages[key].replace(/\{(\w+)\}/g, (_, name: string) => String(vars?.[name]))

const now = new Date(2026, 11, 23, 10, 0).getTime()
const at = (...args: [number, number, number, number, number]) =>
  ago(new Date(...args).getTime(), now, 'en-GB', translate(en))

describe('ago', () => {
  test('minutes and hours', () => {
    expect(ago(now - 5_000, now, 'en', translate(en))).toBe('just now')
    expect(at(2026, 11, 23, 9, 55)).toBe('5 min ago')
    expect(at(2026, 11, 23, 9, 0)).toBe('1 hour ago')
    expect(at(2026, 11, 23, 3, 0)).toBe('7 hours ago')
  })

  test('days go by the calendar, not by 24 hours', () => {
    expect(at(2026, 11, 22, 23, 0)).toBe('yesterday')
    expect(at(2026, 11, 21, 23, 0)).toBe('Monday')
    expect(at(2026, 11, 2, 8, 0)).toBe('2 Dec')
    expect(at(2025, 5, 2, 8, 0)).toBe('2 Jun 2025')
  })

  test('German', () => {
    expect(ago(new Date(2026, 11, 22, 8, 0).getTime(), now, 'de', translate(de))).toBe('gestern')
    expect(ago(new Date(2026, 11, 21, 8, 0).getTime(), now, 'de', translate(de))).toBe('Montag')
  })
})

test('days of the relay', () => {
  const on = (day: number) => agoDay(Date.UTC(2026, 11, day), now, 'en-GB', translate(en))
  expect(on(23)).toBe('today')
  expect(on(22)).toBe('yesterday')
  expect(on(21)).toBe('Monday')
})

test('sizes and durations', () => {
  expect(bytes(512, 'en')).toBe('512 B')
  expect(bytes(1_540_000, 'en')).toBe('1.5 MB')
  expect(bytes(1_540_000, 'de')).toBe('1,5 MB')
  expect(duration(65_000)).toBe('01:05')
  expect(duration(3_665_000)).toBe('1:01:05')
})

test('both languages use the same placeholders', () => {
  const names = (text: string) => (text.match(/\{\w+\}/g) ?? []).sort()
  for (const key of Object.keys(en) as MessageKey[]) expect([key, names(de[key])]).toEqual([key, names(en[key])])
})
