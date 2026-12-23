import type { AppState } from './types'

/** What the phone app scans (docs/MOBILE.md). Everything after `#` stays on the phone. */
export function phoneLink(state: Pick<AppState, 'deviceId' | 'oneTimePassword' | 'relay'>): string {
  const p = new URLSearchParams({ id: state.deviceId })
  if (state.oneTimePassword) p.set('pw', state.oneTimePassword)
  if (state.relay.custom) p.set('relay', state.relay.url)
  return `https://codext.de/remotecontrol/connect#${p}`
}
