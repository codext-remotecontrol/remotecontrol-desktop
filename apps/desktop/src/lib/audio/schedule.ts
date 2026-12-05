export const JITTER_BUFFER_S = 0.06
export const MAX_LATENCY_S = 0.25

export type Schedule = { next: number; started: boolean }

/** Start time for the next decoded chunk: a steady queue with ~60 ms of slack, reset after underruns or drift. */
export function scheduleNext(s: Schedule, now: number, duration: number): number {
  if (!s.started || s.next < now + 0.005 || s.next - now > MAX_LATENCY_S) {
    s.next = now + JITTER_BUFFER_S
    s.started = true
  }
  const at = s.next
  s.next += duration
  return at
}
