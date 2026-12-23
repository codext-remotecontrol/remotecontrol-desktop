import { X } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { Spinner } from '@/components/common'
import { toast } from '@/components/toast'
import { toApiError } from '@/lib/api'
import { suggestLoginScreen } from '@/lib/login-screen'
import { finishLoginScreenSuggestion, switchLoginScreen, useLoginScreenSwitch } from '@/lib/login-screen-switch'
import { useApp, useT } from '@/lib/store'

/** Suggests "Available before login" once to people who use this computer unattended. */
export function LoginScreenCard({ allowed }: { allowed: boolean }) {
  const t = useT()
  const state = useApp((s) => s.state)
  const settings = useApp((s) => s.settings)
  const { pending, suggestionDone } = useLoginScreenSwitch()
  const visible = allowed && !suggestionDone && !!state && !!settings && suggestLoginScreen(state, settings)

  const turnOn = async () => {
    try {
      if (await switchLoginScreen(true)) toast(t('beforeLogin.turnedOn'))
    } catch (e) {
      toast(t('settings.saveError', { message: toApiError(e).message }), 'error')
    }
  }

  return (
    <AnimatePresence initial={false}>
      {visible && (
        <motion.section
          key="login-screen"
          initial={{ opacity: 0, y: 6 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, height: 0, marginTop: 0 }}
          transition={{ type: 'spring', stiffness: 420, damping: 36 }}
          aria-labelledby="login-screen-title"
          className="relative mt-4 overflow-hidden rounded-[12px] bg-card hairline"
        >
          <div className="px-4 pt-3 pb-3.5">
            <h2 id="login-screen-title" className="pr-6 text-sm font-semibold">
              {t('beforeLogin.title')}
            </h2>
            <p className="mt-0.5 text-xs leading-[16px] text-muted-foreground">
              {t(
                state?.loginScreen.notes.includes('disk-encryption')
                  ? 'beforeLogin.suggestDisk'
                  : 'beforeLogin.suggest',
              )}
            </p>
            <Button
              size="sm"
              variant="tinted"
              className="mt-2.5"
              onClick={() => void turnOn()}
              disabled={pending !== null}
            >
              {pending !== null && <Spinner className="size-3.5" />}
              {t('beforeLogin.turnOn')}
            </Button>
          </div>
          <Button
            variant="quiet"
            size="icon-xs"
            aria-label={t('beforeLogin.dismiss')}
            onClick={finishLoginScreenSuggestion}
            className="absolute top-2 right-2"
          >
            <X />
          </Button>
        </motion.section>
      )}
    </AnimatePresence>
  )
}
