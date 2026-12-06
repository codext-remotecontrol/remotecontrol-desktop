import type { SavedDevice } from './types'

export const MAX_GROUP_LENGTH = 40

/** Devices without a group have `group: null`; they come first, then the groups by name. */
export type DeviceSection = { group: string | null; devices: SavedDevice[] }

const collator = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true })

/** Pinned first, then the most recently connected, then by name. */
export function sortDevices(list: SavedDevice[]): SavedDevice[] {
  return [...list].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
    const la = a.lastConnected ?? 0
    const lb = b.lastConnected ?? 0
    if (la !== lb) return lb - la
    return collator.compare(a.name, b.name)
  })
}

/** Matches the name, the group or the digits of the id. */
export function matchesQuery(device: SavedDevice, query: string): boolean {
  const q = query.trim().toLowerCase()
  if (!q) return true
  if (device.name.toLowerCase().includes(q)) return true
  if (device.group?.toLowerCase().includes(q)) return true
  const digits = q.replace(/\D/g, '')
  return digits.length > 0 && device.id.includes(digits)
}

export function groupNames(list: SavedDevice[]): string[] {
  const names = new Set<string>()
  for (const d of list) if (d.group) names.add(d.group)
  return [...names].sort(collator.compare)
}

export function deviceSections(list: SavedDevice[], query = ''): DeviceSection[] {
  const visible = sortDevices(list.filter((d) => matchesQuery(d, query)))
  const loose = visible.filter((d) => !d.group)
  const sections: DeviceSection[] = loose.length ? [{ group: null, devices: loose }] : []
  for (const group of groupNames(visible)) {
    sections.push({ group, devices: visible.filter((d) => d.group === group) })
  }
  return sections
}

/** What the "Move to group" field stores: trimmed, empty = no group, an existing group's spelling wins. */
export function resolveGroup(input: string, existing: string[]): string | null {
  const name = input.trim().replace(/\s+/g, ' ').slice(0, MAX_GROUP_LENGTH).trim()
  if (!name) return null
  return existing.find((g) => collator.compare(g, name) === 0) ?? name
}
