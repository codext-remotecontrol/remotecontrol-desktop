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
      accessibilityLabel={[computer.name, status.text].filter(Boolean).join(', ')}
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
        <View style={[styles.name, compact && styles.nameCompact]}>
          <Text kind={compact ? 'callout' : 'headline'} numberOfLines={1} style={styles.nameText}>
            {computer.name}
          </Text>
          {computer.pinned && <Icon name="pin" size={12} color={colors.faint} />}
        </View>
        <View style={[styles.status, !status.text && styles.unknown]}>
          <View style={[styles.dot, { backgroundColor: status.online ? colors.success : colors.faint }]} />
          <Text
            kind="footnote"
            color="muted"
            numberOfLines={1}
            adjustsFontSizeToFit
            minimumFontScale={0.85}
            style={styles.nameText}
          >
            {status.text || ' '}
          </Text>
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
  return (
    <View>
      {link}
      <MenuView
        ref={androidMenu}
        style={[styles.menu, compact && styles.menuCompact]}
        actions={menu.map(({ id, title, symbol, destructive }) => ({ id, title, image: symbol, attributes: { destructive } }))}
        onPressAction={({ nativeEvent }) => menu.find((item) => item.id === nativeEvent.event)?.onPress()}
      >
        <View
          style={styles.menuButton}
          accessible
          accessibilityRole="button"
          accessibilityLabel={`${t('bar.more')}, ${computer.name}`}
          testID={`menu-${computer.id}`}
        >
          <Icon name="more" size={20} color={colors.muted} />
        </View>
      </MenuView>
    </View>
  )
}

const styles = StyleSheet.create({
  card: { borderRadius: 26, borderCurve: 'continuous', overflow: 'hidden' },
  picture: { aspectRatio: 1.6, alignItems: 'center', justifyContent: 'center', overflow: 'hidden' },
  info: { paddingLeft: 18, paddingRight: 56, paddingTop: 12, paddingBottom: 14, gap: 3 },
  infoCompact: { paddingLeft: 14, paddingRight: 14, paddingTop: 10, paddingBottom: 12 },
  name: { flexDirection: 'row', alignItems: 'center', gap: 6 },
  nameCompact: { marginRight: 26 },
  nameText: { flexShrink: 1, flexGrow: 1 },
  status: { flexDirection: 'row', alignItems: 'center', gap: 7 },
  unknown: { opacity: 0 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  menu: { position: 'absolute', right: 8, bottom: 13 },
  menuCompact: { right: 0, bottom: 21 },
  menuButton: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
})
