import { Stack, useRouter } from 'expo-router'
import { Platform } from 'react-native'

import { t } from '@/i18n'
import { headerButtons } from '@/ui/header'

export default function SettingsLayout() {
  const router = useRouter()
  return (
    <Stack screenOptions={{ headerShadowVisible: false, headerBackButtonDisplayMode: 'minimal' }}>
      <Stack.Screen
        name="index"
        options={{
          title: t('settings.title'),
          // Android has its back arrow here.
          ...(Platform.OS === 'ios' &&
            headerButtons([{ icon: 'close', label: t('common.close'), onPress: () => router.dismiss() }])),
        }}
      />
      <Stack.Screen name="server" options={{ title: t('settings.server') }} />
      <Stack.Screen name="licences" options={{ title: t('settings.licences') }} />
    </Stack>
  )
}
