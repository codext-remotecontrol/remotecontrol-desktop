import { expect, test } from 'bun:test'

import { fileIcon, visibleEntries } from './remoteFiles'

const entry = (name: string, isDir = false) => ({ name, isDir, size: 0, modified: 0 })

test('folders first, natural order, no hidden files', () => {
  const list = visibleEntries([
    entry('b 10.txt'),
    entry('.zshrc'),
    entry('b 2.txt'),
    entry('Work', true),
    entry('Art', true),
  ])
  expect(list.map((e) => e.name)).toEqual(['Art', 'Work', 'b 2.txt', 'b 10.txt'])
})

test('icons', () => {
  expect(fileIcon(entry('a.JPG'))).toBe('image')
  expect(fileIcon(entry('a.pdf'))).toBe('fileText')
  expect(fileIcon(entry('Makefile'))).toBe('file')
  expect(fileIcon(entry('Photos.png', true))).toBe('folder')
})
