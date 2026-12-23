import { Redirect, useLocalSearchParams, useRouter } from 'expo-router'
import { useState } from 'react'
import { StyleSheet, View } from 'react-native'

import { t } from '@/i18n'
import { savePassword, updateComputer, useComputers } from '@/state/computers'
import { Button } from '@/ui/Button'
import { Field } from '@/ui/Field'
import { SheetHeader } from '@/ui/SheetHeader'
import { Text } from '@/ui/Text'
import { SHEET_WIDTH } from '@/ui/theme'
import { useSheetPadding } from '@/ui/useSheetPadding'

/** Changes the name or the saved password of a computer. */
export default function Edit() {
  const { id, what } = useLocalSearchParams<{ id: string; what: 'name' | 'password' }>()
  const router = useRouter()
  const paddingBottom = useSheetPadding()
  const computer = useComputers((s) => s.computers.find((c) => c.id === id))
  const naming = what === 'name'
  const [value, setValue] = useState(naming ? (computer?.name ?? '') : '')
  if (!computer) return <Redirect href="/" />

  const name = value.trim()
  const save = () => {
    if (naming) updateComputer(id, { name, renamed: true })
    else savePassword(id, value || null)
    router.back()
  }

  return (
    <View style={{ paddingBottom }}>
      <SheetHeader
        title={t(naming ? 'menu.rename' : 'connect.password')}
        subtitle={naming ? undefined : computer.name}
      />
      <View style={styles.body}>
        <Field
          autoFocus
          value={value}
          onChangeText={setValue}
          placeholder={t(naming ? 'edit.name' : 'connect.password')}
          accessibilityLabel={t(naming ? 'edit.name' : 'connect.password')}
          secureTextEntry={!naming}
          autoCapitalize={naming ? 'words' : 'none'}
          autoCorrect={false}
          autoComplete="off"
          textContentType={naming ? 'none' : 'oneTimeCode'}
          clearButtonMode="while-editing"
          maxLength={naming ? 60 : 256}
          returnKeyType="done"
          onSubmitEditing={() => (!naming || name) && save()}
          testID="value"
        />
        {!naming && (
          <Text kind="footnote" color="muted" style={styles.hint}>
            {t('edit.passwordHint')}
          </Text>
        )}
        <Button title={t('common.save')} disabled={naming && !name} onPress={save} testID="save" />
      </View>
    </View>
  )
}

const styles = StyleSheet.create({
  body: { paddingHorizontal: 20, paddingTop: 10, gap: 16, width: '100%', maxWidth: SHEET_WIDTH, alignSelf: 'center' },
  hint: { marginHorizontal: 4 },
})
