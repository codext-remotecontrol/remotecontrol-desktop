import { useSyncExternalStore } from 'react'

export type Route =
  { name: 'main' } | { name: 'session'; id: string } | { name: 'incoming'; id: string } | { name: 'host-overlay' }

export function parseRoute(hash: string): Route {
  const path = hash.replace(/^#/, '').split('?')[0]
  const parts = path.split('/').filter(Boolean)
  if (parts[0] === 'session' && parts[1]) return { name: 'session', id: decodeURIComponent(parts[1]) }
  if (parts[0] === 'incoming' && parts[1]) return { name: 'incoming', id: decodeURIComponent(parts[1]) }
  if (parts[0] === 'host-overlay') return { name: 'host-overlay' }
  return { name: 'main' }
}

function subscribe(cb: () => void) {
  window.addEventListener('hashchange', cb)
  return () => window.removeEventListener('hashchange', cb)
}

export function useRoute(): Route {
  const hash = useSyncExternalStore(
    subscribe,
    () => window.location.hash,
    () => '',
  )
  return parseRoute(hash)
}

export function navigate(hash: string) {
  window.location.hash = hash
}
