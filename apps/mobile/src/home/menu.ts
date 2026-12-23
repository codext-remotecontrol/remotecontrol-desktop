import { useRouter } from 'expo-router'
import { Alert, Platform } from 'react-native'

import { t } from '@/i18n'
import { type Computer, forgetComputer, updateComputer } from '@/state/computers'
import { wakeComputer } from '@/state/presence'
import { toast } from '@/state/toast'

export type MenuItem = { id: string; title: string; symbol: MenuSymbol; destructive?: boolean; onPress: () => void }
type MenuSymbol = 'pencil' | 'pin' | 'pin.slash' | 'key' | 'power' | 'trash'

export async function wake(computer: Pick<Computer, 'name' | 'macs'>): Promise<void> {
  try {
    await wakeComputer(computer.macs)
    toast(t('home.woken', { name: computer.name }))
  } catch {
    toast(t('home.wakeFailed', { name: computer.name }))
  }
}

/** iOS does not let apps send the broadcasts that wake a computer. */
export const canWake = (computer: Pick<Computer, 'macs'> | undefined): boolean =>
  Platform.OS === 'android' && !!computer && computer.macs.length > 0

export function useComputerMenu(computer: Computer): MenuItem[] {
  const router = useRouter()
  const { id, name, pinned, hasPassword } = computer
  const forget = () =>
    Alert.alert(t('forget.title', { name }), t('forget.body'), [
      { text: t('common.cancel'), style: 'cancel' },
      { text: t('menu.forget'), style: 'destructive', onPress: () => forgetComputer(id) },
    ])
  return [
    {
      id: 'rename',
      title: t('menu.rename'),
      symbol: 'pencil',
      onPress: () => router.push({ pathname: '/edit', params: { id, what: 'name' } }),
    },
    {
      id: 'pin',
      title: t(pinned ? 'menu.unpin' : 'menu.pin'),
      symbol: pinned ? 'pin.slash' : 'pin',
      onPress: () => updateComputer(id, { pinned: !pinned }),
    },
    {
      id: 'password',
      title: t(hasPassword ? 'menu.changePassword' : 'menu.savePassword'),
      symbol: 'key',
      onPress: () => router.push({ pathname: '/edit', params: { id, what: 'password' } }),
    },
    ...(canWake(computer)
      ? [{ id: 'wake', title: t('menu.wake'), symbol: 'power' as const, onPress: () => void wake(computer) }]
      : []),
    { id: 'forget', title: t('menu.forget'), symbol: 'trash', destructive: true, onPress: forget },
  ]
}
