export const LINE_HEIGHT_PX = 16

export type WheelLike = { deltaX: number; deltaY: number; deltaMode: number }

export function normalizeWheel(e: WheelLike, pageHeight: number): { dx: number; dy: number } {
  const factor = e.deltaMode === 1 ? LINE_HEIGHT_PX : e.deltaMode === 2 ? pageHeight : 1
  return { dx: e.deltaX * factor, dy: e.deltaY * factor }
}
