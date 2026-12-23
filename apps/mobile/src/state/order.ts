type Sortable = { pinned: boolean; lastConnected: number | null }

/** Pinned first, then the one used last. */
export function byUse(a: Sortable, b: Sortable): number {
  return Number(b.pinned) - Number(a.pinned) || (b.lastConnected ?? 0) - (a.lastConnected ?? 0)
}
