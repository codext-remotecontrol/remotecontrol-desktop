import '@/session/start'

import {
  DarkTheme,
  DefaultTheme,
  type NativeStackNavigationOptions,
  Stack,
  type Theme,
  ThemeProvider,
} from 'expo-router'
import { StatusBar } from 'expo-status-bar'
import * as SystemUI from 'expo-system-ui'
import { useEffect } from 'react'
import { Platform, useColorScheme } from 'react-native'
import { GestureHandlerRootView } from 'react-native-gesture-handler'
import { KeyboardProvider } from 'react-native-keyboard-controller'

import { AppLock } from '@/home/AppLock'
import { t } from '@/i18n'
import { NativeTheme } from '@/ui/NativeTheme'
import { type Colors, systemColors } from '@/ui/theme'
import { Toast } from '@/ui/Toast'

export const unstable_settings = { anchor: 'index' }

const navigationTheme = (base: Theme, colors: Colors): Theme => ({
  ...base,
  colors: {
    ...base.colors,
    primary: colors.primary,
    background: colors.background,
    card: colors.background,
    text: colors.text,
    border: colors.separator,
  },
})

const themes = {
  light: navigationTheme(DefaultTheme, systemColors.light),
  dark: navigationTheme(DarkTheme, systemColors.dark),
}

/** On iOS the navigator decides about the status bar and never asks <StatusBar>, which is there for Android. */
const statusBar = (options: Pick<NativeStackNavigationOptions, 'statusBarHidden' | 'statusBarStyle'>) =>
  Platform.OS === 'ios' ? { ...options, statusBarAnimation: 'fade' as const } : {}

const sheet: NativeStackNavigationOptions = {
  presentation: 'formSheet',
  headerShown: false,
  sheetGrabberVisible: true,
  sheetCornerRadius: Platform.OS === 'android' ? 28 : undefined,
}

export default function Layout() {
  const scheme = useColorScheme() === 'dark' ? 'dark' : 'light'
  const { background } = systemColors[scheme]

  // Opaque: through glass the picture behind would make the text hard to read.
  const contentStyle = { backgroundColor: background }
  const fitted: NativeStackNavigationOptions = { ...sheet, contentStyle, sheetAllowedDetents: 'fitToContents' }
  // With two heights Android lays the content out for the taller one, so its bottom would be off the screen. A sheet
  // with room above it moves up with the keyboard, and what stands on the keyboard would be too high.
  const tall: NativeStackNavigationOptions = {
    ...sheet,
    contentStyle,
    sheetAllowedDetents: Platform.OS === 'android' ? [1] : [0.65, 1],
  }

  useEffect(() => void SystemUI.setBackgroundColorAsync(background), [background])

  return (
    <GestureHandlerRootView style={{ flex: 1 }}>
      <KeyboardProvider>
        <ThemeProvider value={themes[scheme]}>
          <StatusBar style="auto" />
          <NativeTheme>
            <Stack>
              <Stack.Screen
                name="index"
                options={{ title: t('home.title'), headerLargeTitleEnabled: true, headerShadowVisible: false }}
              />
              <Stack.Screen name="connect" options={fitted} />
              <Stack.Screen
                name="scan"
                options={{ presentation: 'fullScreenModal', headerShown: false, ...statusBar({ statusBarStyle: 'light' }) }}
              />
              <Stack.Screen name="edit" options={fitted} />
              <Stack.Screen
                name="session/index"
                options={{
                  headerShown: false,
                  gestureEnabled: false,
                  autoHideHomeIndicator: true,
                  navigationBarHidden: true,
                  animation: Platform.OS === 'android' ? 'fade' : undefined,
                  contentStyle: { backgroundColor: '#000000' },
                  ...statusBar({ statusBarHidden: true }),
                }}
              />
              <Stack.Screen name="session/more" options={fitted} />
              <Stack.Screen name="session/files" options={tall} />
              <Stack.Screen name="session/chat" options={tall} />
              <Stack.Screen name="session/gestures" options={fitted} />
              <Stack.Screen name="settings" options={{ presentation: 'modal', headerShown: false }} />
            </Stack>
          </NativeTheme>
          <Toast />
          <AppLock />
        </ThemeProvider>
      </KeyboardProvider>
    </GestureHandlerRootView>
  )
}
