export type ScaleMode = 'fit' | 'actual' | 'fill'
export type Size = { width: number; height: number }
export type Rect = { left: number; top: number; width: number; height: number }

export function computeLayout(container: Size, video: Size, mode: ScaleMode, dpr: number): Rect {
  if (video.width <= 0 || video.height <= 0 || container.width <= 0 || container.height <= 0) {
    return { left: 0, top: 0, width: 0, height: 0 }
  }
  let scale: number
  if (mode === 'actual') {
    scale = 1 / Math.max(dpr, 0.1)
  } else {
    const sx = container.width / video.width
    const sy = container.height / video.height
    scale = mode === 'fit' ? Math.min(sx, sy) : Math.max(sx, sy)
  }
  const width = video.width * scale
  const height = video.height * scale
  const left = mode === 'actual' ? Math.max(0, (container.width - width) / 2) : (container.width - width) / 2
  const top = mode === 'actual' ? Math.max(0, (container.height - height) / 2) : (container.height - height) / 2
  return { left, top, width, height }
}

export function snapToDevicePixels(rect: Rect, dpr: number): Rect {
  const snap = (v: number) => Math.round(v * dpr) / dpr
  return { left: snap(rect.left), top: snap(rect.top), width: snap(rect.width), height: snap(rect.height) }
}

export function toRemote(clientX: number, clientY: number, rect: Rect): { x: number; y: number; inside: boolean } {
  if (rect.width <= 0 || rect.height <= 0) return { x: 0, y: 0, inside: false }
  const rx = (clientX - rect.left) / rect.width
  const ry = (clientY - rect.top) / rect.height
  const inside = rx >= 0 && rx <= 1 && ry >= 0 && ry <= 1
  return { x: clamp01(rx), y: clamp01(ry), inside }
}

export function fromRemote(x: number, y: number, rect: Rect): { x: number; y: number } {
  return { x: rect.left + x * rect.width, y: rect.top + y * rect.height }
}

function clamp01(v: number) {
  return v < 0 ? 0 : v > 1 ? 1 : v
}
