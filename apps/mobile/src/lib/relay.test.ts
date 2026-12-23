import { expect, test } from 'bun:test'

import { byRelay, normalizeRelay, relayHost } from './relay'

test('relay addresses', () => {
  expect(normalizeRelay(' wss://relay.example.com/ ')).toBe('wss://relay.example.com')
  expect(normalizeRelay('ws://10.0.0.5:8080/rc')).toBe('ws://10.0.0.5:8080/rc')
  expect(normalizeRelay('https://relay.example.com')).toBe('wss://relay.example.com')
  expect(normalizeRelay('relay.example.com')).toBe('wss://relay.example.com')
  expect(normalizeRelay('')).toBeNull()
  expect(normalizeRelay('wss://user@relay.example.com')).toBeNull()
  expect(normalizeRelay('wss://')).toBeNull()
  expect(relayHost('wss://relay.example.com:444/rc')).toBe('relay.example.com:444')
})

test('presence is asked for per relay', () => {
  const list = [
    { id: '1', relay: null },
    { id: '2', relay: 'wss://a' },
    { id: '3', relay: null },
    { id: '4', relay: 'wss://b' },
  ]
  expect(byRelay(list, null)).toEqual([
    { url: null, ids: ['1', '3'] },
    { url: 'wss://a', ids: ['2'] },
    { url: 'wss://b', ids: ['4'] },
  ])
  expect(byRelay(list, 'wss://a')).toEqual([
    { url: 'wss://a', ids: ['1', '2', '3'] },
    { url: 'wss://b', ids: ['4'] },
  ])
})
