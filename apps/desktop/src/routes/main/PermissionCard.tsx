import { useEffect, useState } from 'react'
import { Check, Keyboard, MonitorUp } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { Spinner } from '@/components/common'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { useApp, useT } from '@/lib/store'
import type { PermissionKind, PermissionState } from '@/lib/types'

const needs = (s: PermissionState) => s === 'denied' || s === 'unknown'

export function usePermissionsNeeded(): boolean {
  const perms = useApp((s) => s.state?.permissions)
  if (!perms) return false
  return needs(perms.screenRecording) || needs(perms.accessibility)
}

export function PermissionCard() {
  const t = useT()
  const perms = useApp((s) => s.state?.permissions)
  const setState = useApp((s) => s.setState)
  const [dismissed, setDismissed] = useState(() => sessionStorage.getItem('rc.permDismissed') === '1')
  const [pending, setPending] = useState<PermissionKind | null>(null)
  const visible = !!perms && !dismissed && (needs(perms.screenRecording) || needs(perms.accessibility))

  useEffect(() => {
    if (!visible) return
    const poll = async () => {
      if (document.visibilityState !== 'visible') return
      try {
        setState(await api.appState())
      } catch {
        /* keep last state */
      }
    }
    const id = setInterval(poll, 2000)
    window.addEventListener('focus', poll)
    return () => {
      clearInterval(id)
      window.removeEventListener('focus', poll)
    }
  }, [visible, setState])

  useEffect(() => {
    if (pending && perms && perms[pending] === 'granted') setPending(null)
  }, [pending, perms])

  const request = async (kind: PermissionKind) => {
    setPending(kind)
    try {
      await api.requestPermission(kind)
    } catch (e) {
      setPending(null)
      toast(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  const rows: { kind: PermissionKind; icon: typeof MonitorUp; title: string; why: string }[] = [
    { kind: 'screenRecording', icon: MonitorUp, title: t('perm.screenRecording'), why: t('perm.screenRecordingWhy') },
    { kind: 'accessibility', icon: Keyboard, title: t('perm.accessibility'), why: t('perm.accessibilityWhy') },
  ]

  return (
    <AnimatePresence initial={false}>
      {visible && perms && (
        <motion.section
          key="perm"
          initial={{ opacity: 0, y: 6 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, height: 0, marginTop: 0 }}
          transition={{ type: 'spring', stiffness: 420, damping: 36 }}
          aria-labelledby="perm-title"
          className="mt-4 overflow-hidden rounded-[12px] bg-card hairline"
        >
          <div className="px-4 pt-3.5 pb-2.5">
            <h2 id="perm-title" className="text-sm font-semibold">
              {t('perm.title')}
            </h2>
            <p className="mt-0.5 text-xs leading-[16px] text-muted-foreground">{t('perm.body')}</p>
          </div>
          {rows.map(({ kind, icon: Icon, title, why }) => {
            const granted = perms[kind] === 'granted' || perms[kind] === 'not-needed'
            return (
              <div key={kind} className="flex items-center gap-3 border-t border-separator px-4 py-2.5">
                <span className="inline-flex size-7 shrink-0 items-center justify-center rounded-[8px] bg-fill-strong">
                  <Icon className="size-4 text-foreground/75" strokeWidth={1.75} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="text-sm font-medium">{title}</div>
                  <div className="text-xs text-muted-foreground">{why}</div>
                </div>
                {granted ? (
                  <span className="inline-flex items-center gap-1 text-xs font-medium text-success">
                    <Check className="size-3.5" strokeWidth={2.5} />
                    {t('perm.granted')}
                  </span>
                ) : (
                  <div className="flex flex-col items-end gap-0.5">
                    <Button size="sm" variant="tinted" onClick={() => void request(kind)} disabled={pending === kind}>
                      {pending === kind ? <Spinner className="size-3.5" /> : null}
                      {t('perm.request')}
                    </Button>
                    <button
                      type="button"
                      className="rounded px-1 text-[11px] text-muted-foreground outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/60"
                      onClick={() => void api.openPermissionSettings(kind).catch(() => {})}
                    >
                      {t('perm.openSettings')}
                    </button>
                  </div>
                )}
              </div>
            )
          })}
          <div className="flex justify-end border-t border-separator px-3 py-1.5">
            <Button
              variant="quiet"
              size="xs"
              onClick={() => {
                sessionStorage.setItem('rc.permDismissed', '1')
                setDismissed(true)
              }}
            >
              {t('perm.later')}
            </Button>
          </div>
        </motion.section>
      )}
    </AnimatePresence>
  )
}
