import type { InputEvent } from '../types'

export type Scheduler = (cb: () => void) => void

export class InputBatcher {
  private queue: InputEvent[] = []
  private scheduled = false

  constructor(
    private readonly send: (events: InputEvent[]) => void,
    private readonly schedule: Scheduler = (cb) => requestAnimationFrame(cb),
  ) {}

  push(event: InputEvent) {
    const last = this.queue[this.queue.length - 1]
    if (event.t === 'move' && last?.t === 'move') {
      this.queue[this.queue.length - 1] = event
    } else if (event.t === 'wheel' && last?.t === 'wheel') {
      this.queue[this.queue.length - 1] = { t: 'wheel', dx: last.dx + event.dx, dy: last.dy + event.dy }
    } else {
      this.queue.push(event)
    }
    if (!this.scheduled) {
      this.scheduled = true
      this.schedule(() => this.flush())
    }
  }

  flush() {
    this.scheduled = false
    if (this.queue.length === 0) return
    const batch = this.queue
    this.queue = []
    this.send(batch)
  }

  get pending(): readonly InputEvent[] {
    return this.queue
  }

  clear() {
    this.queue = []
  }
}
