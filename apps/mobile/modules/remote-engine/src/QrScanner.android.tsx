import { requireNativeView } from 'expo'
import type { ViewProps } from 'react-native'

import type { QrScannerProps } from './QrScanner.types'

type NativeProps = ViewProps & { onCode: (e: { nativeEvent: { data: string } }) => void }

// expo-camera reads codes with Google's ML Kit, which reports to Google. Ours stays on the phone.
const NativeQrScanner = requireNativeView<NativeProps>('RemoteEngine', 'QrScannerView')

export function QrScanner({ onCode, ...view }: QrScannerProps) {
  return <NativeQrScanner {...view} onCode={(e) => onCode(e.nativeEvent.data)} />
}
