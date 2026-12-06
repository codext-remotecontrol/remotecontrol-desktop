import { describe, expect, it } from 'vitest'
import { translate } from './i18n'
import type { SavedDevice } from './types'
import { canWake, presenceDelay, PRESENCE_INTERVAL, WAKE_PRESENCE_INTERVAL, WAKE_WATCH } from './wake'

const device = (macs: string[]): SavedDevice => ({
  id: '771045280',
  name: "Mom's Laptop",
  os: 'windows',
  lastConnected: null,
  hasPassword: false,
  fingerprint: null,
  pinned: false,
  group: null,
  macs,
})

describe('wake', () => {
  it('needs known MAC addresses', () => {
    expect(canWake(device([]))).toBe(false)
    expect(canWake(device(['00:00:5e:00:53:01']))).toBe(true)
  })

  it('polls presence faster for a while after a wake-up', () => {
    const at = 1_000_000
    const wake = { id: '771045280', at }
    const offline = { '771045280': { online: false, lastSeen: null } }
    expect(presenceDelay(at, null, {})).toBe(PRESENCE_INTERVAL)
    expect(presenceDelay(at + 1000, wake, {})).toBe(WAKE_PRESENCE_INTERVAL)
    expect(presenceDelay(at + 1000, wake, offline)).toBe(WAKE_PRESENCE_INTERVAL)
    expect(presenceDelay(at + WAKE_WATCH, wake, offline)).toBe(PRESENCE_INTERVAL)
    expect(presenceDelay(at + 1000, wake, { '771045280': { online: true, lastSeen: at } })).toBe(PRESENCE_INTERVAL)
  })

  it('names the device in the confirmation', () => {
    expect(translate('en', 'devices.wakeSent', { name: 'Office PC' })).toBe('Wake-up sent to Office PC')
    expect(translate('de', 'devices.wakeSent', { name: 'Office PC' })).toBe('Weckruf an Office PC gesendet')
  })
})
