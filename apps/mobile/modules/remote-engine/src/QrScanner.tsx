import { CameraView } from 'expo-camera'

import type { QrScannerProps } from './QrScanner.types'

export function QrScanner({ onCode, ...view }: QrScannerProps) {
  return (
    <CameraView
      {...view}
      facing="back"
      barcodeScannerSettings={{ barcodeTypes: ['qr'] }}
      onBarcodeScanned={({ data }) => onCode(data)}
    />
  )
}
