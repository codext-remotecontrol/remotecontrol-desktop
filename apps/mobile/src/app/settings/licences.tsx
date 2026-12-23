import { openBrowserAsync } from 'expo-web-browser'

import { Group, Row } from '@/ui/Group'
import { Page } from '@/ui/Page'

const MIT = 'MIT'
const LICENCES: [name: string, licence: string, url: string][] = [
  ['RemoteControl', MIT, 'https://github.com/codext-remotecontrol/remotecontrol-desktop'],
  ['React Native', MIT, 'https://github.com/facebook/react-native'],
  ['Expo', MIT, 'https://github.com/expo/expo'],
  ['React Native Reanimated', MIT, 'https://github.com/software-mansion/react-native-reanimated'],
  ['React Native Gesture Handler', MIT, 'https://github.com/software-mansion/react-native-gesture-handler'],
  ['React Native Screens', MIT, 'https://github.com/software-mansion/react-native-screens'],
  ['React Native Keyboard Controller', MIT, 'https://github.com/kirillzyusko/react-native-keyboard-controller'],
  ['React Native SVG', MIT, 'https://github.com/software-mansion/react-native-svg'],
  ['Zustand', MIT, 'https://github.com/pmndrs/zustand'],
  ['Opus', 'BSD', 'https://opus-codec.org/license/'],
  ['Tokio', MIT, 'https://github.com/tokio-rs/tokio'],
  ['rustls', 'Apache 2.0', 'https://github.com/rustls/rustls'],
  ['RustCrypto', 'Apache 2.0', 'https://github.com/RustCrypto'],
  ['ZXing', 'Apache 2.0', 'https://github.com/zxing/zxing'],
]

export default function Licences() {
  return (
    <Page>
      <Group>
        {LICENCES.map(([name, licence, url]) => (
          <Row key={name} label={name} value={licence} onPress={() => void openBrowserAsync(url)} />
        ))}
      </Group>
    </Page>
  )
}
