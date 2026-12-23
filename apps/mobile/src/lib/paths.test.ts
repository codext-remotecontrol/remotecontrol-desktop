import { expect, test } from 'bun:test'

import { byUse } from '@/state/order'

import { fileName, joinRemote, remoteName, toPath, toUri } from './paths'

test('paths and URIs', () => {
  expect(toPath('file:///var/My%20File%23.txt')).toBe('/var/My File#.txt')
  expect(toUri('/var/My File#.txt')).toBe('file:///var/My%20File%23.txt')
  expect(toUri('file:///a')).toBe('file:///a')
})

test('folders on the computer', () => {
  expect(joinRemote('/Users/anna', 'a.txt')).toBe('/Users/anna/a.txt')
  expect(joinRemote('C:\\Users\\anna', 'a.txt')).toBe('C:\\Users\\anna\\a.txt')
  expect(joinRemote('C:\\', 'Users')).toBe('C:\\Users')
  expect(joinRemote('/', 'etc')).toBe('/etc')
  expect(remoteName('C:\\Users\\anna')).toBe('anna')
  expect(remoteName('/home/anna/')).toBe('anna')
})

test('pinned computers come first, then the ones used last', () => {
  const c = (id: string, pinned: boolean, lastConnected: number | null) => ({ id, pinned, lastConnected })
  const sorted = [c('old', false, 1), c('never', false, null), c('new', false, 9), c('pinned', true, 2)].sort(byUse)
  expect(sorted.map((x) => x.id)).toEqual(['pinned', 'new', 'old', 'never'])
})

test('names for files on this phone', () => {
  expect(fileName('IMG_0111.HEIC')).toBe('IMG_0111.HEIC')
  expect(fileName('../a/b:c.txt')).toBe('..-a-b-c.txt')
  expect(fileName('..')).toBe('file')
  expect(fileName('.profile')).toBe('.profile')
})
