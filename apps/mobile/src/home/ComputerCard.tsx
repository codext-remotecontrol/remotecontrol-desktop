import { MenuView, type MenuComponentRef } from '@expo/ui/community/menu'
import { Image } from 'expo-image'
import { Link } from 'expo-router'
import { useRef } from 'react'
import { Platform, Pressable, StyleSheet, View } from 'react-native'

import { t } from '@/i18n'
import { osIcon } from '@/lib/os'
import { startSession } from '@/session/controller'
import type { Computer } from '@/state/computers'
import { pictureUri } from '@/state/pictures'
import { Icon } from '@/ui/Icon'
import { Text } from '@/ui/Text'
import { useColors } from '@/ui/theme'

import { useComputerMenu } from './menu'
import { useStatusLine } from './status'

export function ComputerCard({ computer, compact }: { computer: Computer; compact: boolean }) {
  const colors = useColors()
  const menu = useComputerMenu(computer)
  const status = useStatusLine(computer)
  const androidMenu = useRef<MenuComponentRef>(null)

  const card = (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${computer.name}, ${status.text}`}
      accessibilityHint={t('common.connect')}
      onLongPress={Platform.OS === 'android' ? () => androidMenu.current?.show() : undefined}
      android_ripple={{ color: colors.press }}
      testID={`computer-${computer.id}`}
      style={{ ...styles.card, backgroundColor: colors.card }}
    >
      <Link.AppleZoom>
        <View style={{ ...styles.picture, backgroundColor: colors.fill }}>
          {computer.picture ? (
            <Image
              source={pictureUri(computer.picture)}
              style={StyleSheet.absoluteFill}
              contentFit="cover"
              transition={150}
              accessible={false}
            />
          ) : (
            <Icon name={osIcon(computer.os)} size={compact ? 32 : 44} color={colors.faint} weight="light" />
          )}
        </View>
      </Link.AppleZoom>
      <View style={[styles.info, compact && styles.infoCompact]}>
        <View style={styles.name}>
          <Text kind={compact ? 'callout' : 'headline'} numberOfLines={1} style={styles.nameText}>
            {computer.name}
          </Text>
          {computer.pinned && <Icon name="pin" size={12} color={colors.faint} />}
        </View>
        <View style={styles.status}>
          <View style={[styles.dot, { backgroundColor: status.online ? colors.success : colors.faint }]} />
          <Text kind="footnote" color="muted" numberOfLines={1} style={styles.nameText}>
            {status.text}
          </Text>
          {!compact && computer.picture && (
            <Icon name={osIcon(computer.os)} size={16} color={colors.muted} weight="regular" />
          )}
        </View>
      </View>
    </Pressable>
  )

  const link = (
    <Link href="/session" asChild onPress={() => startSession(computer.id)}>
      <Link.Trigger>{card}</Link.Trigger>
      <Link.Menu>
        {menu.map((item) => (
          <Link.MenuAction key={item.id} icon={item.symbol} destructive={item.destructive} onPress={item.onPress}>
            {item.title}
          </Link.MenuAction>
        ))}
      </Link.Menu>
    </Link>
  )
  if (Platform.OS !== 'android') return link
  // The menu shrinks to the natural size of what is inside, so it opens from a point instead of holding the card.
  return (
    <View>
      {link}
      <MenuView
        ref={androidMenu}
        style={styles.menu}
        actions={menu.map(({ id, title, destructive }) => ({ id, title, attributes: { destructive } }))}
        onPressAction={({ nativeEvent }) => menu.find((item) => item.id === nativeEvent.event)?.onPress()}
      >
        <View style={styles.menuPoint} />
      </MenuView>
    </View>
  )
}

const styles = StyleSheet.create({
  card: { borderRadius: 26, borderCurve: 'continuous', overflow: 'hidden' },
  picture: { aspectRatio: 1.6, alignItems: 'center', justifyContent: 'center', overflow: 'hidden' },
  info: { paddingHorizontal: 18, paddingTop: 12, paddingBottom: 14, gap: 3 },
  infoCompact: { paddingHorizontal: 14, paddingTop: 10, paddingBottom: 12 },
  name: { flexDirection: 'row', alignItems: 'center', gap: 6 },
  nameText: { flexShrink: 1, flexGrow: 1 },
  status: { flexDirection: 'row', alignItems: 'center', gap: 7 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  menu: { position: 'absolute', left: 18, bottom: 60 },
  menuPoint: { width: 1, height: 1 },
})
