import type { Presence, SavedDevice } from './types'

/** How often the devices list asks the relay who is online. */
export const PRESENCE_INTERVAL = 15_000
/** After a wake-up, presence is polled this often for {@link WAKE_WATCH} or until the device is online. */
export const WAKE_PRESENCE_INTERVAL = 3_000
export const WAKE_WATCH = 90_000

export type PendingWake = { id: string; at: number }

/** A device can be woken once a session to it told us its MAC addresses. */
export function canWake(device: SavedDevice): boolean {
  return device.macs.length > 0
}

/** Milliseconds until the next presence poll. */
export function presenceDelay(now: number, wake: PendingWake | null, presence: Record<string, Presence>): number {
  if (!wake || now - wake.at >= WAKE_WATCH || presence[wake.id]?.online) return PRESENCE_INTERVAL
  return WAKE_PRESENCE_INTERVAL
}
