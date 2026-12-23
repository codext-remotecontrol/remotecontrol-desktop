import { useRouter } from 'expo-router'

import type { ConnectTarget } from '@/lib/links'

import { startSession } from './controller'

/** Starts connecting at once and shows the session instead of the sheets that led to it. */
export function useOpenSession() {
  const router = useRouter()
  return ({ id, password, relay }: ConnectTarget, remember = true) => {
    startSession(id, { password, remember, relay })
    if (router.canDismiss()) router.dismissAll()
    router.push('/session')
  }
}
