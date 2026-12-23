import { create } from 'zustand'
import { persist } from 'zustand/middleware'

import { type HostInfo, type Os, RemoteEngine } from '@/engine'

import { byUse } from './order'
import { writePassword } from './passwords'
import { deletePicture, keepPicture } from './pictures'
import { syncStorage } from './storage'

export type Computer = {
  id: string
  name: string
  /** Named by the user: the computer's own name no longer replaces it. */
  renamed: boolean
  os: Os | null
  fingerprint: string | null
  macs: string[]
  /** The relay from its connect link; wins over the one in Settings. */
  relay: string | null
  /** File name of the last picture, see `pictureUri`. */
  picture: string | null
  aspect: number | null
  lastConnected: number | null
  pinned: boolean
  hasPassword: boolean
}

type State = { computers: Computer[] }

export const useComputers = create<State>()(
  persist((): State => ({ computers: [] }), { name: 'computers', storage: syncStorage<State>(), version: 1 }),
)

export const findComputer = (id: string) => useComputers.getState().computers.find((c) => c.id === id)

export function updateComputer(id: string, patch: Partial<Computer>): void {
  useComputers.setState((s) => ({
    computers: s.computers.map((c) => (c.id === id ? { ...c, ...patch } : c)).sort(byUse),
  }))
}

/** Adds the computer after its first connection, or brings its details up to date. */
export function rememberHost(id: string, host: HostInfo, relay: string | null): void {
  const known = findComputer(id)
  const details = { os: host.os, fingerprint: host.fingerprint, relay, lastConnected: Date.now() }
  if (known) {
    updateComputer(id, { ...details, name: known.renamed ? known.name : host.name })
    return
  }
  const computer: Computer = {
    id,
    name: host.name,
    renamed: false,
    macs: [],
    picture: null,
    aspect: null,
    pinned: false,
    hasPassword: false,
    ...details,
  }
  useComputers.setState((s) => ({ computers: [...s.computers, computer].sort(byUse) }))
}

export function savePassword(id: string, password: string | null): void {
  writePassword(id, password)
  updateComputer(id, { hasPassword: !!password })
}

export function savePicture(id: string, uri: string, aspect: number | null): void {
  const known = findComputer(id)
  if (!known) return
  updateComputer(id, { picture: keepPicture(id, uri), aspect })
  deletePicture(known.picture)
}

export function forgetComputer(id: string): void {
  const known = findComputer(id)
  writePassword(id, null)
  RemoteEngine.forgetHost(id)
  useComputers.setState((s) => ({ computers: s.computers.filter((c) => c.id !== id) }))
  deletePicture(known?.picture ?? null)
}
