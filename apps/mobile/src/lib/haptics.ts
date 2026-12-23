import * as Haptics from 'expo-haptics'

import { settings } from '@/state/settings'

export function tick(): void {
  if (settings().haptics) void Haptics.selectionAsync()
}

export function success(): void {
  if (settings().haptics) void Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success)
}
