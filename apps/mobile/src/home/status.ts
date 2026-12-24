import { locale, t } from '@/i18n'
import { ago, agoDay } from '@/lib/time'
import type { Computer } from '@/state/computers'
import { usePresence } from '@/state/presence'

/** Online or since when not; nothing until the server has answered. */
export function useStatusLine(computer: Computer): { online: boolean; text: string } {
  const presence = usePresence((s) => s.presence[computer.id])
  const waiting = usePresence((s) => !s.asked)
  if (presence?.online) return { online: true, text: t('home.online') }
  if (waiting) return { online: false, text: '' }
  const day = presence?.lastSeen ?? 0
  const connected = computer.lastConnected ?? 0
  if (!day && !connected) return { online: false, text: t('home.offline') }
  const now = Date.now()
  const time = connected >= day ? ago(connected, now, locale, t) : agoDay(day, now, locale, t)
  return { online: false, text: t('home.lastSeen', { time }) }
}
