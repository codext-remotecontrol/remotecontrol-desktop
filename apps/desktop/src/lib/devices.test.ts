import { describe, expect, it } from 'vitest'
import { deviceSections, groupNames, matchesQuery, resolveGroup, sortDevices } from './devices'
import type { SavedDevice } from './types'

const device = (id: string, name: string, extra: Partial<SavedDevice> = {}): SavedDevice => ({
  id,
  name,
  os: 'macos',
  lastConnected: null,
  hasPassword: false,
  fingerprint: null,
  pinned: false,
  group: null,
  macs: [],
  ...extra,
})

const list = [
  device('318204576', 'Studio iMac', { pinned: true, lastConnected: 10 }),
  device('527913648', 'Office PC', { group: 'Office', lastConnected: 30 }),
  device('640172935', 'Build Server', { group: 'Office', pinned: true, lastConnected: 5 }),
  device('771045280', "Mom's Laptop", { group: 'family', lastConnected: 1 }),
  device('905318267', 'Design MacBook', { lastConnected: 20 }),
  device('204718593', 'Archive NAS', { group: 'Office' }),
]

describe('devices', () => {
  it('sorts pinned first, then by last connection, then by name', () => {
    const sorted = sortDevices([
      device('1', 'b'),
      device('2', 'a'),
      device('3', 'old', { lastConnected: 1 }),
      device('4', 'pinned', { pinned: true }),
      device('5', 'new', { lastConnected: 9 }),
    ])
    expect(sorted.map((d) => d.name)).toEqual(['pinned', 'new', 'old', 'a', 'b'])
  })

  it('puts devices without a group first, then the groups by name', () => {
    const sections = deviceSections(list)
    expect(sections.map((s) => s.group)).toEqual([null, 'family', 'Office'])
    expect(sections[0].devices.map((d) => d.name)).toEqual(['Studio iMac', 'Design MacBook'])
    expect(sections[2].devices.map((d) => d.name)).toEqual(['Build Server', 'Office PC', 'Archive NAS'])
  })

  it('has a single section without a header when nothing is grouped', () => {
    const flat = list.map((d) => ({ ...d, group: null }))
    const sections = deviceSections(flat)
    expect(sections).toHaveLength(1)
    expect(sections[0].group).toBeNull()
    expect(sections[0].devices).toHaveLength(list.length)
  })

  it('searches names, ids and group names', () => {
    expect(matchesQuery(list[1], 'office')).toBe(true)
    expect(matchesQuery(list[2], 'OFF')).toBe(true)
    expect(matchesQuery(list[0], '318 204')).toBe(true)
    expect(matchesQuery(list[0], 'office')).toBe(false)
    expect(matchesQuery(list[0], '   ')).toBe(true)
    expect(deviceSections(list, 'fam').map((s) => s.group)).toEqual(['family'])
    expect(deviceSections(list, 'mac').flatMap((s) => s.devices.map((d) => d.name))).toEqual([
      'Studio iMac',
      'Design MacBook',
    ])
    expect(deviceSections(list, 'nothing')).toEqual([])
  })

  it('lists group names once, sorted', () => {
    expect(groupNames(list)).toEqual(['family', 'Office'])
    expect(groupNames([])).toEqual([])
  })

  it('resolves typed group names', () => {
    const existing = ['Office', 'Family']
    expect(resolveGroup('  ', existing)).toBeNull()
    expect(resolveGroup(' office ', existing)).toBe('Office')
    expect(resolveGroup('Customers  A', existing)).toBe('Customers A')
    expect(resolveGroup('x'.repeat(50), existing)).toBe('x'.repeat(40))
  })
})
