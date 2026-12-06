import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ChevronRight,
  Copy,
  Ellipsis,
  Folder,
  FolderInput,
  KeyRound,
  MonitorSmartphone,
  Pencil,
  Pin,
  PinOff,
  Plug,
  Power,
  Search,
  Trash2,
  X,
} from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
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
import { copyToClipboard, DeviceTile } from '@/components/common'
import { toast } from '@/components/toast'
import { api } from '@/lib/api'
import { deviceSections, groupNames, MAX_GROUP_LENGTH, resolveGroup } from '@/lib/devices'
import { formatRelative } from '@/lib/format'
import { formatId } from '@/lib/id'
import { useApp, useT } from '@/lib/store'
import type { Presence, SavedDevice } from '@/lib/types'
import { cn } from '@/lib/utils'
import { canWake, presenceDelay, type PendingWake } from '@/lib/wake'
import { connectTo } from './ConnectCard'

const COLLAPSED_KEY = 'rc.collapsedGroups'

type DialogState =
  | { kind: 'rename'; device: SavedDevice }
  | { kind: 'password'; device: SavedDevice }
  | { kind: 'remove'; device: SavedDevice }
  | { kind: 'group'; device: SavedDevice }
  | null

function useCollapsedGroups() {
  const [collapsed, setCollapsed] = useState<Set<string>>(() => {
    try {
      const raw: unknown = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? '[]')
      return new Set(Array.isArray(raw) ? raw.filter((g): g is string => typeof g === 'string') : [])
    } catch {
      return new Set()
    }
  })
  const toggle = useCallback((group: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev)
      if (!next.delete(group)) next.add(group)
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]))
      return next
    })
  }, [])
  return [collapsed, toggle] as const
}

export function Devices({ switcher }: { switcher: React.ReactNode }) {
  const t = useT()
  const locale = useApp((s) => s.locale)
  const viewerCount = useApp((s) => s.state?.viewerSessions.length ?? 0)
  const [devices, setDevices] = useState<SavedDevice[] | null>(null)
  const [loadError, setLoadError] = useState(false)
  const [presence, setPresence] = useState<Record<string, Presence>>({})
  const [query, setQuery] = useState('')
  const [dialog, setDialog] = useState<DialogState>(null)
  const [collapsed, toggleGroup] = useCollapsedGroups()
  const [wake, setWake] = useState<PendingWake | null>(null)
  const listRef = useRef<HTMLUListElement>(null)

  const load = useCallback(async () => {
    try {
      setDevices(await api.listDevices())
      setLoadError(false)
    } catch {
      setLoadError(true)
    }
  }, [])

  useEffect(() => {
    void load()
    const onFocus = () => void load()
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [load, viewerCount])

  const ids = useMemo(() => (devices ?? []).map((d) => d.id).join(','), [devices])
  useEffect(() => {
    if (!ids) return
    let alive = true
    let timer: ReturnType<typeof setTimeout> | undefined
    let last: Record<string, Presence> = {}
    const poll = async () => {
      if (document.visibilityState === 'visible') {
        try {
          last = await api.presence(ids.split(','))
          if (alive) setPresence(last)
        } catch {
          /* presence is best effort */
        }
      }
      if (alive) timer = setTimeout(() => void poll(), presenceDelay(Date.now(), wake, last))
    }
    void poll()
    return () => {
      alive = false
      clearTimeout(timer)
    }
  }, [ids, wake])

  const sections = useMemo(() => deviceSections(devices ?? [], query), [devices, query])
  const groups = useMemo(() => groupNames(devices ?? []), [devices])
  const matches = sections.reduce((n, s) => n + s.devices.length, 0)
  const searching = query.trim().length > 0

  const update = async (args: Parameters<typeof api.saveDevice>[0]) => {
    try {
      const saved = await api.saveDevice(args)
      setDevices((list) => (list ?? []).map((d) => (d.id === saved.id ? saved : d)))
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  const remove = async (device: SavedDevice) => {
    try {
      await api.removeDevice(device.id)
      setDevices((list) => (list ?? []).filter((d) => d.id !== device.id))
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  const wakeUp = async (device: SavedDevice) => {
    try {
      await api.wakeDevice(device.id)
      toast(t('devices.wakeSent', { name: device.name }))
      setWake({ id: device.id, at: Date.now() })
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  const connect = async (device: SavedDevice) => {
    const failure = await connectTo(device.id, t)
    if (failure) toast(failure, 'error')
  }

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    const rows = Array.from(listRef.current?.querySelectorAll<HTMLElement>('[data-device-row]') ?? [])
    const i = rows.findIndex((r) => r === document.activeElement)
    if (i < 0) return
    e.preventDefault()
    rows[Math.max(0, Math.min(rows.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))]?.focus()
  }

  const showSearch = (devices?.length ?? 0) > 5

  return (
    <section aria-labelledby="devices-title" className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-8 items-end justify-between gap-2 pb-1.5">
        <h2 id="devices-title" className="sr-only">
          {t('devices.title')}
        </h2>
        {switcher}
        {showSearch && (
          <div className="relative w-44">
            <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-tertiary" />
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t('devices.search')}
              aria-label={t('devices.search')}
              className="h-6 rounded-[6px] pr-6 pl-7 text-xs"
            />
            {query && (
              <button
                type="button"
                aria-label={t('common.close')}
                onClick={() => setQuery('')}
                className="absolute top-1/2 right-1 inline-flex size-4 -translate-y-1/2 items-center justify-center rounded-full bg-tertiary/60 text-card outline-none"
              >
                <X className="size-2.5" strokeWidth={3} />
              </button>
            )}
          </div>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto rounded-[12px] bg-card hairline">
        {devices === null && !loadError && <DeviceSkeleton />}
        {loadError && (
          <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
            <p className="text-sm text-muted-foreground">{t('devices.loadError')}</p>
            <Button size="sm" variant="secondary" onClick={() => void load()}>
              {t('common.retry')}
            </Button>
          </div>
        )}
        {devices && devices.length === 0 && (
          <div className="flex h-full min-h-[160px] flex-col items-center justify-center p-6 text-center">
            <span className="mb-3 inline-flex size-11 items-center justify-center rounded-[12px] bg-fill-strong">
              <MonitorSmartphone className="size-5 text-muted-foreground" strokeWidth={1.75} />
            </span>
            <p className="text-sm font-semibold">{t('devices.empty.title')}</p>
            <p className="mt-0.5 max-w-[240px] text-xs text-muted-foreground">{t('devices.empty.body')}</p>
          </div>
        )}
        {devices && devices.length > 0 && matches === 0 && (
          <p className="p-6 text-center text-sm text-muted-foreground">{t('devices.noMatch', { query })}</p>
        )}
        {matches > 0 && (
          <ul ref={listRef} className="p-1.5" onKeyDown={onKeyDown} aria-labelledby="devices-title">
            <AnimatePresence initial={false}>
              {sections.flatMap((section, index) => {
                const open = section.group === null || searching || !collapsed.has(section.group)
                const header =
                  section.group === null ? null : (
                    <motion.li
                      key={`group:${section.group}`}
                      layout="position"
                      initial={{ opacity: 0 }}
                      animate={{ opacity: 1 }}
                      exit={{ opacity: 0, height: 0 }}
                      transition={{ duration: 0.18 }}
                      className={cn(index > 0 && 'mt-1.5')}
                    >
                      <GroupHeader
                        name={section.group}
                        count={section.devices.length}
                        open={open}
                        disabled={searching}
                        onToggle={() => section.group !== null && toggleGroup(section.group)}
                      />
                    </motion.li>
                  )
                const rows = open ? section.devices : []
                return [
                  header,
                  ...rows.map((d) => (
                    <motion.li
                      key={d.id}
                      layout="position"
                      initial={{ opacity: 0 }}
                      animate={{ opacity: 1 }}
                      exit={{ opacity: 0, height: 0 }}
                      transition={{ duration: 0.18 }}
                    >
                      <DeviceRow
                        device={d}
                        presence={presence[d.id]}
                        subtitle={
                          d.lastConnected
                            ? t('devices.lastConnected', { time: formatRelative(d.lastConnected, locale) })
                            : t('devices.never')
                        }
                        onConnect={() => void connect(d)}
                        onAction={(action) => {
                          if (action === 'connect') void connect(d)
                          else if (action === 'wake') void wakeUp(d)
                          else if (action === 'copy') void copyToClipboard(d.id, t('main.idCopied'))
                          else if (action === 'rename') setDialog({ kind: 'rename', device: d })
                          else if (action === 'password') setDialog({ kind: 'password', device: d })
                          else if (action === 'forget') void update({ id: d.id, password: null })
                          else if (action === 'pin') void update({ id: d.id, pinned: !d.pinned })
                          else if (action === 'group') setDialog({ kind: 'group', device: d })
                          else if (action === 'remove') setDialog({ kind: 'remove', device: d })
                        }}
                      />
                    </motion.li>
                  )),
                ]
              })}
            </AnimatePresence>
          </ul>
        )}
      </div>
      <RenameDialog
        device={dialog?.kind === 'rename' ? dialog.device : null}
        onClose={() => setDialog(null)}
        onSave={(device, name) => void update({ id: device.id, name })}
      />
      <PasswordDialog
        device={dialog?.kind === 'password' ? dialog.device : null}
        onClose={() => setDialog(null)}
        onSave={(device, password) => void update({ id: device.id, password })}
      />
      <GroupDialog
        device={dialog?.kind === 'group' ? dialog.device : null}
        groups={groups}
        onClose={() => setDialog(null)}
        onSave={(device, group) => void update({ id: device.id, group })}
      />
      <AlertDialog open={dialog?.kind === 'remove'} onOpenChange={(o) => !o && setDialog(null)}>
        <AlertDialogContent size="sm">
          <AlertDialogHeader>
            <AlertDialogTitle>{t('devices.removeTitle', { name: dialog?.device.name ?? '' })}</AlertDialogTitle>
            <AlertDialogDescription>{t('devices.removeBody')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel asChild>
              <Button variant="secondary">{t('common.cancel')}</Button>
            </AlertDialogCancel>
            <AlertDialogAction asChild>
              <Button variant="destructive" onClick={() => dialog && void remove(dialog.device)}>
                {t('common.remove')}
              </Button>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  )
}

type MenuItemComponent = React.ComponentType<{
  onSelect?: () => void
  variant?: 'default' | 'destructive'
  children?: React.ReactNode
}>

type DeviceAction = 'connect' | 'wake' | 'copy' | 'rename' | 'password' | 'forget' | 'pin' | 'group' | 'remove'

function DeviceRow({
  device,
  presence,
  subtitle,
  onConnect,
  onAction,
}: {
  device: SavedDevice
  presence: Presence | undefined
  subtitle: string
  onConnect: () => void
  onAction: (a: DeviceAction) => void
}) {
  const t = useT()
  const online = presence ? presence.online : null
  const items = (Item: MenuItemComponent, Sep: React.ComponentType) => (
    <>
      <Item onSelect={() => onAction('connect')}>
        <Plug />
        {t('devices.connect')}
      </Item>
      {canWake(device) && (
        <Item onSelect={() => onAction('wake')}>
          <Power />
          {t('devices.wake')}
        </Item>
      )}
      <Item onSelect={() => onAction('copy')}>
        <Copy />
        {t('devices.copyId')}
      </Item>
      <Sep />
      <Item onSelect={() => onAction('rename')}>
        <Pencil />
        {t('devices.rename')}
      </Item>
      <Item onSelect={() => onAction('password')}>
        <KeyRound />
        {t(device.hasPassword ? 'devices.changePassword' : 'devices.setPassword')}
      </Item>
      {device.hasPassword && (
        <Item onSelect={() => onAction('forget')}>
          <KeyRound className="opacity-0" />
          {t('devices.removePassword')}
        </Item>
      )}
      <Item onSelect={() => onAction('pin')}>
        {device.pinned ? <PinOff /> : <Pin />}
        {t(device.pinned ? 'devices.unpin' : 'devices.pin')}
      </Item>
      <Item onSelect={() => onAction('group')}>
        <FolderInput />
        {t('devices.moveToGroup')}
      </Item>
      <Sep />
      <Item variant="destructive" onSelect={() => onAction('remove')}>
        <Trash2 />
        {t('devices.remove')}
      </Item>
    </>
  )
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          data-device-row
          tabIndex={0}
          role="button"
          aria-label={`${device.name}, ${formatId(device.id)}, ${online == null ? '' : t(online ? 'devices.online' : 'devices.offline')}`}
          onDoubleClick={onConnect}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && e.target === e.currentTarget) {
              e.preventDefault()
              onConnect()
            }
          }}
          className="group flex h-[52px] items-center gap-3 rounded-[9px] px-2.5 outline-none transition-colors duration-100 hover:bg-accent focus-visible:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/60 data-[state=open]:bg-accent"
        >
          <DeviceTile os={device.os} online={online} />
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5">
              <span className="truncate text-sm font-medium">{device.name}</span>
              {device.pinned && <Pin className="size-3 shrink-0 text-tertiary" aria-label={t('devices.pinned')} />}
              {device.hasPassword && (
                <KeyRound className="size-3 shrink-0 text-tertiary" aria-label={t('devices.savedPassword')} />
              )}
            </div>
            <div className="truncate text-xs text-muted-foreground">
              <span className="tabular">{formatId(device.id)}</span>
              <span className="px-1 text-tertiary">·</span>
              {subtitle}
            </div>
          </div>
          <div className="flex items-center gap-1 opacity-0 transition-opacity duration-150 group-focus-within:opacity-100 group-hover:opacity-100 group-data-[state=open]:opacity-100 has-[[data-state=open]]:opacity-100">
            <Button
              size="sm"
              variant="tinted"
              tabIndex={-1}
              onClick={(e) => {
                e.stopPropagation()
                onConnect()
              }}
            >
              {t('devices.connect')}
            </Button>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button size="icon-sm" variant="quiet" aria-label={t('devices.more', { name: device.name })}>
                  <Ellipsis />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="min-w-[210px]">
                {items(DropdownMenuItem as MenuItemComponent, DropdownMenuSeparator)}
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent className="min-w-[210px]">
        {items(ContextMenuItem as MenuItemComponent, ContextMenuSeparator)}
      </ContextMenuContent>
    </ContextMenu>
  )
}

function GroupHeader({
  name,
  count,
  open,
  disabled,
  onToggle,
}: {
  name: string
  count: number
  open: boolean
  disabled: boolean
  onToggle: () => void
}) {
  return (
    <button
      type="button"
      aria-expanded={open}
      disabled={disabled}
      onClick={onToggle}
      className="flex h-7 w-full items-center gap-1.5 rounded-[7px] px-2.5 text-left outline-none transition-colors duration-100 hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/60 disabled:hover:bg-transparent"
    >
      <ChevronRight
        className={cn('size-3.5 shrink-0 text-tertiary transition-transform duration-150', open && 'rotate-90')}
        strokeWidth={2.25}
        aria-hidden
      />
      <span className="truncate text-xs font-semibold text-muted-foreground">{name}</span>
      <span className="text-xs text-tertiary tabular">{count}</span>
    </button>
  )
}

function GroupDialog({
  device,
  groups,
  onClose,
  onSave,
}: {
  device: SavedDevice | null
  groups: string[]
  onClose: () => void
  onSave: (d: SavedDevice, group: string | null) => void
}) {
  const t = useT()
  const [value, setValue] = useState('')
  useEffect(() => {
    if (device) setValue(device.group ?? '')
  }, [device])
  const resolved = resolveGroup(value, groups)
  const unchanged = resolved === (device?.group ?? null)
  return (
    <Dialog open={!!device} onOpenChange={(o) => !o && onClose()}>
      <DialogContent showCloseButton={false} className="sm:max-w-[380px]">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault()
            if (device && resolved && !unchanged) onSave(device, resolved)
            onClose()
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('devices.groupTitle', { name: device?.name ?? '' })}</DialogTitle>
            <DialogDescription>{t('devices.groupBody')}</DialogDescription>
          </DialogHeader>
          <div className="grid gap-2.5">
            <Input
              aria-label={t('devices.groupLabel')}
              placeholder={t('devices.groupPlaceholder')}
              value={value}
              onChange={(e) => setValue(e.target.value)}
              maxLength={MAX_GROUP_LENGTH}
              autoFocus
            />
            {groups.length > 0 && (
              <div className="flex flex-wrap gap-1.5" role="group" aria-label={t('devices.groupLabel')}>
                {groups.map((g) => {
                  const active = resolved === g
                  return (
                    <button
                      key={g}
                      type="button"
                      aria-pressed={active}
                      onClick={() => setValue(g)}
                      className={cn(
                        'inline-flex h-[26px] max-w-full items-center gap-1.5 rounded-full px-2.5 text-xs font-medium outline-none transition-colors duration-100 focus-visible:ring-[3px] focus-visible:ring-ring/60',
                        active
                          ? 'bg-primary text-primary-foreground'
                          : 'bg-fill-strong text-foreground/80 hover:bg-accent',
                      )}
                    >
                      <Folder className="size-3 shrink-0" aria-hidden />
                      <span className="truncate">{g}</span>
                    </button>
                  )
                })}
              </div>
            )}
          </div>
          <DialogFooter className="items-center">
            {device?.group && (
              <Button
                type="button"
                variant="quiet"
                className="mr-auto -ml-2"
                onClick={() => {
                  onSave(device, null)
                  onClose()
                }}
              >
                {t('devices.groupRemove')}
              </Button>
            )}
            <Button type="button" variant="secondary" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={!resolved || unchanged}>
              {t('devices.groupMove')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function DeviceSkeleton() {
  return (
    <div className="space-y-1 p-1.5" aria-busy>
      {[0, 1, 2].map((i) => (
        <div key={i} className="flex h-[52px] items-center gap-3 px-2.5">
          <span className="size-9 rounded-[10px] bg-fill-strong" />
          <div
            className="flex-1 space-y-1.5"
            style={{ animation: 'rc-breathe 1.6s ease-in-out infinite', animationDelay: `${i * 120}ms` }}
          >
            <div className="h-3 w-32 rounded bg-fill-strong" />
            <div className="h-2.5 w-48 rounded bg-fill-strong" />
          </div>
        </div>
      ))}
    </div>
  )
}

function RenameDialog({
  device,
  onClose,
  onSave,
}: {
  device: SavedDevice | null
  onClose: () => void
  onSave: (d: SavedDevice, name: string) => void
}) {
  const t = useT()
  const [name, setName] = useState('')
  useEffect(() => {
    if (device) setName(device.name)
  }, [device])
  return (
    <Dialog open={!!device} onOpenChange={(o) => !o && onClose()}>
      <DialogContent showCloseButton={false} className="sm:max-w-[360px]">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault()
            if (device && name.trim()) onSave(device, name.trim())
            onClose()
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('devices.renameTitle')}</DialogTitle>
            <DialogDescription className="tabular">{device ? formatId(device.id) : ''}</DialogDescription>
          </DialogHeader>
          <Input
            aria-label={t('devices.renameLabel')}
            value={name}
            onChange={(e) => setName(e.target.value)}
            maxLength={64}
            autoFocus
          />
          <DialogFooter>
            <Button type="button" variant="secondary" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={!name.trim()}>
              {t('common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function PasswordDialog({
  device,
  onClose,
  onSave,
}: {
  device: SavedDevice | null
  onClose: () => void
  onSave: (d: SavedDevice, password: string) => void
}) {
  const t = useT()
  const [pw, setPw] = useState('')
  useEffect(() => {
    if (device) setPw('')
  }, [device])
  return (
    <Dialog open={!!device} onOpenChange={(o) => !o && onClose()}>
      <DialogContent showCloseButton={false} className="sm:max-w-[360px]">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault()
            if (device && pw) onSave(device, pw)
            onClose()
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('devices.passwordTitle', { name: device?.name ?? '' })}</DialogTitle>
            <DialogDescription>{t('devices.passwordBody')}</DialogDescription>
          </DialogHeader>
          <Input
            type="password"
            aria-label={t('connect.password')}
            value={pw}
            onChange={(e) => setPw(e.target.value)}
            autoFocus
          />
          <DialogFooter>
            <Button type="button" variant="secondary" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={!pw}>
              {t('common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
