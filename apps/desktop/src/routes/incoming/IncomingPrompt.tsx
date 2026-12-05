import { useCallback, useEffect, useRef, useState } from 'react'
import { BadgeCheck, Clipboard, FolderUp, MousePointer2, ShieldAlert, Volume2 } from 'lucide-react'
import { motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { DeviceTile, Spinner } from '@/components/common'
import { api, lateUnlisten, listen } from '@/lib/api'
import { formatId } from '@/lib/id'
import { closeWindow, isMac, setWindowTitle } from '@/lib/platform'
import { safeText } from '@/lib/format'
import { isTauri } from '@/lib/transport'
import { useT } from '@/lib/store'
import type { IncomingRequest, Permissions } from '@/lib/types'
import { cn } from '@/lib/utils'

const ARM_DELAY_MS = 1000

type PermissionToggle = {
  key: keyof Permissions
  icon: typeof Clipboard
  label: 'perms.controlShort' | 'perms.clipboardShort' | 'perms.filesShort' | 'perms.audioShort'
  full: 'perms.control' | 'perms.clipboard' | 'perms.files' | 'perms.audio'
}

const TOGGLES: PermissionToggle[] = [
  { key: 'control', icon: MousePointer2, label: 'perms.controlShort', full: 'perms.control' },
  { key: 'clipboard', icon: Clipboard, label: 'perms.clipboardShort', full: 'perms.clipboard' },
  { key: 'files', icon: FolderUp, label: 'perms.filesShort', full: 'perms.files' },
  { key: 'audio', icon: Volume2, label: 'perms.audioShort', full: 'perms.audio' },
]

/**
 * Approval prompt. It never takes keyboard focus for Accept: accepting needs a real pointer click on the button,
 * at least one second after the prompt appeared and after the last key press, so stray typing can't grant access.
 */
export default function IncomingPrompt({ requestId }: { requestId: string }) {
  const t = useT()
  const [req, setReq] = useState<IncomingRequest | null>(null)
  const [perms, setPerms] = useState<Permissions | null>(null)
  const [gone, setGone] = useState<'withdrawn' | 'missing' | null>(null)
  const [armed, setArmed] = useState(false)
  const [armKey, setArmKey] = useState(0)
  const [busy, setBusy] = useState(false)
  const armTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const busyRef = useRef(false)

  const rearm = useCallback(() => {
    setArmed(false)
    setArmKey((k) => k + 1)
    if (armTimer.current) clearTimeout(armTimer.current)
    armTimer.current = setTimeout(() => setArmed(true), ARM_DELAY_MS)
  }, [])

  useEffect(() => {
    void setWindowTitle('RemoteControl')
    let alive = true
    api
      .incomingGet(requestId)
      .then((r) => {
        if (!alive) return
        setReq(r)
        setPerms(r.permissions)
        rearm()
      })
      .catch(() => alive && setGone('missing'))
    const off = lateUnlisten(
      listen('incoming-cancelled', (p) => {
        if (p.requestId !== requestId) return
        setGone('withdrawn')
        setTimeout(() => void closeWindow(), 1400)
      }),
    )
    return () => {
      alive = false
      off()
      if (armTimer.current) clearTimeout(armTimer.current)
    }
  }, [requestId, rearm])

  const respond = useCallback(
    async (accept: boolean) => {
      if (busyRef.current) return
      busyRef.current = true
      setBusy(true)
      try {
        await api.incomingRespond(requestId, accept, accept ? (perms ?? undefined) : undefined)
      } catch {
        /* the request may have expired meanwhile */
      }
      void closeWindow()
    },
    [requestId, perms],
  )

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        void respond(false)
        return
      }
      rearm()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [respond, rearm])

  const name = req ? safeText(req.viewerName, 64) : ''

  return (
    <div className="flex h-full flex-col bg-background">
      <div data-tauri-drag-region className={cn('shrink-0', isMac && isTauri ? 'h-8' : 'h-3')} />
      {gone ? (
        <div className="flex flex-1 flex-col items-center justify-center px-8 pb-8 text-center">
          <p className="text-sm font-semibold">
            {t(gone === 'withdrawn' ? 'incoming.withdrawn' : 'incoming.notFound')}
          </p>
          {gone === 'missing' && (
            <Button className="mt-4" variant="secondary" onClick={() => void closeWindow()}>
              {t('common.close')}
            </Button>
          )}
        </div>
      ) : !req || !perms ? (
        <div className="flex flex-1 items-center justify-center pb-8">
          <Spinner className="text-muted-foreground" />
        </div>
      ) : (
        <motion.div
          initial={{ opacity: 0, y: 4 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.2 }}
          className="flex flex-1 flex-col px-5 pb-4"
        >
          <div className="flex items-center gap-3.5" data-tauri-drag-region="deep">
            <DeviceTile os={req.viewerOs} size="lg" />
            <div className="min-w-0">
              <h1 className="truncate text-[15px] leading-5 font-semibold" dir="ltr" title={name}>
                <bdi>{name}</bdi>
              </h1>
              <p className="text-[13px] leading-[18px] text-muted-foreground">
                {t(perms.control ? 'incoming.wants' : 'incoming.wantsView')}
              </p>
              {req.viewerDeviceId && (
                <p className="mt-px flex items-center gap-1 text-xs text-tertiary tabular">
                  ID {formatId(req.viewerDeviceId)}
                  <span>·</span>
                  {req.known ? (
                    <span className="inline-flex items-center gap-0.5 text-success">
                      <BadgeCheck className="size-3" />
                      {t('incoming.known')}
                    </span>
                  ) : (
                    <span
                      className="inline-flex items-center gap-0.5 text-warning"
                      title={t('incoming.unverifiedHint')}
                    >
                      <ShieldAlert className="size-3" />
                      {t('incoming.unverified')}
                    </span>
                  )}
                </p>
              )}
              {req.fingerprint && (
                <p className="mt-px text-[11px] leading-4 text-tertiary tabular">
                  {t('stats.fingerprint')} {req.fingerprint}
                </p>
              )}
            </div>
          </div>
          <div className="mt-4 rounded-[12px] bg-card px-4 py-3 text-center hairline">
            <div
              className="font-display text-[34px] leading-[40px] font-semibold tracking-[0.08em] tabular"
              aria-label={req.sas.split('').join(' ')}
            >
              {req.sas.slice(0, 3)}
              <span className="inline-block w-3" />
              {req.sas.slice(3)}
            </div>
            <p className="text-xs text-muted-foreground">{t('incoming.codeHint')}</p>
          </div>
          <fieldset className="mt-3.5">
            <legend className="px-0.5 pb-1.5 text-xs font-semibold text-muted-foreground">{t('incoming.allow')}</legend>
            <div className="grid grid-cols-4 gap-1.5">
              {TOGGLES.map(({ key, icon: Icon, label, full }) => {
                const on = perms[key]
                return (
                  <button
                    key={key}
                    type="button"
                    role="switch"
                    aria-checked={on}
                    aria-label={t(full)}
                    title={t(full)}
                    onClick={() => setPerms({ ...perms, [key]: !on })}
                    className={cn(
                      'flex h-[54px] flex-col items-center justify-center gap-1 rounded-[10px] text-[11px] font-medium outline-none transition-colors duration-150 focus-visible:ring-[3px] focus-visible:ring-ring/60',
                      on
                        ? 'bg-primary/12 text-primary dark:bg-primary/20'
                        : 'bg-fill text-muted-foreground line-through decoration-1 hover:bg-fill-strong',
                    )}
                  >
                    <Icon className="size-4" strokeWidth={1.9} />
                    {t(label)}
                  </button>
                )
              })}
            </div>
          </fieldset>
          <div className="mt-auto flex items-center justify-end gap-2 pt-4">
            <Button
              type="button"
              variant="secondary"
              onClick={() => void respond(false)}
              disabled={busy}
              className="min-w-[96px]"
            >
              {t('incoming.decline')}
            </Button>
            <Button
              type="button"
              tabIndex={-1}
              disabled={busy || !armed}
              onKeyDown={(e) => e.preventDefault()}
              onClick={(e) => {
                if (e.detail > 0 && armed) void respond(true)
              }}
              className="relative min-w-[96px] overflow-hidden"
            >
              {t('incoming.accept')}
              {!armed && (
                <motion.span
                  key={armKey}
                  className="absolute inset-x-0 bottom-0 h-[2px] origin-left bg-white/70"
                  initial={{ scaleX: 0 }}
                  animate={{ scaleX: 1 }}
                  transition={{ duration: ARM_DELAY_MS / 1000, ease: 'linear' }}
                />
              )}
            </Button>
          </div>
        </motion.div>
      )}
    </div>
  )
}
