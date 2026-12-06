import { useEffect, useState } from 'react'
import { Clipboard, Copy, FolderUp, MousePointer2, Volume2, X } from 'lucide-react'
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
import { authCode, formatRelative, passwordStrength, type Strength } from '@/lib/format'
import { formatId } from '@/lib/id'
import { useApp, useT } from '@/lib/store'
import type { AcceptIncoming, ApprovedDevice, Permissions, SecondFactorSetup } from '@/lib/types'
import { cn } from '@/lib/utils'
import { Group, Row } from './primitives'
import { useSettings } from './useSetting'

export function SecuritySection() {
  const t = useT()
  const { settings, patch, locked } = useSettings()
  const permanentSet = useApp((s) => s.state?.permanentPasswordSet ?? false)
  const secondFactor = useApp((s) => s.state?.secondFactor ?? false)
  const trusted = useApp((s) => s.state?.trustedDevices ?? 0)
  const [pwOpen, setPwOpen] = useState(false)
  const [removeOpen, setRemoveOpen] = useState(false)
  const [setupOpen, setSetupOpen] = useState(false)
  const [offOpen, setOffOpen] = useState(false)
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
      <Group title={t('security.twoFactor')} footer={t('security.twoFactorHint')}>
        <Row
          label={t('security.twoFactorApp')}
          hint={
            permanentSet || secondFactor ? (
              <span className={cn('font-medium', secondFactor ? 'text-success' : 'text-muted-foreground')}>
                {t(secondFactor ? 'common.on' : 'common.off')}
              </span>
            ) : (
              t('security.twoFactorNeedsPassword')
            )
          }
        >
          {secondFactor ? (
            <Button size="sm" variant="outline" onClick={() => setOffOpen(true)} disabled={locked}>
              {t('security.twoFactorOff')}
            </Button>
          ) : (
            <Button size="sm" variant="outline" onClick={() => setSetupOpen(true)} disabled={locked || !permanentSet}>
              {t('security.twoFactorSetup')}
            </Button>
          )}
        </Row>
        {secondFactor && (
          <Row
            label={t('security.trusted')}
            hint={trusted > 0 ? t('security.trustedHint', { n: trusted }) : t('security.trustedNone')}
          >
            {trusted > 0 && (
              <Button
                size="sm"
                variant="quiet"
                onClick={() =>
                  void api
                    .forgetTrustedDevices()
                    .then(() => toast(t('twoFactor.forgotten')))
                    .catch((e) => toast(String(e?.message ?? e), 'error'))
                }
              >
                {t('security.trustedForget')}
              </Button>
            )}
          </Row>
        )}
      </Group>
      <ApprovedDevices locked={locked} />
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
      <SecondFactorDialog open={setupOpen} onOpenChange={setSetupOpen} />
      <AlertDialog open={offOpen} onOpenChange={setOffOpen}>
        <AlertDialogContent size="sm">
          <AlertDialogHeader>
            <AlertDialogTitle>{t('twoFactor.offTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('twoFactor.offBody')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel asChild>
              <Button variant="secondary">{t('common.cancel')}</Button>
            </AlertDialogCancel>
            <AlertDialogAction asChild>
              <Button
                variant="destructive"
                onClick={() => void api.secondFactorDisable().catch((e) => toast(String(e?.message ?? e), 'error'))}
              >
                {t('security.twoFactorOff')}
              </Button>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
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

function ApprovedDevices({ locked }: { locked: boolean }) {
  const t = useT()
  const locale = useApp((s) => s.locale)
  const { settings, patch } = useSettings()
  const appState = useApp((s) => s.state)
  const [devices, setDevices] = useState<ApprovedDevice[]>([])
  useEffect(() => {
    let alive = true
    api
      .listApprovedDevices()
      .then((d) => alive && setDevices(d))
      .catch(() => {})
    return () => {
      alive = false
    }
  }, [appState])
  if (!settings) return null
  return (
    <Group title={t('security.approved')} footer={t('security.approvedHint')}>
      <Row label={t('security.approvedOnly')} hint={t('security.approvedOnlyHint')}>
        <Switch
          disabled={locked}
          checked={settings.approvedDevicesOnly}
          onCheckedChange={(v) => void patch({ approvedDevicesOnly: v })}
          aria-label={t('security.approvedOnly')}
        />
      </Row>
      {devices.length === 0 && (
        <p className="px-3.5 py-3 text-xs text-muted-foreground">{t('security.approvedEmpty')}</p>
      )}
      {devices.map((d) => (
        <Row
          key={d.fingerprint}
          label={d.name || (d.deviceIds[0] ? formatId(d.deviceIds[0]) : d.fingerprint)}
          hint={
            <span className="tabular">
              {[
                d.deviceIds.map(formatId).join(', '),
                d.approvedAt ? t('security.approvedSince', { time: formatRelative(d.approvedAt, locale) }) : null,
                d.fingerprint,
              ]
                .filter(Boolean)
                .join(' · ')}
            </span>
          }
        >
          <Button
            size="icon-sm"
            variant="quiet"
            aria-label={t('security.approvedRemove', { name: d.name || d.fingerprint })}
            onClick={() =>
              void api
                .forgetApprovedDevice(d.fingerprint)
                .then(() => setDevices((list) => list.filter((x) => x.fingerprint !== d.fingerprint)))
                .catch((e) => toast(String(e?.message ?? e), 'error'))
            }
          >
            <X />
          </Button>
        </Row>
      ))}
    </Group>
  )
}

function SecondFactorDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const t = useT()
  const [setup, setSetup] = useState<SecondFactorSetup | null>(null)
  const [code, setCode] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    if (!open) return
    setSetup(null)
    setCode('')
    setError(null)
    let alive = true
    api
      .secondFactorSetup()
      .then((s) => alive && setSetup(s))
      .catch((e) => {
        toast(String(e?.message ?? e), 'error')
        onOpenChange(false)
      })
    return () => {
      alive = false
    }
  }, [open, onOpenChange])

  const qr = setup ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(setup.qrSvg)}` : null
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent showCloseButton={false} className="sm:max-w-[400px]">
        <form
          className="grid gap-4"
          onSubmit={async (e) => {
            e.preventDefault()
            if (code.length !== 6 || saving) return
            setSaving(true)
            try {
              await api.secondFactorEnable(code)
              toast(t('twoFactor.on'))
              onOpenChange(false)
            } catch (err) {
              setError(err instanceof Error ? err.message : String(err))
              setCode('')
            } finally {
              setSaving(false)
            }
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('twoFactor.title')}</DialogTitle>
            <DialogDescription>{t('twoFactor.scan')}</DialogDescription>
          </DialogHeader>
          <div className="flex flex-col items-center gap-3">
            <div className="flex size-[188px] items-center justify-center rounded-[14px] bg-white p-2 hairline">
              {qr && <img src={qr} alt="" className="size-full" style={{ imageRendering: 'pixelated' }} />}
            </div>
            <div className="flex w-full items-center gap-2 rounded-[9px] bg-fill px-3 py-2">
              <div className="min-w-0 flex-1">
                <div className="text-[11px] text-muted-foreground">{t('twoFactor.key')}</div>
                <div className="truncate font-mono text-[12px] tracking-wide select-text">{setup?.secret ?? ' '}</div>
              </div>
              <Button
                type="button"
                size="icon-sm"
                variant="quiet"
                aria-label={t('common.copy')}
                disabled={!setup}
                onClick={() =>
                  setup && void api.copyText(setup.secret.replace(/ /g, '')).then(() => toast(t('common.copied')))
                }
              >
                <Copy />
              </Button>
            </div>
          </div>
          <div className="grid gap-1.5">
            <p className="text-xs text-muted-foreground">{t('twoFactor.enter')}</p>
            <Input
              inputMode="numeric"
              autoComplete="one-time-code"
              placeholder="000 000"
              aria-label={t('session.codeLabel')}
              aria-invalid={!!error && !code}
              value={code.length > 3 ? `${code.slice(0, 3)} ${code.slice(3)}` : code}
              onChange={(e) => {
                setCode(authCode(e.target.value))
                setError(null)
              }}
              className="h-10 text-center text-lg tracking-[0.16em] tabular"
              autoFocus
            />
            {error && <p className="text-xs text-destructive">{error}</p>}
          </div>
          <DialogFooter>
            <Button type="button" variant="secondary" onClick={() => onOpenChange(false)}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={code.length !== 6 || saving || !setup}>
              {t('twoFactor.turnOn')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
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
