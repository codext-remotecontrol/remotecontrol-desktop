import { parseConnectLink } from '@/lib/links'
import { usePendingLink } from '@/state/pending-link'

export function redirectSystemPath({ path, initial }: { path: string; initial: boolean }): string {
  const target = parseConnectLink(path)
  if (!target) {
    if (!/^(?:https:\/\/codext\.de|remotecontrol:)/i.test(path)) return path
    // Without a path the screen stays as it is, instead of a second home screen on top of it.
    return initial ? '/' : ''
  }
  usePendingLink.setState({ target })
  return '/connect'
}
