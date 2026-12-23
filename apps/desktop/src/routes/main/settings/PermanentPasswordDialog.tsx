import { useState } from 'react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { passwordStrength, type Strength } from '@/lib/format'
import { useT } from '@/lib/store'
import { cn } from '@/lib/utils'

const STRENGTH_LEVEL: Record<Strength, number> = { short: 0, weak: 1, fair: 2, good: 3, strong: 4 }
const STRENGTH_COLOR: Record<Strength, string> = {
  short: 'bg-tertiary',
  weak: 'bg-destructive',
  fair: 'bg-warning',
  good: 'bg-success',
  strong: 'bg-success',
}

export function PermanentPasswordDialog({
  open,
  onOpenChange,
  reason,
  onSaved,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  /** Why the password is needed, when something else asked for it. */
  reason?: string
  /** Continues with what needed the password. */
  onSaved?: () => void
}) {
  const t = useT()
  const [pw, setPw] = useState('')
  const [confirm, setConfirm] = useState('')
  const [saving, setSaving] = useState(false)
  const strength = passwordStrength(pw)
  const mismatch = confirm.length > 0 && confirm !== pw
  const valid = strength !== 'short' && pw === confirm

  const close = (o: boolean) => {
    if (!o) {
      setPw('')
      setConfirm('')
    }
    onOpenChange(o)
  }

  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent showCloseButton={false} className="sm:max-w-[380px]">
        <form
          className="grid gap-4"
          onSubmit={async (e) => {
            e.preventDefault()
            if (!valid) return
            setSaving(true)
            try {
              await api.setPermanentPassword(pw)
              close(false)
              onSaved?.()
            } catch (err) {
              toast(err instanceof Error ? err.message : String(err), 'error')
            } finally {
              setSaving(false)
            }
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('security.permanentTitle')}</DialogTitle>
            <DialogDescription>
              {reason && <span className="mb-1.5 block text-foreground">{reason}</span>}
              {t('security.permanentBody')}
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-2">
            <Input
              type="password"
              placeholder={t('security.newPassword')}
              aria-label={t('security.newPassword')}
              value={pw}
              onChange={(e) => setPw(e.target.value)}
              autoFocus
              autoComplete="new-password"
            />
            <div className="flex items-center gap-2 px-0.5" aria-live="polite">
              <div className="flex flex-1 gap-1">
                {[1, 2, 3, 4].map((i) => (
                  <span
                    key={i}
                    className={cn(
                      'h-1 flex-1 rounded-full transition-colors duration-200',
                      pw && STRENGTH_LEVEL[strength] >= i ? STRENGTH_COLOR[strength] : 'bg-fill-strong',
                    )}
                  />
                ))}
              </div>
              <span className="w-[150px] text-right text-[11px] text-muted-foreground">
                {pw ? t(`strength.${strength}`) : ''}
              </span>
            </div>
            <Input
              type="password"
              placeholder={t('security.confirmPassword')}
              aria-label={t('security.confirmPassword')}
              value={confirm}
              onChange={(e) => setConfirm(e.target.value)}
              aria-invalid={mismatch}
              autoComplete="new-password"
            />
            {mismatch && <p className="px-0.5 text-xs text-destructive">{t('security.mismatch')}</p>}
          </div>
          <DialogFooter>
            <Button type="button" variant="secondary" onClick={() => close(false)}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={!valid || saving}>
              {t(onSaved ? 'common.continue' : 'common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
