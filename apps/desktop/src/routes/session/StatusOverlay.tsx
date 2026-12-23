import { useState, type ReactNode } from 'react'
import {
  Ban,
  Clock,
  CloudOff,
  KeyRound,
  LogOut,
  PlugZap,
  ShieldAlert,
  ShieldCheck,
  TimerOff,
  Unplug,
  UserX,
  WifiOff,
} from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { DeviceTile } from '@/components/common'
import { authCode } from '@/lib/format'
import { formatId } from '@/lib/id'
import { useT, type TFn } from '@/lib/store'
import type { CloseCode } from '@/lib/types'
import { useSession } from './store'

export type OverlayActions = {
  cancel: () => void
  reconnect: () => void
  closeWindow: () => void
  retryWithPassword: (password: string, remember: boolean) => void
  trustNewKey: () => void
  secondFactor: (code: string, trust: boolean) => void
}

const CLOSE_ICON: Record<CloseCode, typeof Ban> = {
  offline: CloudOff,
  'wrong-password': KeyRound,
  'password-required': KeyRound,
  'locked-out': Clock,
  denied: UserX,
  'host-key-changed': ShieldAlert,
  timeout: TimerOff,
  version: PlugZap,
  network: WifiOff,
  'peer-left': Unplug,
  'closed-by-host': LogOut,
  'closed-by-me': Unplug,
}

export function StatusOverlay({ actions }: { actions: OverlayActions }) {
  const t = useT()
  const status = useSession((s) => s.status)
  const firstFrame = useSession((s) => s.firstFrame)
  const show = status !== 'connected' || !firstFrame
  return (
    <AnimatePresence>
      {show && (
        <motion.div
          key="overlay"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.2 }}
          className="absolute inset-0 z-20 flex items-center justify-center p-6"
        >
          <OverlayCard actions={actions} t={t} />
        </motion.div>
      )}
    </AnimatePresence>
  )
}

function OverlayCard({ actions, t }: { actions: OverlayActions; t: TFn }) {
  const status = useSession((s) => s.status)
  const sas = useSession((s) => s.sas)
  const code = useSession((s) => s.closeCode)
  const host = useSession((s) => s.host)
  const deviceId = useSession((s) => s.deviceId)
  const everConnected = useSession((s) => s.everConnected)
  const savedName = useSession((s) => s.savedName)
  const savedOs = useSession((s) => s.savedOs)
  const codePrompts = useSession((s) => s.codePrompts)
  const name = host?.name ?? savedName ?? (deviceId ? formatId(deviceId) : '')
  const os = host?.os ?? savedOs ?? undefined

  if (status === 'connected') {
    return (
      <Card>
        <Pulse os={os} />
        <Title>{t('session.waitingPicture')}</Title>
        <Sub>{t('session.connectedTo', { name })}</Sub>
      </Card>
    )
  }

  if (status === 'connecting' || status === 'handshaking' || status === 'reconnecting') {
    return (
      <Card>
        <Pulse os={os} />
        <Title>{status === 'reconnecting' ? t('session.reconnecting') : t('session.connecting', { name })}</Title>
        <Sub>
          {status === 'handshaking' ? t('session.handshaking') : <span className="tabular">{formatId(deviceId)}</span>}
        </Sub>
        <Actions>
          <Button variant="secondary" onClick={actions.cancel}>
            {t('session.cancel')}
          </Button>
        </Actions>
      </Card>
    )
  }

  if (status === 'awaiting-code') {
    return <CodeCard key={codePrompts} name={name} actions={actions} t={t} />
  }

  if (status === 'restarting' || status === 'switching') {
    return (
      <Card>
        <Pulse os={os} />
        <Title>{t(`session.${status}`, { name })}</Title>
        <Sub>{t(`session.${status}Body`, { name })}</Sub>
        <Actions>
          <Button variant="secondary" onClick={actions.cancel}>
            {t('session.cancel')}
          </Button>
        </Actions>
      </Card>
    )
  }

  if (status === 'awaiting-approval') {
    return (
      <Card wide>
        <Title>{t('session.awaitingTitle')}</Title>
        <Sub>{t('session.awaitingBody')}</Sub>
        <div
          className="mt-6 mb-1 flex items-center justify-center gap-3 font-display text-[54px] leading-none font-semibold tracking-[0.06em] text-white tabular"
          aria-label={sas ? sas.split('').join(' ') : undefined}
        >
          <span>{sas?.slice(0, 3)}</span>
          <span>{sas?.slice(3)}</span>
        </div>
        <div className="mx-auto mt-4 flex w-fit items-center gap-2 rounded-full bg-white/8 px-3 py-1 text-xs text-white/60">
          <span className="relative inline-flex size-1.5">
            <span
              className="absolute inset-0 rounded-full bg-[#ffd60a]"
              style={{ animation: 'rc-pulse-ring 1.6s ease-out infinite' }}
            />
            <span className="relative size-1.5 rounded-full bg-[#ffd60a]" />
          </span>
          {name}
        </div>
        <Actions>
          <Button variant="secondary" onClick={actions.cancel}>
            {t('session.cancel')}
          </Button>
        </Actions>
      </Card>
    )
  }

  const c: CloseCode = code ?? 'network'
  const Icon = CLOSE_ICON[c]
  const vars = { name }

  if (c === 'wrong-password' || c === 'password-required') {
    return <PasswordCard code={c} name={name} actions={actions} t={t} />
  }

  if (c === 'host-key-changed') {
    return (
      <Card wide>
        <IconTile tone="warning">
          <Icon />
        </IconTile>
        <Title>{t('closed.host-key-changed.title', vars)}</Title>
        <Sub className="max-w-[380px]">{t('closed.host-key-changed.body')}</Sub>
        {host?.fingerprint && (
          <div className="mx-auto mt-3 w-fit rounded-[8px] bg-white/6 px-3 py-1.5 text-xs text-white/70">
            {t('session.fingerprint')}: <span className="font-mono text-white/90">{host.fingerprint}</span>
          </div>
        )}
        <Actions>
          <Button variant="secondary" onClick={actions.closeWindow} autoFocus>
            {t('common.cancel')}
          </Button>
          <Button
            variant="outline"
            className="bg-transparent text-[#ff9f0a] shadow-[0_0_0_1px_rgb(255_159_10/0.45)] hover:bg-[#ff9f0a]/10"
            onClick={actions.trustNewKey}
          >
            {t('session.trustNewKey')}
          </Button>
        </Actions>
      </Card>
    )
  }

  const canRetry = c !== 'locked-out' && c !== 'version'
  return (
    <Card>
      <IconTile tone={c === 'closed-by-me' || c === 'peer-left' || c === 'closed-by-host' ? 'neutral' : 'error'}>
        <Icon />
      </IconTile>
      <Title>{t(`closed.${c}.title`, vars)}</Title>
      <Sub>{t(`closed.${c}.body`, vars)}</Sub>
      <Actions>
        <Button variant="secondary" onClick={actions.closeWindow}>
          {t('session.closeWindow')}
        </Button>
        {canRetry && (
          <Button onClick={actions.reconnect} autoFocus>
            {everConnected ? t('session.reconnect') : t('common.retry')}
          </Button>
        )}
      </Actions>
    </Card>
  )
}

function CodeCard({ name, actions, t }: { name: string; actions: OverlayActions; t: TFn }) {
  const wrong = useSession((s) => s.reason === 'wrong-code')
  const [code, setCode] = useState('')
  const [trust, setTrust] = useState(false)
  const [sent, setSent] = useState(false)
  const complete = code.length === 6
  return (
    <Card>
      <IconTile tone={wrong ? 'error' : 'neutral'}>
        <ShieldCheck />
      </IconTile>
      <Title>{t('session.codeTitle')}</Title>
      <Sub>{wrong ? t('session.codeWrong') : t('session.codeBody', { name })}</Sub>
      <form
        className="mt-5 w-full"
        onSubmit={(e) => {
          e.preventDefault()
          if (!complete || sent) return
          setSent(true)
          actions.secondFactor(code, trust)
        }}
      >
        <Input
          autoFocus
          inputMode="numeric"
          autoComplete="one-time-code"
          value={code.length > 3 ? `${code.slice(0, 3)} ${code.slice(3)}` : code}
          onChange={(e) => setCode(authCode(e.target.value))}
          placeholder="000 000"
          aria-label={t('session.codeLabel')}
          aria-invalid={wrong && !code}
          className="h-11 bg-white/8 text-center font-display text-[22px] tracking-[0.18em] tabular"
        />
        <label className="mt-3 flex items-center justify-center gap-2 text-xs text-white/60">
          <Switch size="sm" checked={trust} onCheckedChange={setTrust} />
          {t('session.codeTrust')}
        </label>
        <Actions>
          <Button type="button" variant="secondary" onClick={actions.cancel}>
            {t('common.cancel')}
          </Button>
          <Button type="submit" disabled={!complete || sent}>
            {t('session.codeSubmit')}
          </Button>
        </Actions>
      </form>
    </Card>
  )
}

function PasswordCard({ code, name, actions, t }: { code: CloseCode; name: string; actions: OverlayActions; t: TFn }) {
  const [pw, setPw] = useState('')
  const [remember, setRemember] = useState(true)
  return (
    <Card>
      <IconTile tone={code === 'wrong-password' ? 'error' : 'neutral'}>
        <KeyRound />
      </IconTile>
      <Title>{t(`closed.${code}.title`, { name })}</Title>
      <Sub>{t(`closed.${code}.body`, { name })}</Sub>
      <form
        className="mt-5 w-full"
        onSubmit={(e) => {
          e.preventDefault()
          if (pw) actions.retryWithPassword(pw, remember)
        }}
      >
        <Input
          type="password"
          autoFocus
          value={pw}
          onChange={(e) => setPw(e.target.value)}
          placeholder={t('session.password')}
          aria-label={t('session.password')}
          aria-invalid={code === 'wrong-password' && !pw}
          className="h-9 bg-white/8 text-center text-base"
        />
        <label className="mt-3 flex items-center justify-center gap-2 text-xs text-white/60">
          <Switch size="sm" checked={remember} onCheckedChange={setRemember} />
          {t('session.remember')}
        </label>
        <Actions>
          <Button type="button" variant="secondary" onClick={actions.closeWindow}>
            {t('common.cancel')}
          </Button>
          <Button type="submit" disabled={!pw}>
            {t('session.retry')}
          </Button>
        </Actions>
      </form>
    </Card>
  )
}

function Card({ children, wide }: { children: ReactNode; wide?: boolean }) {
  return (
    <motion.div
      initial={{ opacity: 0, scale: 0.97, y: 6 }}
      animate={{ opacity: 1, scale: 1, y: 0 }}
      transition={{ type: 'spring', stiffness: 380, damping: 32 }}
      role="dialog"
      aria-live="polite"
      className={`flex w-full flex-col items-center rounded-[22px] px-8 pt-8 pb-6 text-center text-white material-dark ${wide ? 'max-w-[460px]' : 'max-w-[380px]'}`}
    >
      {children}
    </motion.div>
  )
}

function Title({ children }: { children: ReactNode }) {
  return <h1 className="text-[17px] leading-[22px] font-semibold text-balance text-white">{children}</h1>
}

function Sub({ children, className = '' }: { children: ReactNode; className?: string }) {
  return <p className={`mt-1.5 text-[13px] leading-[18px] text-balance text-white/60 ${className}`}>{children}</p>
}

function Actions({ children }: { children: ReactNode }) {
  return <div className="mt-6 flex w-full justify-center gap-2 [&>button]:min-w-[110px]">{children}</div>
}

function IconTile({ children, tone }: { children: ReactNode; tone: 'error' | 'warning' | 'neutral' }) {
  const color =
    tone === 'error'
      ? 'text-[#ff6961] bg-[#ff453a]/14'
      : tone === 'warning'
        ? 'text-[#ffb340] bg-[#ff9f0a]/14'
        : 'text-white/80 bg-white/10'
  return (
    <div className={`mb-4 inline-flex size-12 items-center justify-center rounded-[14px] [&_svg]:size-6 ${color}`}>
      {children}
    </div>
  )
}

function Pulse({ os }: { os: Parameters<typeof DeviceTile>[0]['os'] }) {
  return (
    <div className="relative mb-5 inline-flex size-16 items-center justify-center">
      <span
        className="absolute inset-0 rounded-[20px] border border-white/25"
        style={{ animation: 'rc-pulse-ring 2s cubic-bezier(0.2,0.6,0.3,1) infinite' }}
      />
      <span
        className="absolute inset-0 rounded-[20px] border border-white/20"
        style={{ animation: 'rc-pulse-ring 2s cubic-bezier(0.2,0.6,0.3,1) 0.66s infinite' }}
      />
      <DeviceTile os={os} size="xl" className="bg-white/10 text-white" />
    </div>
  )
}
