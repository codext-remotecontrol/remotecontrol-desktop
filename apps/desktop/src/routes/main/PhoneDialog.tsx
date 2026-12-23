import { useEffect, useRef, useState } from 'react'
import { toast } from '@/components/toast'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { api } from '@/lib/api'
import { formatId } from '@/lib/id'
import { phoneLink } from '@/lib/phone-link'
import { useApp, useT } from '@/lib/store'

export function PhoneDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const t = useT()
  const state = useApp((s) => s.state)
  const settings = useApp((s) => s.settings)
  const link = open && state ? phoneLink(state) : null
  const [svg, setSvg] = useState<string | null>(null)
  const password = state?.oneTimePassword
  const shown = useRef<string | null | undefined>(undefined)

  // A used password is replaced at once. The next one must not show up in the picture the phone now sees.
  useEffect(() => {
    if (!open) shown.current = undefined
    else if (shown.current === undefined) shown.current = password
    else if (shown.current !== password) onOpenChange(false)
  }, [open, password, onOpenChange])

  useEffect(() => {
    if (!link) return
    let alive = true
    api
      .qrCode(link)
      .then((s) => alive && setSvg(s))
      .catch((e) => toast(e instanceof Error ? e.message : String(e), 'error'))
    return () => {
      alive = false
    }
  }, [link])

  if (!state) return null
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent showCloseButton={false} className="sm:max-w-[360px]">
        <DialogHeader>
          <DialogTitle>{t('main.phone')}</DialogTitle>
          <DialogDescription>{t('main.phoneScan')}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col items-center gap-3">
          <div className="flex size-[212px] items-center justify-center rounded-[14px] bg-white p-2 hairline">
            {svg && (
              <img
                src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`}
                alt={`${t('main.phone')}: ${formatId(state.deviceId)}`}
                className="size-full"
                style={{ imageRendering: 'pixelated' }}
              />
            )}
          </div>
          {!state.oneTimePassword && (
            <p className="text-center text-xs text-muted-foreground">
              {t(settings?.acceptIncoming === 'password-only' ? 'main.hintPasswordOnly' : 'main.phoneAsk')}
            </p>
          )}
        </div>
        <DialogFooter>
          <Button onClick={() => onOpenChange(false)}>{t('common.done')}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
