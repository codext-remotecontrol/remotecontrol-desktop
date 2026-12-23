/** The engine's own default (rc_proto::DEFAULT_RELAY). */
export const DEFAULT_RELAY = 'wss://rc-relay.codext.de'

/** A relay address as the engine takes it, or null. Also takes https:// and a bare host, as the desktop app does. */
export function normalizeRelay(input: string): string | null {
  const text = input.trim()
  const url = text.includes('://') ? text.replace(/^http/i, 'ws') : `wss://${text}`
  return /^wss?:\/\/[^\s/?#@]+(?:\/[^\s?#]*)?$/i.test(url) ? url.replace(/\/+$/, '') : null
}

/** wss://relay.example.com/x -> relay.example.com */
export function relayHost(url: string): string {
  return url.replace(/^wss?:\/\//i, '').split('/')[0] ?? url
}

/** Computers by the relay they are reached through; their own one wins over the one in Settings. */
export function byRelay(computers: { id: string; relay: string | null }[], fallback: string | null) {
  const groups = new Map<string | null, string[]>()
  for (const { id, relay } of computers) {
    const url = relay ?? fallback
    groups.set(url, [...(groups.get(url) ?? []), id])
  }
  return [...groups].map(([url, ids]) => ({ url, ids }))
}
