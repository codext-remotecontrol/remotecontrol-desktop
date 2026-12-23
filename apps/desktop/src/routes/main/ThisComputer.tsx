import { useState } from 'react'
import { Eye, EyeOff, RefreshCw, Smartphone } from 'lucide-react'
import { motion } from 'motion/react'
import { CopyIconButton, IconButton, StatusDot, type DotTone } from '@/components/common'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { formatId } from '@/lib/id'
import { useApp, useT, type TFn } from '@/lib/store'
import type { AppState, Settings } from '@/lib/types'
import { cn } from '@/lib/utils'
import { PhoneDialog } from './PhoneDialog'

function relayLabel(state: AppState, t: TFn): { tone: DotTone; label: string; detail?: string } {
  const r = state.relay
  switch (r.status) {
    case 'online':
      return { tone: 'online', label: t(r.custom ? 'relay.onlineCustom' : 'relay.online') }
    case 'connecting':
      return { tone: 'connecting', label: t('relay.connecting') }
    case 'offline':
      return { tone: 'offline', label: t('relay.offline'), detail: r.error }
    default:
      return { tone: 'error', label: t('relay.error'), detail: r.error }
  }
}

function hint(state: AppState, settings: Settings | null, t: TFn): string {
  if (!settings) return t('main.hint')
  if (settings.acceptIncoming === 'off') return t('main.hintOff')
  if (settings.acceptIncoming === 'password-only') return t('main.hintPasswordOnly')
  return state.oneTimePassword ? t('main.hint') : t('main.hintAsk')
}

function groupOtp(p: string) {
  return p.length > 4 ? `${p.slice(0, Math.ceil(p.length / 2))} ${p.slice(Math.ceil(p.length / 2))}` : p
}

export function ThisComputer({ showHint = true }: { showHint?: boolean }) {
  const t = useT()
  const state = useApp((s) => s.state)
  const settings = useApp((s) => s.settings)
  const [revealed, setRevealed] = useState(() => localStorage.getItem('rc.revealOtp') === '1')
  const [spin, setSpin] = useState(0)
  const [phoneOpen, setPhoneOpen] = useState(false)

  if (!state) return <ThisComputerSkeleton />

  const relay = relayLabel(state, t)
  const otp = state.oneTimePassword
  const off = settings?.acceptIncoming === 'off'
  const customHost = state.relay.custom ? safeHost(state.relay.url) : null

  const toggleReveal = () => {
    const next = !revealed
    setRevealed(next)
    localStorage.setItem('rc.revealOtp', next ? '1' : '0')
  }

  const refresh = async () => {
    setSpin((s) => s + 1)
    try {
      await api.refreshOneTimePassword()
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  return (
    <section aria-labelledby="this-computer" className="flex flex-col">
      <h2 id="this-computer" className="px-1 pb-1.5 text-xs font-semibold text-muted-foreground">
        {t('main.thisComputer')}
      </h2>
      <div className="rounded-[12px] bg-card hairline">
        <div className={cn('px-4 pt-3.5 pb-3', off && 'opacity-55')}>
          <div className="text-xs font-medium text-muted-foreground">{t('main.yourId')}</div>
          <div className="mt-0.5 flex items-center justify-between gap-2">
            <div
              className="selectable font-display text-[30px] leading-[38px] font-semibold tracking-[-0.01em] tabular"
              aria-label={`${t('main.yourId')} ${state.deviceId.split('').join(' ')}`}
            >
              {formatId(state.deviceId)}
            </div>
            <div className="-mr-1 flex items-center">
              {!off && (
                <IconButton label={t('main.phone')} onClick={() => setPhoneOpen(true)}>
                  <Smartphone />
                </IconButton>
              )}
              <CopyIconButton text={state.deviceId} label={t('main.copyId')} copiedMessage={t('main.idCopied')} />
            </div>
          </div>
        </div>
        <div className="mx-4 h-px bg-separator" />
        <div className={cn('px-4 pt-3 pb-3', off && 'opacity-55')}>
          <div className="text-xs font-medium text-muted-foreground">{t('main.otp')}</div>
          {otp ? (
            <div className="mt-0.5 flex items-center justify-between gap-2">
              <div
                className="selectable min-w-0 font-mono text-[20px] leading-[30px] font-medium tracking-[0.04em]"
                aria-label={revealed ? `${t('main.otp')} ${otp.split('').join(' ')}` : t('main.otp')}
              >
                {revealed ? (
                  groupOtp(otp)
                ) : (
                  <span className="tracking-[0.12em] text-muted-foreground">
                    {'•'.repeat(3)} {'•'.repeat(3)}
                  </span>
                )}
              </div>
              <div className="-mr-1 flex items-center">
                <IconButton
                  label={t(revealed ? 'main.otpHide' : 'main.otpShow')}
                  onClick={toggleReveal}
                  aria-pressed={revealed}
                >
                  {revealed ? <EyeOff /> : <Eye />}
                </IconButton>
                <IconButton label={t('main.otpRefresh')} onClick={() => void refresh()}>
                  <motion.span
                    animate={{ rotate: spin * 360 }}
                    transition={{ type: 'spring', stiffness: 160, damping: 18 }}
                    className="inline-flex"
                  >
                    <RefreshCw />
                  </motion.span>
                </IconButton>
                <CopyIconButton text={otp} label={t('main.otpCopy')} copiedMessage={t('main.otpCopied')} />
              </div>
            </div>
          ) : (
            <div className="mt-1 text-sm text-muted-foreground">{t('main.otpOff')}</div>
          )}
        </div>
        <div className="mx-4 h-px bg-separator" />
        <div className="flex items-start gap-2 px-4 py-3" role="status" aria-live="polite">
          <StatusDot tone={relay.tone} className="mt-[5px]" />
          <div className="min-w-0 flex-1">
            <div className="text-sm font-medium">{relay.label}</div>
            {(relay.detail || customHost) && (
              <div className="truncate text-xs text-muted-foreground">{relay.detail ?? customHost}</div>
            )}
          </div>
        </div>
      </div>
      {showHint && (
        <p className="px-1 pt-2 text-xs leading-[16px] text-muted-foreground">
          {hint(state, settings, t)}
          {settings?.directConnections && !off ? ` ${t('main.directOn')}` : ''}
        </p>
      )}
      <PhoneDialog open={phoneOpen} onOpenChange={setPhoneOpen} />
    </section>
  )
}

function safeHost(url: string) {
  try {
    return new URL(url).host
  } catch {
    return url
  }
}

function ThisComputerSkeleton() {
  return (
    <section className="flex flex-col" aria-busy>
      <div className="mb-1.5 h-3 w-24 rounded bg-fill-strong" />
      <div className="space-y-4 rounded-[12px] bg-card p-4 hairline">
        <div className="h-3 w-16 rounded bg-fill-strong" />
        <div
          className="h-8 w-48 rounded-md bg-fill-strong"
          style={{ animation: 'rc-breathe 1.6s ease-in-out infinite' }}
        />
        <div className="h-3 w-28 rounded bg-fill-strong" />
        <div
          className="h-6 w-32 rounded-md bg-fill-strong"
          style={{ animation: 'rc-breathe 1.6s ease-in-out infinite' }}
        />
      </div>
    </section>
  )
}
