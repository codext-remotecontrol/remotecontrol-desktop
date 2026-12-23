import type { ViewProps } from 'react-native'

/** The back camera, looking for QR codes. Needs the camera permission (expo-camera's `useCameraPermissions`). */
export type QrScannerProps = ViewProps & { onCode: (data: string) => void }
