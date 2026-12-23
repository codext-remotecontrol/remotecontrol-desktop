import { useRouter } from 'expo-router'
import { Alert } from 'react-native'

import { t } from '@/i18n'
import type { ConnectTarget } from '@/lib/links'
import { DEFAULT_RELAY, relayHost } from '@/lib/relay'
import { findComputer } from '@/state/computers'
import { settings } from '@/state/settings'

import { startSession } from './controller'

/** Starts connecting at once and shows the session instead of the sheets that led to it. */
export function useOpenSession() {
  const router = useRouter()
  return ({ id, password, relay }: ConnectTarget, remember = true, onCancel?: () => void) => {
    const open = () => {
      startSession(id, { password, remember, relay })
      if (router.canDismiss()) router.dismissAll()
      router.push('/session')
    }
    // From then on that server sees when this computer is used, so a code must not switch it silently.
    const known = findComputer(id)
    if (!known || !relay || relay === (known.relay ?? settings().relayUrl ?? DEFAULT_RELAY)) return open()
    Alert.alert(
      t('connect.otherServer', { name: known.name }),
      t('connect.otherServerText', { relay: relayHost(relay) }),
      [
        { text: t('common.cancel'), style: 'cancel', onPress: onCancel },
        { text: t('common.connect'), onPress: open },
      ],
      { onDismiss: onCancel },
    )
  }
}
