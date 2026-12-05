import { useRef, useState } from 'react'
import { AlertCircle, ArrowRight, ChevronRight } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { Spinner } from '@/components/common'
import { api, toApiError } from '@/lib/api'
import { extractIdFromText, formatIdInput, validateIdDigits } from '@/lib/id'
import { useApp, useT, type TFn } from '@/lib/store'
import { cn } from '@/lib/utils'

export async function connectTo(id: string, t: TFn, password?: string, remember?: boolean): Promise<string | null> {
  try {
    localStorage.setItem('rc.connectAt', String(Date.now()))
    await api.connect(id, password || undefined, remember)
    return null
  } catch (e) {
    const err = toApiError(e)
    if (err.code === 'offline') return t('connect.err.offline')
    if (err.code === 'invalid-id') return t('connect.err.incomplete')
    return t('connect.err.generic', { message: err.message })
  }
}

export function ConnectCard() {
  const t = useT()
  const ownId = useApp((s) => s.state?.deviceId)
  const [value, setValue] = useState('')
  const [digits, setDigits] = useState('')
  const [usePassword, setUsePassword] = useState(false)
  const [password, setPassword] = useState('')
  const [remember, setRemember] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const inputRef = useRef<HTMLInputElement>(null)

  const apply = (raw: string, caret: number) => {
    const r = formatIdInput(raw, caret)
    setValue(r.value)
    setDigits(r.digits)
    setError(null)
    requestAnimationFrame(() => {
      const el = inputRef.current
      if (el && document.activeElement === el) el.setSelectionRange(r.caret, r.caret)
    })
  }

  const submit = async () => {
    if (busy) return
    const problem = validateIdDigits(digits)
    if (problem) {
      setError(problem === 'leading-zero' ? t('connect.err.leadingZero') : t('connect.err.incomplete'))
      inputRef.current?.focus()
      return
    }
    if (digits === ownId) {
      setError(t('connect.err.self'))
      return
    }
    setBusy(true)
    setError(null)
    const failure = await connectTo(digits, t, usePassword ? password : undefined, usePassword && remember)
    setBusy(false)
    if (failure) setError(failure)
    else setPassword('')
  }

  return (
    <section aria-labelledby="connect-title">
      <h2 id="connect-title" className="px-1 pb-1.5 text-xs font-semibold text-muted-foreground">
        {t('connect.title')}
      </h2>
      <form
        className="rounded-[12px] bg-card p-3 hairline"
        onSubmit={(e) => {
          e.preventDefault()
          void submit()
        }}
        noValidate
      >
        <label htmlFor="partner-id" className="sr-only">
          {t('connect.idLabel')}
        </label>
        <div className="flex items-center gap-2">
          <input
            id="partner-id"
            ref={inputRef}
            value={value}
            inputMode="numeric"
            autoComplete="off"
            spellCheck={false}
            placeholder="123 456 789"
            aria-invalid={!!error}
            aria-describedby={error ? 'connect-error' : 'connect-sub'}
            onChange={(e) => apply(e.target.value, e.target.selectionStart ?? e.target.value.length)}
            onPaste={(e) => {
              const text = e.clipboardData.getData('text')
              const found = extractIdFromText(text)
              if (found) {
                e.preventDefault()
                apply(found, found.length)
              }
            }}
            className={cn(
              'h-11 min-w-0 flex-1 rounded-[9px] bg-fill px-3.5 font-display text-[22px] font-medium tracking-[0.01em] tabular outline-none transition-[box-shadow,background-color] duration-150 placeholder:text-tertiary/70 focus:bg-card focus:shadow-[0_0_0_1px_var(--primary),0_0_0_4px_var(--ring)]',
              error &&
                'shadow-[0_0_0_1px_var(--destructive)] focus:shadow-[0_0_0_1px_var(--destructive),0_0_0_4px_color-mix(in_srgb,var(--destructive)_25%,transparent)]',
            )}
          />
          <Button type="submit" size="xl" className="min-w-[116px]" disabled={busy}>
            {busy ? <Spinner className="size-4" /> : null}
            {busy ? t('connect.connecting') : t('connect.button')}
            {!busy && <ArrowRight className="size-4 opacity-80" />}
          </Button>
        </div>
        <AnimatePresence initial={false}>
          {error && (
            <motion.p
              id="connect-error"
              role="alert"
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: 'auto' }}
              exit={{ opacity: 0, height: 0 }}
              transition={{ duration: 0.18 }}
              className="overflow-hidden"
            >
              <span className="flex items-start gap-1.5 px-1 pt-2 text-xs font-medium text-destructive">
                <AlertCircle className="mt-px size-3.5 shrink-0" />
                {error}
              </span>
            </motion.p>
          )}
        </AnimatePresence>
        <div className="mt-1.5 flex items-center justify-between">
          <button
            type="button"
            aria-expanded={usePassword}
            aria-controls="connect-password"
            onClick={() => setUsePassword((v) => !v)}
            className="-ml-1 inline-flex h-6 items-center gap-1 rounded-[6px] px-1.5 text-xs font-medium text-muted-foreground outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/60"
          >
            <ChevronRight className={cn('size-3.5 transition-transform duration-200', usePassword && 'rotate-90')} />
            {t('connect.usePassword')}
          </button>
          <span id="connect-sub" className="text-[11px] text-tertiary">
            {t('connect.subtitle')}
          </span>
        </div>
        <AnimatePresence initial={false}>
          {usePassword && (
            <motion.div
              id="connect-password"
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: 'auto' }}
              exit={{ opacity: 0, height: 0 }}
              transition={{ type: 'spring', stiffness: 420, damping: 38 }}
              className="overflow-hidden"
            >
              <div className="flex items-center gap-3 px-0.5 pt-2 pb-0.5">
                <Input
                  type="password"
                  aria-label={t('connect.password')}
                  placeholder={t('connect.passwordPlaceholder')}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  autoComplete="off"
                  className="flex-1"
                  autoFocus
                />
                <label className="flex items-center gap-2 text-xs text-muted-foreground">
                  <Switch size="sm" checked={remember} onCheckedChange={setRemember} />
                  {t('connect.remember')}
                </label>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </form>
    </section>
  )
}
