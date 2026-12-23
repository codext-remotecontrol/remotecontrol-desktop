import { expect, test } from 'bun:test'

import { fitPicture, nearestDock } from './layout'

const none = { top: 0, right: 0, bottom: 0, left: 0 }

test('portrait: full width, at the top of the free part', () => {
  expect(fitPicture({ width: 400, height: 870 }, { ...none, top: 60 }, 1.6)).toEqual({
    x: 0,
    y: 60,
    width: 400,
    height: 250,
  })
})

test('landscape: full height, centred', () => {
  expect(fitPicture({ width: 870, height: 400 }, none, 1.6)).toEqual({ x: 115, y: 0, width: 640, height: 400 })
})

test('stays clear of the keyboard', () => {
  const rect = fitPicture({ width: 870, height: 400 }, { ...none, bottom: 200 }, 1.6)
  expect(rect.y + rect.height).toBeLessThanOrEqual(200)
})

test('controls snap to the nearest edge', () => {
  const view = { width: 870, height: 400 }
  expect(nearestDock({ x: 40, y: 200 }, view)).toBe('left')
  expect(nearestDock({ x: 830, y: 200 }, view)).toBe('right')
  expect(nearestDock({ x: 430, y: 380 }, view)).toBe('bottom')
})
