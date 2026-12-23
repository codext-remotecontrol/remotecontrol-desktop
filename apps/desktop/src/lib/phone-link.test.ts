import { describe, expect, it } from 'vitest'
import { phoneLink } from './phone-link'

const relay = { url: 'wss://rc-relay.codext.de', custom: false, status: 'online' as const }

describe('phoneLink', () => {
  it('carries id and one-time password behind the hash', () => {
    expect(phoneLink({ deviceId: '123456789', oneTimePassword: 'ab12cd', relay })).toBe(
      'https://codext.de/remotecontrol/connect#id=123456789&pw=ab12cd',
    )
  })

  it('leaves out a missing password and names an own relay', () => {
    const own = { ...relay, url: 'wss://relay.example.com', custom: true }
    expect(phoneLink({ deviceId: '123456789', oneTimePassword: null, relay: own })).toBe(
      'https://codext.de/remotecontrol/connect#id=123456789&relay=wss%3A%2F%2Frelay.example.com',
    )
  })
})
