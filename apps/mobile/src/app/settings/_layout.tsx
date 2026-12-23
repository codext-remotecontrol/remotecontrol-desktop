import { Stack, useRouter } from 'expo-router'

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
          ...headerButtons([{ icon: 'close', label: t('common.close'), onPress: () => router.dismiss() }]),
        }}
      />
      <Stack.Screen name="server" options={{ title: t('settings.server') }} />
      <Stack.Screen name="licences" options={{ title: t('settings.licences') }} />
    </Stack>
  )
}
