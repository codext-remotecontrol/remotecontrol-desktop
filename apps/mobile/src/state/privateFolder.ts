import { Paths } from 'expo-file-system'

import { RemoteEngine } from '@/engine'

/** For what only this app may read: on iOS the Files app and a trusted computer see the documents folder. */
export const privateFolder = (RemoteEngine.privateDir ?? Paths.document.uri).replace(/\/$/, '')
