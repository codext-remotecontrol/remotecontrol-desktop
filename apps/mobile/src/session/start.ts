import Constants from 'expo-constants'

import { RemoteEngine } from '@/engine'
import { applyAppearance } from '@/state/appearance'
import { settings } from '@/state/settings'

import { listenToSessions } from './controller'

RemoteEngine.initialize({
  deviceName: settings().deviceName,
  appVersion: Constants.expoConfig?.version ?? '1.0.0',
})
listenToSessions()
applyAppearance(settings().appearance)
