export const MAX_CURSOR_PX = 128

export type CursorShape = { id: number; width: number; height: number; hotX: number; hotY: number; png: string }

export function cursorCssCandidates(shape: CursorShape, displayScale: number): string[] {
  if (shape.width <= 0 || shape.height <= 0) return []
  if (shape.width > MAX_CURSOR_PX * 2 || shape.height > MAX_CURSOR_PX * 2) return []
  const natural = Math.max(shape.width, shape.height)
  let css = natural * (displayScale > 0 ? displayScale : 1)
  css = Math.min(Math.max(css, Math.min(16, natural)), MAX_CURSOR_PX / 2)
  const resolution = natural / css
  const hotX = Math.round(Math.min(shape.hotX, shape.width - 1) / resolution)
  const hotY = Math.round(Math.min(shape.hotY, shape.height - 1) / resolution)
  const r = resolution.toFixed(3)
  const url = `url("${shape.png}")`
  const list = [
    `-webkit-image-set(${url} ${r}x) ${hotX} ${hotY}, default`,
    `image-set(${url} ${r}x) ${hotX} ${hotY}, default`,
  ]
  if (Math.abs(resolution - 1) < 0.05) list.unshift(`${url} ${hotX} ${hotY}, default`)
  return list
}

export type CursorTracker = {
  localX: number
  localY: number
  localAt: number
  pointerInside: boolean
}

export function remoteCursorIndependent(
  remote: { x: number; y: number; visible: boolean },
  local: CursorTracker,
  now: number,
  videoWidth: number,
  videoHeight: number,
): boolean {
  if (!remote.visible) return false
  if (!local.pointerInside) return true
  const dx = (remote.x - local.localX) * videoWidth
  const dy = (remote.y - local.localY) * videoHeight
  const far = dx * dx + dy * dy > 6 * 6
  return far && now - local.localAt > 250
}
