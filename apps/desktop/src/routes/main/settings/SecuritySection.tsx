import { useState } from 'react'
import { Clipboard, FolderUp, MousePointer2, Volume2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Segmented } from '@/components/common'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { passwordStrength, type Strength } from '@/lib/format'
import { useApp, useT } from '@/lib/store'
import type { AcceptIncoming, Permissions } from '@/lib/types'
import { cn } from '@/lib/utils'
import { Group, Row } from './primitives'
import { useSettings } from './useSetting'

export function SecuritySection() {
  const t = useT()
  const { settings, patch, locked } = useSettings()
  const permanentSet = useApp((s) => s.state?.permanentPasswordSet ?? false)
  const [pwOpen, setPwOpen] = useState(false)
  const [removeOpen, setRemoveOpen] = useState(false)
  if (!settings) return null

  const perms: {
    key: keyof Permissions
    icon: typeof Clipboard
    label: 'perms.control' | 'perms.clipboard' | 'perms.files' | 'perms.audio'
  }[] = [
    { key: 'control', icon: MousePointer2, label: 'perms.control' },
    { key: 'clipboard', icon: Clipboard, label: 'perms.clipboard' },
    { key: 'files', icon: FolderUp, label: 'perms.files' },
    { key: 'audio', icon: Volume2, label: 'perms.audio' },
  ]

  return (
    <>
      <Group footer={t(`security.acceptHint.${settings.acceptIncoming}`)}>
        <Row label={t('security.incoming')}>
          <Segmented<AcceptIncoming>
            label={t('security.incoming')}
            disabled={locked}
            value={settings.acceptIncoming}
            onChange={(v) => void patch({ acceptIncoming: v })}
            options={[
              { value: 'ask', label: t('security.accept.ask') },
              { value: 'password-only', label: t('security.accept.password-only') },
              { value: 'off', label: t('security.accept.off') },
            ]}
          />
        </Row>
      </Group>
      <Group>
        <Row label={t('security.otp')} hint={t('security.otpHint')}>
          <Switch
            disabled={locked}
            checked={settings.oneTimePassword}
            onCheckedChange={(v) => void patch({ oneTimePassword: v })}
            aria-label={t('security.otp')}
          />
        </Row>
        <Row
          label={t('security.permanent')}
          hint={
            <>
              {t('security.permanentHint')}{' '}
              <span className={cn('font-medium', permanentSet ? 'text-success' : 'text-muted-foreground')}>
                {t(permanentSet ? 'security.permanentIsSet' : 'security.permanentNotSet')}
              </span>
            </>
          }
        >
          {permanentSet && (
            <Button size="sm" variant="quiet" onClick={() => setRemoveOpen(true)} disabled={locked}>
              {t('security.permanentRemove')}
            </Button>
          )}
          <Button size="sm" variant="outline" onClick={() => setPwOpen(true)} disabled={locked}>
            {t(permanentSet ? 'security.permanentChange' : 'security.permanentSet')}
          </Button>
        </Row>
      </Group>
      <Group>
        <Row label={t('security.lockOnEnd')} hint={t('security.lockOnEndHint')}>
          <Switch
            disabled={locked}
            checked={settings.lockOnSessionEnd}
            onCheckedChange={(v) => void patch({ lockOnSessionEnd: v })}
            aria-label={t('security.lockOnEnd')}
          />
        </Row>
      </Group>
      <Group title={t('security.defaults')} footer={t('security.defaultsHint')}>
        {perms.map(({ key, icon: Icon, label }) => (
          <Row
            key={key}
            label={
              <span className="flex items-center gap-2.5">
                <Icon className="size-4 text-muted-foreground" strokeWidth={1.75} />
                {t(label)}
              </span>
            }
          >
            <Switch
              disabled={locked}
              checked={settings.defaultPermissions[key]}
              onCheckedChange={(v) => void patch({ defaultPermissions: { ...settings.defaultPermissions, [key]: v } })}
              aria-label={t(label)}
            />
          </Row>
        ))}
      </Group>
      <PermanentPasswordDialog open={pwOpen} onOpenChange={setPwOpen} />
      <AlertDialog open={removeOpen} onOpenChange={setRemoveOpen}>
        <AlertDialogContent size="sm">
          <AlertDialogHeader>
            <AlertDialogTitle>{t('security.removeTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('security.removeBody')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel asChild>
              <Button variant="secondary">{t('common.cancel')}</Button>
            </AlertDialogCancel>
            <AlertDialogAction asChild>
              <Button
                variant="destructive"
                onClick={() =>
                  void api.setPermanentPassword(null).catch((e) => toast(String(e?.message ?? e), 'error'))
                }
              >
                {t('common.remove')}
              </Button>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}

const STRENGTH_LEVEL: Record<Strength, number> = { short: 0, weak: 1, fair: 2, good: 3, strong: 4 }
const STRENGTH_COLOR: Record<Strength, string> = {
  short: 'bg-tertiary',
  weak: 'bg-destructive',
  fair: 'bg-warning',
  good: 'bg-success',
  strong: 'bg-success',
}

function PermanentPasswordDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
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
            } catch (err) {
              toast(err instanceof Error ? err.message : String(err), 'error')
            } finally {
              setSaving(false)
            }
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('security.permanentTitle')}</DialogTitle>
            <DialogDescription>{t('security.permanentBody')}</DialogDescription>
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
              {t('common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
