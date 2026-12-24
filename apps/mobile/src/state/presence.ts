import { useFocusEffect } from 'expo-router'
import { useCallback, useState } from 'react'
import { AppState } from 'react-native'
import { create } from 'zustand'

import { type Presence, RemoteEngine } from '@/engine'

import { byRelay } from '@/lib/relay'

import { useComputers } from './computers'
import { settings } from './settings'

/** `asked`: the server has answered or could not be reached. */
type State = { presence: Presence; reachable: boolean; asked: boolean }

export const usePresence = create<State>(() => ({ presence: {}, reachable: true, asked: false }))

const POLL_MS = 15_000
const POLL_WAKING_MS = 3_000
const WAKING_MS = 90_000

let wakingUntil = 0

export async function refreshPresence(): Promise<void> {
  const groups = byRelay(useComputers.getState().computers, settings().relayUrl)
  if (groups.length === 0) return
  const ask = async ({ url, ids }: (typeof groups)[number]) => {
    const answer = await RemoteEngine.presence(ids, url)
    // Another relay may take ten seconds to fail.
    usePresence.setState((s) => ({ presence: { ...s.presence, ...answer }, reachable: true, asked: true }))
    return answer
  }
  const results = await Promise.allSettled(groups.map(ask))
  const known = results.filter((r) => r.status === 'fulfilled').map((r) => r.value)
  usePresence.setState({ presence: Object.assign({}, ...known) as Presence, reachable: known.length > 0, asked: true })
}

export async function wakeComputer(macs: string[]): Promise<void> {
  await RemoteEngine.wake(macs)
  wakingUntil = Date.now() + WAKING_MS
}

/** Keeps presence fresh while the screen is in front and the app is open. */
export function usePresencePolling(): { refreshing: boolean; refresh: () => void } {
  const [refreshing, setRefreshing] = useState(false)

  useFocusEffect(
    useCallback(() => {
      let timer: ReturnType<typeof setTimeout> | undefined
      let open = true
      const poll = async () => {
        clearTimeout(timer)
        if (AppState.currentState !== 'active') return
        await refreshPresence()
        if (!open) return
        clearTimeout(timer)
        timer = setTimeout(() => void poll(), Date.now() < wakingUntil ? POLL_WAKING_MS : POLL_MS)
      }
      void poll()
      const app = AppState.addEventListener('change', (state) => {
        if (state === 'active') void poll()
      })
      const list = useComputers.subscribe((next, previous) => {
        if (next.computers.length !== previous.computers.length) void poll()
      })
      return () => {
        open = false
        clearTimeout(timer)
        app.remove()
        list()
      }
    }, []),
  )

  const refresh = () => {
    setRefreshing(true)
    void refreshPresence().finally(() => setRefreshing(false))
  }
  return { refreshing, refresh }
}
