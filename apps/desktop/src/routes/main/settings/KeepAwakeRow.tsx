import { useState } from 'react'
import { Switch } from '@/components/ui/switch'
import { Spinner } from '@/components/common'
import { toast } from '@/components/toast'
import { toApiError } from '@/lib/api'
import { keepAwakeNote } from '@/lib/keep-awake'
import { useApp, useT } from '@/lib/store'
import { Row, RowNote } from './primitives'

export function KeepAwakeRow() {
  const t = useT()
  const state = useApp((s) => s.state)
  const on = useApp((s) => s.settings?.keepAwake ?? false)
  const patchSettings = useApp((s) => s.patchSettings)
  const [pending, setPending] = useState(false)
  if (!state) return null

  const turn = async (keepAwake: boolean) => {
    setPending(true)
    try {
      await patchSettings({ keepAwake })
    } catch (e) {
      const { code, message } = toApiError(e)
      if (code !== 'cancelled') toast(t('settings.saveError', { message }), 'error')
    } finally {
      setPending(false)
    }
  }

  const note = pending ? undefined : keepAwakeNote(state, on, t)
  return (
    <Row
      label={t('awake.title')}
      hint={
        <>
          {t(pending ? 'awake.waiting' : state.keepAwake.hasLid ? 'awake.hintLid' : 'awake.hint')}
          {note && <RowNote tone={note.tone}>{note.text}</RowNote>}
        </>
      }
    >
      {pending && <Spinner className="size-3.5 text-muted-foreground" />}
      <Switch
        disabled={pending}
        checked={on}
        onCheckedChange={(v) => void turn(v)}
        aria-label={t('awake.title')}
        aria-busy={pending}
      />
    </Row>
  )
}
