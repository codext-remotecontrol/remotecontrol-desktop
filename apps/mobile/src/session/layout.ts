export type Size = { width: number; height: number }
export type Edges = { top: number; right: number; bottom: number; left: number }
export type Rect = Size & { x: number; y: number }

/**
 * Where the whole picture sits. In portrait it goes to the top of the free part, so that all the room below it is one
 * trackpad; otherwise it is centred.
 */
export function fitPicture(view: Size, obscured: Edges, aspect: number): Rect {
  const width = Math.max(0, view.width - obscured.left - obscured.right)
  const height = Math.max(0, view.height - obscured.top - obscured.bottom)
  const fitted = Math.min(width, height * aspect)
  const picture = { width: fitted, height: fitted / aspect }
  return {
    ...picture,
    x: obscured.left + (width - picture.width) / 2,
    y: view.height > view.width ? obscured.top : obscured.top + (height - picture.height) / 2,
  }
}

export type Dock = 'bottom' | 'left' | 'right'

/** The edge nearest to where the controls were dropped. */
export function nearestDock(point: { x: number; y: number }, view: Size): Dock {
  const distances: [Dock, number][] = [
    ['bottom', view.height - point.y],
    ['left', point.x],
    ['right', view.width - point.x],
  ]
  return distances.reduce((best, next) => (next[1] < best[1] ? next : best))[0]
}
