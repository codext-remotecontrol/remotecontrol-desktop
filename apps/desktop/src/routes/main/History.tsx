import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  ArrowDownLeft,
  ArrowUpRight,
  BadgeCheck,
  Copy,
  Ellipsis,
  Fingerprint,
  History as HistoryIcon,
  Info,
  Plug,
  ShieldAlert,
  Trash2,
} from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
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
import { copyToClipboard, CopyIconButton, DeviceTile, IconButton, Segmented } from '@/components/common'
import { toast } from '@/components/toast'
import { api, lateUnlisten, listen, toApiError } from '@/lib/api'
import { formatDateTime, formatRelative } from '@/lib/format'
import {
  authModeKey,
  endReasonKey,
  filterHistory,
  formatSpan,
  historyLine,
  historyState,
  outcomeKey,
  sessionDuration,
  type HistoryFilter,
} from '@/lib/history'
import { formatId } from '@/lib/id'
import { useApp, useT } from '@/lib/store'
import type { CloseCode, HistoryEntry } from '@/lib/types'
import { cn } from '@/lib/utils'
import { connectTo } from './ConnectCard'

type MenuItemComponent = React.ComponentType<{
  onSelect?: () => void
  children?: React.ReactNode
}>

type HistoryAction = 'connect' | 'copy-id' | 'copy-fingerprint' | 'details'

export function History({ switcher }: { switcher: React.ReactNode }) {
  const t = useT()
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null)
  const [loadError, setLoadError] = useState(false)
  const [filter, setFilter] = useState<HistoryFilter>('all')
  const [details, setDetails] = useState<HistoryEntry | null>(null)
  const [confirmClear, setConfirmClear] = useState(false)

  const load = useCallback(async () => {
    try {
      setEntries(await api.listHistory())
      setLoadError(false)
    } catch {
      setLoadError(true)
    }
  }, [])

  useEffect(() => {
    void load()
    const off = lateUnlisten(listen('history-changed', () => void load()))
    const onFocus = () => void load()
    window.addEventListener('focus', onFocus)
    return () => {
      off()
      window.removeEventListener('focus', onFocus)
    }
  }, [load])

  const visible = useMemo(() => filterHistory(entries ?? [], filter), [entries, filter])

  const clear = async () => {
    try {
      await api.clearHistory()
      setEntries([])
    } catch (e) {
      const err = toApiError(e)
      toast(err.code === 'locked' ? t('history.clearLocked') : err.message, 'error')
    }
  }

  const connect = async (e: HistoryEntry) => {
    if (!e.deviceId) return
    const failure = await connectTo(e.deviceId, t)
    if (failure) toast(failure, 'error')
  }

  const run = (e: HistoryEntry, action: HistoryAction) => {
    if (action === 'connect') void connect(e)
    else if (action === 'copy-id' && e.deviceId) void copyToClipboard(e.deviceId, t('main.idCopied'))
    else if (action === 'copy-fingerprint' && e.fingerprint)
      void copyToClipboard(e.fingerprint, t('history.fingerprintCopied'))
    else if (action === 'details') setDetails(e)
  }

  const hasEntries = (entries?.length ?? 0) > 0

  return (
    <section aria-labelledby="history-title" className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-8 items-end justify-between gap-2 pb-1.5">
        <h2 id="history-title" className="sr-only">
          {t('history.title')}
        </h2>
        {switcher}
        {hasEntries && (
          <div className="flex items-center gap-1">
            <Segmented
              size="sm"
              value={filter}
              onChange={setFilter}
              label={t('history.filter')}
              options={[
                { value: 'all', label: t('history.all') },
                { value: 'incoming', label: t('history.incoming') },
                { value: 'outgoing', label: t('history.outgoing') },
              ]}
            />
            <IconButton size="icon-xs" label={t('history.clear')} onClick={() => setConfirmClear(true)}>
              <Trash2 />
            </IconButton>
          </div>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto rounded-[12px] bg-card hairline">
        {entries === null && !loadError && <div className="h-full" aria-busy />}
        {loadError && (
          <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
            <p className="text-sm text-muted-foreground">{t('history.loadError')}</p>
            <Button size="sm" variant="secondary" onClick={() => void load()}>
              {t('common.retry')}
            </Button>
          </div>
        )}
        {entries && visible.length === 0 && (
          <div className="flex h-full min-h-[160px] flex-col items-center justify-center p-6 text-center">
            <span className="mb-3 inline-flex size-11 items-center justify-center rounded-[12px] bg-fill-strong">
              <HistoryIcon className="size-5 text-muted-foreground" strokeWidth={1.75} />
            </span>
            <p className="text-sm font-semibold">{t('history.empty.title')}</p>
            <p className="mt-0.5 max-w-[260px] text-xs text-muted-foreground">
              {t(
                filter === 'incoming'
                  ? 'history.empty.incoming'
                  : filter === 'outgoing'
                    ? 'history.empty.outgoing'
                    : 'history.empty.body',
              )}
            </p>
          </div>
        )}
        {visible.length > 0 && (
          <ul className="p-1.5" aria-labelledby="history-title">
            <AnimatePresence initial={false}>
              {visible.map((e) => (
                <motion.li
                  key={e.id}
                  layout="position"
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0, height: 0 }}
                  transition={{ duration: 0.18 }}
                >
                  <HistoryRow entry={e} onAction={(a) => run(e, a)} />
                </motion.li>
              ))}
            </AnimatePresence>
          </ul>
        )}
      </div>
      <HistoryDetails entry={details} onClose={() => setDetails(null)} onConnect={(e) => void connect(e)} />
      <AlertDialog open={confirmClear} onOpenChange={setConfirmClear}>
        <AlertDialogContent size="sm">
          <AlertDialogHeader>
            <AlertDialogTitle>{t('history.clearTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('history.clearBody')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel asChild>
              <Button variant="secondary">{t('common.cancel')}</Button>
            </AlertDialogCancel>
            <AlertDialogAction asChild>
              <Button variant="destructive" onClick={() => void clear()}>
                {t('history.clearButton')}
              </Button>
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  )
}

function DirectionTile({ entry }: { entry: HistoryEntry }) {
  const t = useT()
  const incoming = entry.direction === 'incoming'
  const Arrow = incoming ? ArrowDownLeft : ArrowUpRight
  return (
    <span className="relative shrink-0">
      <DeviceTile os={entry.os} />
      <span
        role="img"
        aria-label={t(incoming ? 'history.incoming' : 'history.outgoing')}
        className={cn(
          'absolute -right-1 -bottom-1 inline-flex size-[17px] items-center justify-center rounded-full ring-[2.5px] ring-card',
          incoming ? 'bg-primary text-primary-foreground' : 'bg-foreground/75 text-card',
        )}
      >
        <Arrow className="size-[11px]" strokeWidth={2.75} />
      </span>
    </span>
  )
}

function TrustMark({ entry, className }: { entry: HistoryEntry; className?: string }) {
  const t = useT()
  if (entry.direction !== 'incoming') return null
  return entry.knownDevice ? (
    <BadgeCheck className={cn('size-3 shrink-0 text-success', className)} aria-label={t('incoming.known')} />
  ) : (
    <ShieldAlert className={cn('size-3 shrink-0 text-warning', className)} aria-label={t('incoming.unverified')} />
  )
}

function HistoryRow({ entry, onAction }: { entry: HistoryEntry; onAction: (a: HistoryAction) => void }) {
  const t = useT()
  const locale = useApp((s) => s.locale)
  const line = historyLine(entry, t, locale)
  const outgoing = entry.direction === 'outgoing' && !!entry.deviceId
  const items = (Item: MenuItemComponent, Sep: React.ComponentType) => (
    <>
      {outgoing && (
        <Item onSelect={() => onAction('connect')}>
          <Plug />
          {t('history.connectAgain')}
        </Item>
      )}
      <Item onSelect={() => onAction('details')}>
        <Info />
        {t('history.details')}
      </Item>
      {(entry.deviceId || entry.fingerprint) && <Sep />}
      {entry.deviceId && (
        <Item onSelect={() => onAction('copy-id')}>
          <Copy />
          {t('devices.copyId')}
        </Item>
      )}
      {entry.fingerprint && (
        <Item onSelect={() => onAction('copy-fingerprint')}>
          <Fingerprint />
          {t('history.copyFingerprint')}
        </Item>
      )}
    </>
  )
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          data-history-row
          tabIndex={0}
          role="button"
          aria-label={`${t(entry.direction === 'incoming' ? 'history.incoming' : 'history.outgoing')}, ${entry.name}, ${line.parts.join(', ')}`}
          onDoubleClick={() => onAction('details')}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && e.target === e.currentTarget) {
              e.preventDefault()
              onAction('details')
            }
          }}
          className="group flex h-[52px] items-center gap-3 rounded-[9px] px-2.5 outline-none transition-colors duration-100 hover:bg-accent focus-visible:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/60 data-[state=open]:bg-accent"
        >
          <DirectionTile entry={entry} />
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5">
              <span className="truncate text-sm font-medium" dir="auto">
                {entry.name}
              </span>
              <TrustMark entry={entry} />
            </div>
            <div className="truncate text-xs text-muted-foreground">
              {line.parts.map((part, i) => (
                <span key={i}>
                  {i > 0 && <span className="px-1 text-tertiary">·</span>}
                  <span
                    className={cn(
                      i === 0 && entry.deviceId && 'tabular',
                      i === line.parts.length - 1 && line.tone === 'failed' && 'text-destructive',
                      i === line.parts.length - 1 && line.tone === 'active' && 'text-success',
                    )}
                  >
                    {part}
                  </span>
                </span>
              ))}
            </div>
          </div>
          <div className="grid shrink-0 items-center justify-items-end">
            <time
              dateTime={new Date(entry.startedAt).toISOString()}
              title={formatDateTime(entry.startedAt, locale)}
              className="[grid-area:1/1] text-xs text-muted-foreground transition-opacity duration-150 group-focus-within:opacity-0 group-hover:opacity-0 group-data-[state=open]:opacity-0 group-has-[[data-state=open]]:opacity-0"
            >
              {formatRelative(entry.startedAt, locale)}
            </time>
            <div className="[grid-area:1/1] flex items-center gap-1 opacity-0 transition-opacity duration-150 group-focus-within:opacity-100 group-hover:opacity-100 group-data-[state=open]:opacity-100 has-[[data-state=open]]:opacity-100">
              {outgoing && (
                <Button
                  size="sm"
                  variant="tinted"
                  tabIndex={-1}
                  onClick={(e) => {
                    e.stopPropagation()
                    onAction('connect')
                  }}
                >
                  {t('history.connectAgain')}
                </Button>
              )}
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button size="icon-sm" variant="quiet" aria-label={t('devices.more', { name: entry.name })}>
                    <Ellipsis />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="min-w-[200px]">
                  {items(DropdownMenuItem as MenuItemComponent, DropdownMenuSeparator)}
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </div>
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent className="min-w-[200px]">
        {items(ContextMenuItem as MenuItemComponent, ContextMenuSeparator)}
      </ContextMenuContent>
    </ContextMenu>
  )
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex min-h-9 items-center justify-between gap-4 py-1.5 text-[13px]">
      <dt className="shrink-0 text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 items-center justify-end gap-1.5 text-right">{children}</dd>
    </div>
  )
}

function HistoryDetails({
  entry,
  onClose,
  onConnect,
}: {
  entry: HistoryEntry | null
  onClose: () => void
  onConnect: (e: HistoryEntry) => void
}) {
  const t = useT()
  const locale = useApp((s) => s.locale)
  const [shown, setShown] = useState<HistoryEntry | null>(entry)
  useEffect(() => {
    if (entry) setShown(entry)
  }, [entry])
  const e = shown
  const state = e ? historyState(e) : 'ended'
  const duration = e ? sessionDuration(e) : null
  const result = !e
    ? ''
    : state === 'failed'
      ? t(outcomeKey(e.outcome as CloseCode))
      : state === 'active'
        ? t(e.outcome === 'connected' ? 'history.active' : 'history.connecting')
        : t(endReasonKey(e))
  return (
    <Dialog open={!!entry} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-[400px]">
        {e && (
          <>
            <DialogHeader className="flex-row items-center gap-3 text-left">
              <DirectionTile entry={e} />
              <div className="min-w-0">
                <DialogTitle className="truncate" dir="auto">
                  {e.name}
                </DialogTitle>
                <DialogDescription>
                  {t(e.direction === 'incoming' ? 'history.incomingSession' : 'history.outgoingSession')}
                </DialogDescription>
              </div>
            </DialogHeader>
            <dl className="divide-y divide-border/70 rounded-[10px] bg-fill-strong/50 px-3">
              {e.deviceId && (
                <Field label={t('history.field.id')}>
                  <span className="tabular">{formatId(e.deviceId)}</span>
                  {e.direction === 'incoming' && (
                    <span
                      className={cn(
                        'inline-flex items-center gap-0.5 text-xs',
                        e.knownDevice ? 'text-success' : 'text-warning',
                      )}
                      title={e.knownDevice ? undefined : t('incoming.unverifiedHint')}
                    >
                      <TrustMark entry={e} />
                      {t(e.knownDevice ? 'incoming.known' : 'incoming.unverified')}
                    </span>
                  )}
                </Field>
              )}
              {e.fingerprint && (
                <Field label={t('stats.fingerprint')}>
                  <span className="font-mono text-xs tracking-tight">{e.fingerprint}</span>
                  <CopyIconButton
                    text={e.fingerprint}
                    label={t('history.copyFingerprint')}
                    copiedMessage={t('history.fingerprintCopied')}
                  />
                </Field>
              )}
              {e.authMode && <Field label={t('history.field.access')}>{t(authModeKey(e.authMode))}</Field>}
              <Field label={t('history.field.started')}>{formatDateTime(e.startedAt, locale)}</Field>
              {e.endedAt != null && <Field label={t('history.field.ended')}>{formatDateTime(e.endedAt, locale)}</Field>}
              {duration != null && <Field label={t('history.field.duration')}>{formatSpan(duration, locale)}</Field>}
              <Field label={t('history.field.result')}>
                <span className={cn(state === 'failed' && 'text-destructive', state === 'active' && 'text-success')}>
                  {result}
                </span>
              </Field>
            </dl>
            <DialogFooter>
              {e.direction === 'outgoing' && e.deviceId ? (
                <>
                  <Button variant="secondary" onClick={onClose}>
                    {t('common.close')}
                  </Button>
                  <Button
                    autoFocus
                    onClick={() => {
                      onConnect(e)
                      onClose()
                    }}
                  >
                    {t('history.connectAgain')}
                  </Button>
                </>
              ) : (
                <Button autoFocus onClick={onClose}>
                  {t('common.done')}
                </Button>
              )}
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  )
}
