import { useEffect, useState } from 'react'
import { FlatList, StyleSheet, useWindowDimensions, View } from 'react-native'
import { KeyboardAvoidingView } from 'react-native-keyboard-controller'
import { useSafeAreaInsets } from 'react-native-safe-area-context'

import { t } from '@/i18n'
import { command } from '@/session/controller'
import { atLoginScreen } from '@/session/covering'
import type { ChatMessage } from '@/session/state'
import { useSession, useSessionName } from '@/session/store'
import { Field } from '@/ui/Field'
import { IconButton } from '@/ui/IconButton'
import { SheetHeader } from '@/ui/SheetHeader'
import { Text } from '@/ui/Text'
import { GUTTER, SHEET_WIDTH, useColors } from '@/ui/theme'

function Bubble({ message }: { message: ChatMessage }) {
  const colors = useColors()
  const mine = message.from === 'me'
  return (
    <View
      style={[
        styles.bubble,
        mine ? styles.mine : styles.theirs,
        { backgroundColor: mine ? colors.primary : colors.card },
      ]}
    >
      <Text selectable style={mine && styles.mineText}>
        {message.text}
      </Text>
    </View>
  )
}

export default function Chat() {
  const colors = useColors()
  const insets = useSafeAreaInsets()
  const name = useSessionName()
  const chat = useSession((s) => s.chat)
  const connected = useSession((s) => s.status === 'connected' && !atLoginScreen(s.host))
  const [text, setText] = useState('')
  const { fontScale } = useWindowDimensions()
  // A cleared multiline field keeps its height until the next letter.
  const maxHeight = text ? 120 : Math.max(44, 22 + 21 * Math.min(fontScale, 1.5))

  useEffect(() => useSession.setState({ unread: 0 }), [chat.length])

  const message = text.trim()
  const send = () => {
    if (!message) return
    command({ t: 'chat', text: message })
    setText('')
  }

  return (
    <View style={styles.page} collapsable={false}>
      <SheetHeader title={t('chat.title')} subtitle={name} />
      <KeyboardAvoidingView
        behavior="padding"
        style={styles.page}
        automaticOffset
        keyboardVerticalOffset={-Math.max(0, insets.bottom - 12)}
      >
        <FlatList
          inverted
          data={[...chat].reverse()}
          keyExtractor={(m, i) => `${m.ts}-${chat.length - i}`}
          renderItem={({ item }) => <Bubble message={item} />}
          keyboardDismissMode="interactive"
          contentContainerStyle={styles.list}
          style={styles.page}
          ListEmptyComponent={
            <Text kind="callout" color="muted" center style={styles.empty}>
              {t('chat.empty', { name })}
            </Text>
          }
        />
        <View style={[styles.compose, { paddingBottom: Math.max(insets.bottom, 12) }]}>
          <Field
            value={text}
            onChangeText={setText}
            placeholder={t('chat.placeholder')}
            accessibilityLabel={t('chat.placeholder')}
            multiline
            autoFocus={chat.length === 0}
            style={[styles.input, { maxHeight, backgroundColor: colors.card }]}
            testID="message"
          />
          <IconButton
            icon="send"
            size={20}
            label={t('chat.send')}
            color="#ffffff"
            disabled={!message || !connected}
            onPress={send}
            style={[styles.send, { backgroundColor: colors.primary }]}
            testID="send"
          />
        </View>
      </KeyboardAvoidingView>
    </View>
  )
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  list: { width: '100%', maxWidth: SHEET_WIDTH, alignSelf: 'center', padding: GUTTER, gap: 8, flexGrow: 1 },
  empty: { paddingHorizontal: 24, paddingVertical: 32 },
  bubble: { maxWidth: '80%', borderRadius: 20, borderCurve: 'continuous', paddingHorizontal: 15, paddingVertical: 9 },
  mine: { alignSelf: 'flex-end' },
  theirs: { alignSelf: 'flex-start' },
  mineText: { color: '#ffffff' },
  compose: {
    width: '100%',
    maxWidth: SHEET_WIDTH,
    alignSelf: 'center',
    flexDirection: 'row',
    alignItems: 'flex-end',
    gap: 10,
    paddingHorizontal: GUTTER,
    paddingTop: 8,
  },
  input: { flex: 1, minHeight: 44, borderRadius: 22, paddingTop: 11, paddingBottom: 11 },
  send: { borderRadius: 22 },
})
