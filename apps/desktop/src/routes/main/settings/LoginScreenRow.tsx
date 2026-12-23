import { useState } from 'react'
import { Info, TriangleAlert } from 'lucide-react'
import { Switch } from '@/components/ui/switch'
import { Spinner } from '@/components/common'
import { toast } from '@/components/toast'
import { toApiError } from '@/lib/api'
import { loginScreenNotes } from '@/lib/login-screen'
import { switchLoginScreen, useLoginScreenSwitch } from '@/lib/login-screen-switch'
import { useApp, useT } from '@/lib/store'
import { PermanentPasswordDialog } from './PermanentPasswordDialog'
import { Row } from './primitives'

export function LoginScreenRow({ locked }: { locked: boolean }) {
  const t = useT()
  const state = useApp((s) => s.state)
  const pending = useLoginScreenSwitch((s) => s.pending)
  const [pwOpen, setPwOpen] = useState(false)
  if (!state) return null

  const { state: mode } = state.loginScreen
  const usable = mode === 'on' || mode === 'off'
  const turn = async (on: boolean) => {
    try {
      await switchLoginScreen(on)
    } catch (e) {
      const { code, message } = toApiError(e)
      if (code === 'password-needed') setPwOpen(true)
      else toast(t('settings.saveError', { message }), 'error')
    }
  }

  return (
    <>
      <Row
        label={t('beforeLogin.title')}
        hint={
          <>
            {t(pending === null ? 'beforeLogin.hint' : 'beforeLogin.waiting')}
            {loginScreenNotes(state, t).map(({ tone, text }) => (
              <span key={text} className="mt-1.5 flex gap-1.5">
                {tone === 'warning' ? (
                  <TriangleAlert className="mt-px size-3.5 shrink-0 text-warning" strokeWidth={1.75} aria-hidden />
                ) : (
                  <Info className="mt-px size-3.5 shrink-0" strokeWidth={1.75} aria-hidden />
                )}
                {text}
              </span>
            ))}
          </>
        }
      >
        {pending !== null && <Spinner className="size-3.5 text-muted-foreground" />}
        <Switch
          disabled={locked || !usable || pending !== null}
          checked={pending ?? mode === 'on'}
          onCheckedChange={(on) => (on && !state.permanentPasswordSet ? setPwOpen(true) : void turn(on))}
          aria-label={t('beforeLogin.title')}
          aria-busy={pending !== null}
        />
      </Row>
      <PermanentPasswordDialog
        open={pwOpen}
        onOpenChange={setPwOpen}
        reason={t('beforeLogin.needsPassword')}
        onSaved={() => void turn(true)}
      />
    </>
  )
}
