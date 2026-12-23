import { locale, t } from '@/i18n'
import { ago } from '@/lib/time'
import type { Computer } from '@/state/computers'
import { usePresence } from '@/state/presence'

/** Online or since when not. Before the first answer it tells when this phone was connected last. */
export function useStatusLine(computer: Computer): { online: boolean; text: string } {
  const presence = usePresence((s) => s.presence[computer.id])
  if (presence?.online) return { online: true, text: t('home.online') }
  const seen = presence?.lastSeen ?? computer.lastConnected
  return {
    online: false,
    text: seen ? t('home.lastSeen', { time: ago(seen, Date.now(), locale, t) }) : t('home.offline'),
  }
}
