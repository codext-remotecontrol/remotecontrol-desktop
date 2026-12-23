import { describe, expect, test } from 'bun:test'

import { findId, formatId, idProblem } from './id'
import { parseConnectLink, parsePasted } from './links'
import { DEFAULT_RELAY } from './relay'

describe('IDs', () => {
  test('group themselves while typing', () => {
    expect(formatId('1')).toBe('1')
    expect(formatId('123')).toBe('123')
    expect(formatId('1234')).toBe('123 4')
    expect(formatId('123456789')).toBe('123 456 789')
    expect(formatId('123 456 7890')).toBe('123 456 789')
  })

  test('need nine digits and never start with 0', () => {
    expect(idProblem('123456789')).toBeNull()
    expect(idProblem('12345678')).toBe('incomplete')
    expect(idProblem('')).toBe('incomplete')
    expect(idProblem('012345678')).toBe('leading-zero')
  })

  test('are found inside a text', () => {
    expect(findId('My ID is 123 456 789.')).toBe('123456789')
    expect(findId('123-456-789')).toBe('123456789')
    expect(findId('Call 0123456789')).toBeNull()
    expect(findId('1234567890')).toBeNull()
  })
})

describe('connect links', () => {
  test('both forms', () => {
    expect(parseConnectLink('https://codext.de/remotecontrol/connect#id=123456789&pw=ab12cd')).toEqual({
      id: '123456789',
      password: 'ab12cd',
      relay: DEFAULT_RELAY,
    })
    expect(parseConnectLink('remotecontrol://connect?id=123456789&pw=ab12cd')).toEqual({
      id: '123456789',
      password: 'ab12cd',
      relay: DEFAULT_RELAY,
    })
  })

  test('without a password, with escapes, inside a text', () => {
    expect(parseConnectLink('remotecontrol://connect?id=123456789')).toEqual({
      id: '123456789',
      relay: DEFAULT_RELAY,
    })
    expect(parseConnectLink('https://codext.de/remotecontrol/connect#pw=a%26b%2B1&id=123456789')?.password).toBe(
      'a&b+1',
    )
    expect(parsePasted('Open https://codext.de/remotecontrol/connect#id=123456789&pw=x1 please')).toEqual({
      id: '123456789',
      password: 'x1',
      relay: DEFAULT_RELAY,
    })
  })

  test('with the relay of the computer', () => {
    const query = 'id=123456789&pw=ab12cd&relay=wss%3A%2F%2Frelay.example.com'
    const target = { id: '123456789', password: 'ab12cd', relay: 'wss://relay.example.com' }
    expect(parseConnectLink(`https://codext.de/remotecontrol/connect#${query}`)).toEqual(target)
    expect(parseConnectLink(`remotecontrol://connect?${query}`)).toEqual(target)
    expect(parseConnectLink('remotecontrol://connect?id=123456789&relay=https%3A%2F%2Fx.com')?.relay).toBe('wss://x.com')
    expect(parseConnectLink('remotecontrol://connect?id=123456789&relay=x%20y')).toBeNull()
  })

  test('a plus stays a plus', () => {
    expect(parseConnectLink('remotecontrol://connect?id=123456789&pw=a+b')?.password).toBe('a+b')
  })

  test('refuses everything else', () => {
    expect(parseConnectLink('https://example.com/remotecontrol/connect#id=123456789')).toBeNull()
    expect(parseConnectLink('http://codext.de/remotecontrol/connect#id=123456789')).toBeNull()
    expect(parseConnectLink('remotecontrol://connect?id=12345')).toBeNull()
    expect(parseConnectLink('remotecontrol://connect?id=1234x6789')).toBeNull()
    expect(parsePasted('hello')).toBeNull()
  })

  test('a broken escape does not throw', () => {
    expect(parseConnectLink('remotecontrol://connect?id=123456789&pw=%E0%A4%A')).toEqual({
      id: '123456789',
      relay: DEFAULT_RELAY,
    })
  })
})
