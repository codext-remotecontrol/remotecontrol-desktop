import { useEffect, useState } from 'react'
import { Check, Keyboard, MonitorUp } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { Spinner } from '@/components/common'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { useApp, useT } from '@/lib/store'
import type { MessageKey } from '@/lib/i18n'
import type { AccessibilityPane, PermissionKind, PermissionState } from '@/lib/types'

const paneTitle = {
  accessibility: 'perm.accessibility',
  deviceControl: 'perm.deviceControl',
  protectionOverride: 'perm.protectionOverride',
} as const satisfies Record<AccessibilityPane, MessageKey>

const needs = (s: PermissionState) => s === 'denied' || s === 'unknown'

export function usePermissionsNeeded(): boolean {
  const perms = useApp((s) => s.state?.permissions)
  if (!perms) return false
  return needs(perms.screenRecording) || needs(perms.accessibility)
}

export function PermissionCard({ visible, onDismiss }: { visible: boolean; onDismiss: () => void }) {
  const t = useT()
  const perms = useApp((s) => s.state?.permissions)
  const setState = useApp((s) => s.setState)
  const [pending, setPending] = useState<PermissionKind | null>(null)
  const [lastRequested, setLastRequested] = useState<PermissionKind | null>(null)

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

  // Closing the macOS prompt reports nothing, so the button comes back by itself.
  useEffect(() => {
    if (!pending) return
    const id = setTimeout(() => setPending(null), 6000)
    return () => clearTimeout(id)
  }, [pending])

  const request = async (kind: PermissionKind) => {
    setPending(kind)
    setLastRequested(kind)
    try {
      await api.requestPermission(kind)
    } catch (e) {
      setPending(null)
      toast(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  const pane = perms?.accessibilityPane ?? 'accessibility'
  const rows: { kind: PermissionKind; icon: typeof MonitorUp; title: string; why: string; how?: string }[] = [
    { kind: 'screenRecording', icon: MonitorUp, title: t('perm.screenRecording'), why: t('perm.screenRecordingWhy') },
    {
      kind: 'accessibility',
      icon: Keyboard,
      title: t(paneTitle[pane]),
      why: t('perm.accessibilityWhy'),
      how: pane === 'protectionOverride' ? t('perm.protectionOverrideHow') : undefined,
    },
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
          {rows.map(({ kind, icon: Icon, title, why, how }) => {
            const granted = perms[kind] === 'granted' || perms[kind] === 'not-needed'
            return (
              <div key={kind} className="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-t border-separator px-4 py-2">
                <span className="inline-flex size-7 shrink-0 items-center justify-center rounded-[8px] bg-fill-strong">
                  <Icon className="size-4 text-foreground/75" strokeWidth={1.75} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="text-sm font-medium">{title}</div>
                  {how && !granted ? null : (
                    <div className="text-xs leading-[15px] text-muted-foreground">{why}</div>
                  )}
                </div>
                {granted ? (
                  <span className="inline-flex items-center gap-1 text-xs font-medium text-success">
                    <Check className="size-3.5" strokeWidth={2.5} />
                    {t('perm.granted')}
                  </span>
                ) : (
                  <Button size="sm" variant="tinted" onClick={() => void request(kind)} disabled={pending === kind}>
                    {pending === kind ? <Spinner className="size-3.5" /> : null}
                    {t('perm.request')}
                  </Button>
                )}
                {how && !granted ? (
                  <p className="basis-full text-xs leading-[15px] text-muted-foreground">{how}</p>
                ) : null}
              </div>
            )
          })}
          <div className="flex items-center justify-between border-t border-separator px-2.5 py-1.5">
            <Button
              variant="quiet"
              size="xs"
              onClick={() => {
                const missing = rows.map((r) => r.kind).filter((kind) => needs(perms[kind]))
                const kind = lastRequested && missing.includes(lastRequested) ? lastRequested : missing[0]
                if (kind) void api.openPermissionSettings(kind).catch(() => {})
              }}
            >
              {t('perm.openSettings')}
            </Button>
            <Button variant="quiet" size="xs" onClick={onDismiss}>
              {t('perm.later')}
            </Button>
          </div>
        </motion.section>
      )}
    </AnimatePresence>
  )
}
