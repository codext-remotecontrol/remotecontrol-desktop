import { parseConnectLink } from '@/lib/links'
import { useLock } from '@/state/lock'
import { usePendingLink } from '@/state/pending-link'

export function redirectSystemPath({ path, initial }: { path: string; initial: boolean }): string {
  const target = parseConnectLink(path)
  if (!target && !/^(?:https:\/\/codext\.de|remotecontrol:)/i.test(path)) return path
  if (target) usePendingLink.setState({ target })
  // Behind the lock Android would lay the sheet out wrong; it opens once the app is unlocked.
  if (target && !useLock.getState().locked) return '/connect'
  // Without a path the screen stays as it is, instead of a second home screen on top of it.
  return initial ? '/' : ''
}
