import { parseConnectLink } from '@/lib/links'
import { usePendingLink } from '@/state/pending-link'

export function redirectSystemPath({ path }: { path: string; initial: boolean }): string {
  const target = parseConnectLink(path)
  if (!target) return /^(?:https:\/\/codext\.de|remotecontrol:)/i.test(path) ? '/' : path
  usePendingLink.setState({ target })
  return '/connect'
}
