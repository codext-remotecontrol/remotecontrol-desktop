import { useEffect, useRef, useState, type ReactNode } from 'react'
import {
  ArrowLeftRight,
  Camera,
  CircleDot,
  ClipboardCopy,
  ClipboardX,
  Eye,
  FolderUp,
  Gauge,
  Keyboard,
  Lock,
  LockKeyhole,
  Maximize,
  MessageCircle,
  Minimize,
  Monitor,
  Power,
  RotateCcw,
  Scan,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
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
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { Kbd, Segmented } from '@/components/common'
import { formatBitrate, formatDuration, formatRtt } from '@/lib/format'
import { formatId } from '@/lib/id'
import { releaseComboLabel } from '@/lib/input/keys'
import { atLoginScreen, restartNotes } from '@/lib/login-screen'
import type { ScaleMode } from '@/lib/input/coords'
import { isMac } from '@/lib/platform'
import { recordingElapsed } from '@/lib/recording'
import { useApp, useT, type TFn } from '@/lib/store'
import type { PathKind, Quality } from '@/lib/types'
import { cn } from '@/lib/utils'
import { useSession } from './store'
import { audioPlaybackAvailable } from '@/lib/audio/player'

export type ToolbarActions = {
  selectDisplay: (id: number) => void
  setScale: (s: ScaleMode) => void
  setQuality: (q: Quality, fps: number) => void
  toggleViewOnly: () => void
  toggleClipboard: () => void
  toggleAudio: () => void
  sendCombo: (codes: string[]) => void
  sendSecureAttention: () => void
  togglePanel: (p: 'files' | 'chat') => void
  toggleRecording: () => void
  screenshot: () => void
  toggleFullscreen: () => void
  lockScreen: () => void
  restart: () => void
  setLockOnDisconnect: (on: boolean) => void
  disconnect: () => void
}

const HIDE_AFTER_MS = 2000
const REVEAL_EDGE_PX = 8

export function Toolbar({ actions, fullscreen }: { actions: ToolbarActions; fullscreen: boolean }) {
  const t = useT()
  const status = useSession((s) => s.status)
  const recording = useSession((s) => !!s.recording?.active)
  const [visible, setVisible] = useState(true)
  const [menus, setMenus] = useState(0)
  const hovering = useRef(false)
  const focusWithin = useRef(false)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const barRef = useRef<HTMLDivElement>(null)
  const pinned = status !== 'connected' || menus > 0

  useEffect(() => {
    const arm = () => {
      if (timer.current) clearTimeout(timer.current)
      timer.current = setTimeout(() => {
        if (!hovering.current && !focusWithin.current) setVisible(false)
      }, HIDE_AFTER_MS)
    }
    const onMove = (e: PointerEvent) => {
      const r = barRef.current?.getBoundingClientRect()
      const near = r && e.clientY <= r.bottom + 12 && e.clientX >= r.left - 24 && e.clientX <= r.right + 24
      if (e.clientY <= REVEAL_EDGE_PX || (visible && near)) {
        hovering.current = !!near || e.clientY <= REVEAL_EDGE_PX
        setVisible(true)
        arm()
      } else {
        hovering.current = false
      }
    }
    window.addEventListener('pointermove', onMove)
    arm()
    return () => {
      window.removeEventListener('pointermove', onMove)
      if (timer.current) clearTimeout(timer.current)
    }
  }, [visible])

  const show = visible || pinned
  const menuProps = { onOpenChange: (o: boolean) => setMenus((n) => Math.max(0, n + (o ? 1 : -1))) }

  return (
    <div className="pointer-events-none fixed inset-x-0 top-0 z-30 flex justify-center pt-2.5">
      <AnimatePresence initial={false}>
        {show ? (
          <motion.div
            key="bar"
            ref={barRef}
            role="toolbar"
            aria-label={t('tb.label')}
            initial={{ y: -56, opacity: 0 }}
            animate={{ y: 0, opacity: 1 }}
            exit={{ y: -56, opacity: 0 }}
            transition={{ type: 'spring', stiffness: 520, damping: 40 }}
            onFocus={() => (focusWithin.current = true)}
            onBlur={() => (focusWithin.current = false)}
            className="pointer-events-auto flex h-11 items-center gap-0.5 rounded-[14px] px-1.5 text-white material-dark"
          >
            <ToolbarContent actions={actions} fullscreen={fullscreen} menuProps={menuProps} t={t} />
          </motion.div>
        ) : (
          <motion.button
            key="handle"
            type="button"
            aria-label={recording ? t('tb.showRecording') : t('tb.show')}
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            onPointerEnter={() => setVisible(true)}
            onFocus={() => setVisible(true)}
            className="pointer-events-auto relative mt-0.5 h-[5px] w-10 rounded-full bg-white/25 outline-none hover:bg-white/45 focus-visible:ring-2 focus-visible:ring-white/60"
          >
            {recording && <RecordingDot className="absolute top-1/2 left-full ml-2 size-1.5 -translate-y-1/2" />}
          </motion.button>
        )}
      </AnimatePresence>
    </div>
  )
}

type MenuProps = { onOpenChange: (o: boolean) => void }

function ToolbarContent({
  actions,
  fullscreen,
  menuProps,
  t,
}: {
  actions: ToolbarActions
  fullscreen: boolean
  menuProps: MenuProps
  t: TFn
}) {
  const host = useSession((s) => s.host)
  const deviceId = useSession((s) => s.deviceId)
  const video = useSession((s) => s.video)
  const scale = useSession((s) => s.scale)
  const quality = useSession((s) => s.quality)
  const maxFps = useSession((s) => s.maxFps)
  const viewOnly = useSession((s) => s.viewOnly)
  const clipboardSync = useSession((s) => s.clipboardSync)
  const permissions = useSession((s) => s.permissions)
  const unread = useSession((s) => s.unread)
  const panel = useSession((s) => s.panel)
  const activeTransfers = useSession(
    (s) => Object.values(s.transfers).filter((x) => x.status === 'active' || x.status === 'waiting').length,
  )
  const connected = useSession((s) => s.status === 'connected')
  const savedName = useSession((s) => s.savedName)
  const name = host?.name ?? savedName ?? formatId(deviceId)
  const displays = host?.displays ?? []
  const noControl = permissions ? !permissions.control : false
  const loginScreen = atLoginScreen(host)
  const chip = loginScreen && connected
  const label = (feature: string) => (loginScreen ? t('tb.afterLogin', { feature }) : feature)

  return (
    <>
      {/* Narrow windows keep every button: the name goes first, then the stats. */}
      <div
        data-tauri-drag-region="deep"
        className={cn(
          'flex h-full max-w-[180px] items-center gap-2 pr-2 pl-2.5 max-[880px]:hidden',
          chip && 'max-[1060px]:hidden',
        )}
      >
        <Lock className="size-3 shrink-0 text-white/45" strokeWidth={2.25} />
        <span className="truncate text-[13px] font-semibold text-white/90">{name}</span>
      </div>
      {chip && (
        <Tip label={t('tb.loginScreenHint', { name })} sideOffset={16}>
          <span
            tabIndex={0}
            className="mr-1 shrink-0 rounded-[5px] bg-white/12 px-1.5 py-0.5 text-[11px] leading-[14px] font-medium whitespace-nowrap text-white/80 outline-none focus-visible:ring-2 focus-visible:ring-white/60 max-[1060px]:ml-1.5 max-[880px]:hidden"
          >
            {t('tb.loginScreen')}
          </span>
        </Tip>
      )}
      <Sep className="max-[880px]:hidden" />
      <DropdownMenu {...menuProps}>
        <Tip label={t('tb.display')}>
          <DropdownMenuTrigger asChild disabled={!connected || displays.length < 2}>
            <TbButton aria-label={t('tb.display')}>
              <Monitor />
              {displays.length > 1 && (
                <span className="ml-0.5 text-[11px] font-semibold text-white/70 tabular">
                  {Math.max(1, displays.findIndex((d) => d.id === (video?.display ?? host?.activeDisplay)) + 1)}
                </span>
              )}
            </TbButton>
          </DropdownMenuTrigger>
        </Tip>
        <DropdownMenuContent align="start" className="min-w-[240px]">
          <DropdownMenuLabel className="text-xs text-muted-foreground">{t('tb.displays')}</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={String(video?.display ?? host?.activeDisplay ?? '')}
            onValueChange={(v) => actions.selectDisplay(Number(v))}
          >
            {displays.map((d) => (
              <DropdownMenuRadioItem key={d.id} value={String(d.id)} className="py-1.5">
                <div className="flex flex-col">
                  <span>{d.name}</span>
                  <span className="text-xs opacity-60 tabular">
                    {d.width} × {d.height}
                    {d.primary ? ` · ${t('tb.primary')}` : ''}
                  </span>
                </div>
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <DropdownMenu {...menuProps}>
        <Tip label={t('tb.scale')}>
          <DropdownMenuTrigger asChild>
            <TbButton aria-label={t('tb.scale')}>
              <Scan />
            </TbButton>
          </DropdownMenuTrigger>
        </Tip>
        <DropdownMenuContent align="start" className="min-w-[200px]">
          <DropdownMenuRadioGroup value={scale} onValueChange={(v) => actions.setScale(v as ScaleMode)}>
            <DropdownMenuRadioItem value="fit">{t('scale.fit')}</DropdownMenuRadioItem>
            <DropdownMenuRadioItem value="actual">{t('scale.actual')}</DropdownMenuRadioItem>
            <DropdownMenuRadioItem value="fill">{t('scale.fill')}</DropdownMenuRadioItem>
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <Popover {...menuProps}>
        <Tip label={t('tb.quality')}>
          <PopoverTrigger asChild disabled={!connected}>
            <TbButton aria-label={t('tb.quality')}>
              <Gauge />
            </TbButton>
          </PopoverTrigger>
        </Tip>
        <PopoverContent align="center" sideOffset={10} className="w-[288px] p-3.5">
          <div className="text-xs font-semibold text-muted-foreground">{t('tb.quality')}</div>
          <Segmented<Quality>
            className="mt-2 flex w-full"
            label={t('tb.quality')}
            value={quality}
            onChange={(q) => actions.setQuality(q, maxFps)}
            options={[
              { value: 'speed', label: t('quality.speed') },
              { value: 'balanced', label: t('quality.balanced') },
              { value: 'quality', label: t('quality.quality') },
            ]}
          />
          <p className="mt-1.5 text-xs text-muted-foreground">{t(`quality.${quality}Hint`)}</p>
          <div className="mt-3.5 text-xs font-semibold text-muted-foreground">{t('tb.fps')}</div>
          <Segmented<string>
            className="mt-2 flex w-full"
            label={t('tb.fps')}
            value={String(maxFps)}
            onChange={(v) => actions.setQuality(quality, Number(v))}
            options={[
              { value: '15', label: '15' },
              { value: '30', label: '30' },
              { value: '60', label: '60' },
              { value: '0', label: t('fps.max') },
            ]}
          />
        </PopoverContent>
      </Popover>
      <Sep />
      <Tip label={noControl ? t('tb.noControl', { name }) : t('tb.viewOnly')}>
        <TbButton
          aria-label={t('tb.viewOnly')}
          aria-pressed={viewOnly || noControl}
          pressed={viewOnly || noControl}
          onClick={actions.toggleViewOnly}
          disabled={noControl}
        >
          <Eye />
        </TbButton>
      </Tip>
      <Tip label={loginScreen ? label(t('perms.clipboardShort')) : t('tb.clipboard')}>
        <TbButton
          aria-label={t('tb.clipboard')}
          aria-pressed={clipboardSync}
          pressed={clipboardSync && !!permissions?.clipboard}
          onClick={actions.toggleClipboard}
          disabled={loginScreen || permissions?.clipboard === false}
        >
          {clipboardSync ? <ClipboardCopy /> : <ClipboardX />}
        </TbButton>
      </Tip>
      <SoundButton actions={actions} name={name} t={t} />
      <KeyboardPopover actions={actions} menuProps={menuProps} name={name} hostOs={host?.os} t={t} />
      <ActionsMenu actions={actions} menuProps={menuProps} name={name} t={t} />
      <Sep />
      <Tip label={label(t('tb.files'))}>
        <TbButton
          aria-label={t('tb.files')}
          pressed={panel === 'files'}
          aria-pressed={panel === 'files'}
          disabled={loginScreen}
          onClick={() => actions.togglePanel('files')}
        >
          <FolderUp />
          <Badge n={activeTransfers} />
        </TbButton>
      </Tip>
      <Tip label={label(t('tb.chat'))}>
        <TbButton
          aria-label={unread ? `${t('tb.chat')}, ${t('chat.unread', { n: unread })}` : t('tb.chat')}
          pressed={panel === 'chat'}
          aria-pressed={panel === 'chat'}
          disabled={loginScreen}
          onClick={() => actions.togglePanel('chat')}
        >
          <MessageCircle />
          <Badge n={unread} />
        </TbButton>
      </Tip>
      <Tip label={t('tb.screenshot')}>
        <TbButton aria-label={t('tb.screenshot')} disabled={!connected} onClick={actions.screenshot}>
          <Camera />
        </TbButton>
      </Tip>
      <RecordButton actions={actions} t={t} />
      <Sep />
      <StatsChip menuProps={menuProps} t={t} />
      <Tip label={fullscreen ? t('tb.exitFullscreen') : t('tb.fullscreen')}>
        <TbButton
          aria-label={fullscreen ? t('tb.exitFullscreen') : t('tb.fullscreen')}
          onClick={actions.toggleFullscreen}
        >
          {fullscreen ? <Minimize /> : <Maximize />}
        </TbButton>
      </Tip>
      <Tip label={t('tb.disconnect')}>
        <button
          type="button"
          aria-label={t('tb.disconnect')}
          onClick={actions.disconnect}
          className="ml-1 inline-flex h-[30px] w-[38px] items-center justify-center rounded-[9px] bg-[#ff453a] text-white outline-none transition-colors hover:bg-[#ff5a50] active:bg-[#e63d33] focus-visible:ring-2 focus-visible:ring-white/70"
        >
          <X className="size-4" strokeWidth={2.5} />
        </button>
      </Tip>
    </>
  )
}

function SoundButton({ actions, name, t }: { actions: ToolbarActions; name: string; t: TFn }) {
  const audioOn = useSession((s) => s.audioOn)
  const audioState = useSession((s) => s.audioState)
  const allowed = useSession((s) => s.permissions?.audio ?? true)
  const connected = useSession((s) => s.status === 'connected')
  const loginScreen = useSession((s) => atLoginScreen(s.host))
  const playable = audioPlaybackAvailable() && audioState !== 'unavailable'
  const usable = connected && playable && allowed && !loginScreen
  const label = !playable
    ? t('tb.soundUnavailable')
    : loginScreen
      ? t('tb.afterLogin', { feature: t('perms.audioShort') })
      : !allowed
        ? t('tb.soundNotShared', { name })
        : audioOn
          ? t('tb.soundOff')
          : t('tb.sound')
  return (
    <Tip label={label}>
      <TbButton
        aria-label={label}
        aria-pressed={audioOn}
        pressed={audioOn && usable}
        disabled={!usable}
        onClick={actions.toggleAudio}
      >
        {audioOn && usable ? <Volume2 /> : <VolumeX />}
      </TbButton>
    </Tip>
  )
}

function RecordButton({ actions, t }: { actions: ToolbarActions; t: TFn }) {
  const recording = useSession((s) => s.recording)
  const connected = useSession((s) => s.status === 'connected')
  const active = !!recording?.active
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!active) return
    setNow(Date.now())
    const id = setInterval(() => setNow(Date.now()), 500)
    return () => clearInterval(id)
  }, [active])
  const label = active ? t('tb.recordStop') : t('tb.record')
  return (
    <Tip label={label}>
      <TbButton
        aria-label={label}
        aria-pressed={active}
        disabled={!active && !connected}
        onClick={actions.toggleRecording}
        className={active ? 'gap-1.5 px-2' : undefined}
      >
        {active && recording ? (
          <>
            <RecordingDot />
            <span className="text-[12px] font-medium text-white/90 tabular">
              {formatDuration(recordingElapsed(recording, now))}
            </span>
          </>
        ) : (
          <CircleDot />
        )}
      </TbButton>
    </Tip>
  )
}

function RecordingDot({ className }: { className?: string }) {
  return (
    <span
      aria-hidden
      className={cn('block size-2 shrink-0 rounded-full bg-[#ff453a]', className)}
      style={{ animation: 'rc-breathe 2.4s ease-in-out infinite' }}
    />
  )
}

function KeyboardPopover({
  actions,
  menuProps,
  name,
  hostOs,
  t,
}: {
  actions: ToolbarActions
  menuProps: MenuProps
  name: string
  hostOs: string | undefined
  t: TFn
}) {
  const connected = useSession((s) => s.status === 'connected')
  const combos: { label: string; codes?: string[]; sas?: boolean }[] =
    hostOs === 'macos'
      ? [
          { label: '⌘ Tab', codes: ['MetaLeft', 'Tab'] },
          { label: '⌘ Space', codes: ['MetaLeft', 'Space'] },
          { label: '⌥⌘ Esc', codes: ['AltLeft', 'MetaLeft', 'Escape'] },
          { label: '⇧⌘ 3', codes: ['ShiftLeft', 'MetaLeft', 'Digit3'] },
        ]
      : [
          ...(hostOs === 'windows' ? [{ label: t('kb.cad'), sas: true }] : []),
          { label: 'Alt Tab', codes: ['AltLeft', 'Tab'] },
          { label: hostOs === 'windows' ? 'Win' : 'Super', codes: ['MetaLeft'] },
          { label: hostOs === 'windows' ? 'Win L' : 'Super L', codes: ['MetaLeft', 'KeyL'] },
          { label: 'PrtSc', codes: ['PrintScreen'] },
        ]
  const systemExamples = isMac ? '⌘ Tab, ⌘ Space' : 'Alt+Tab, Win+L'
  return (
    <Popover {...menuProps}>
      <Tip label={t('tb.keyboard')}>
        <PopoverTrigger asChild>
          <TbButton aria-label={t('tb.keyboard')}>
            <Keyboard />
          </TbButton>
        </PopoverTrigger>
      </Tip>
      <PopoverContent align="center" sideOffset={10} className="w-[300px] p-3.5">
        <div className="text-sm font-semibold">{t('tb.keyboard')}</div>
        <p className="mt-1 text-xs leading-[16px] text-muted-foreground">{t('kb.body', { name })}</p>
        <p className="mt-2 flex flex-wrap items-center gap-1 text-xs leading-[18px]">
          {t('kb.release', { combo: '\u0000' })
            .split('\u0000')
            .flatMap((part, i) => (i === 0 ? [part] : [<Kbd key={i}>{releaseComboLabel(isMac)}</Kbd>, part]))}
        </p>
        <p className="mt-1 text-xs leading-[16px] text-muted-foreground">
          {t('kb.system', { examples: systemExamples })}
        </p>
        <div className="mt-3 text-xs font-semibold text-muted-foreground">{t('kb.send', { name })}</div>
        <div className="mt-1.5 flex flex-wrap gap-1.5">
          {combos.map((c) => (
            <button
              key={c.label}
              type="button"
              disabled={!connected}
              onClick={() => (c.sas ? actions.sendSecureAttention() : c.codes && actions.sendCombo(c.codes))}
              className="h-7 rounded-[7px] bg-fill-strong px-2.5 text-xs font-medium outline-none transition-colors hover:bg-white/15 focus-visible:ring-[3px] focus-visible:ring-ring/60 disabled:opacity-40"
            >
              {c.label}
            </button>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  )
}

function ActionsMenu({
  actions,
  menuProps,
  name,
  t,
}: {
  actions: ToolbarActions
  menuProps: MenuProps
  name: string
  t: TFn
}) {
  const host = useSession((s) => s.host)
  const connected = useSession((s) => s.status === 'connected')
  const control = useSession((s) => s.permissions?.control ?? true)
  const lockOnDisconnect = useSession((s) => s.lockOnDisconnect)
  const [confirm, setConfirm] = useState(false)
  const features = host?.features ?? []
  const canLock = features.includes('lock')
  const canRestart = features.includes('restart')
  const note = atLoginScreen(host)
    ? t('actions.loginScreen')
    : !canLock && !canRestart
      ? t('actions.needsUpdate', { name })
      : !control
        ? t('actions.noControl', { name })
        : null
  const openConfirm = (o: boolean) => {
    setConfirm(o)
    menuProps.onOpenChange(o)
  }
  return (
    <>
      <DropdownMenu {...menuProps}>
        <Tip label={t('tb.actions')}>
          <DropdownMenuTrigger asChild disabled={!connected}>
            <TbButton aria-label={t('tb.actions')}>
              <Power />
            </TbButton>
          </DropdownMenuTrigger>
        </Tip>
        <DropdownMenuContent align="center" className="w-[260px]">
          <DropdownMenuItem disabled={!canLock || !control} onSelect={actions.lockScreen}>
            <LockKeyhole />
            {t('actions.lock')}
          </DropdownMenuItem>
          <DropdownMenuItem disabled={!canRestart || !control} onSelect={() => openConfirm(true)}>
            <RotateCcw />
            {t('actions.restart')}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuCheckboxItem
            checked={lockOnDisconnect}
            disabled={!canLock || !control}
            onCheckedChange={(v) => actions.setLockOnDisconnect(v === true)}
            onSelect={(e) => e.preventDefault()}
          >
            {t('actions.lockOnDisconnect')}
          </DropdownMenuCheckboxItem>
          {note && <p className="px-2 pt-1 pb-1.5 text-xs leading-[16px] text-muted-foreground">{note}</p>}
        </DropdownMenuContent>
      </DropdownMenu>
      <RestartDialog open={confirm} onOpenChange={openConfirm} onConfirm={actions.restart} name={name} t={t} />
    </>
  )
}

function RestartDialog({
  open,
  onOpenChange,
  onConfirm,
  name,
  t,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  onConfirm: () => void
  name: string
  t: TFn
}) {
  const host = useSession((s) => s.host)
  const notes = host ? restartNotes(host) : []
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent size="sm">
        <AlertDialogHeader>
          <AlertDialogTitle>{t('restart.title', { name })}</AlertDialogTitle>
          <AlertDialogDescription>{t('restart.body')}</AlertDialogDescription>
        </AlertDialogHeader>
        {notes.length > 0 && (
          <ul className="space-y-1.5 text-center text-xs leading-[17px] text-muted-foreground">
            {notes.map((n) => (
              <li key={n}>{t(n, { name })}</li>
            ))}
          </ul>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel asChild>
            <Button variant="secondary">{t('common.cancel')}</Button>
          </AlertDialogCancel>
          <AlertDialogAction asChild>
            <Button variant="destructive" onClick={onConfirm}>
              {t('restart.confirm')}
            </Button>
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}

const PATH_TONE: Record<PathKind, string> = {
  relay: 'bg-white/12 text-white/80',
  lan: 'bg-[#30d158]/22 text-[#6ee391]',
  tailscale: 'bg-[#64d2ff]/20 text-[#8fdcff]',
  direct: 'bg-[#30d158]/22 text-[#6ee391]',
}

function StatsChip({ menuProps, t }: { menuProps: MenuProps; t: TFn }) {
  const stats = useSession((s) => s.stats)
  const local = useSession((s) => s.local)
  const host = useSession((s) => s.host)
  const video = useSession((s) => s.video)
  const locale = useApp((s) => s.locale)
  const connected = useSession((s) => s.status === 'connected')
  const timeToPicture = useSession((s) => s.timeToPicture)
  if (!connected || !stats) return null
  const fps = stats.fps
  const rtt = formatRtt(stats.rttMs).split(' ')
  const rows: [string, ReactNode][] = [
    [t('stats.latency'), formatRtt(stats.rttMs)],
    [t('stats.fps'), `${fps} fps`],
    [t('stats.bitrate'), formatBitrate(stats.kbps, locale)],
    [t('stats.resolution'), video ? `${video.width} × ${video.height}` : '-'],
    [t('stats.path'), t(`path.${stats.path}`)],
    [t('stats.encoder'), stats.encoder],
    [
      t('stats.decoder'),
      local
        ? `${t(local.mode === 'webcodecs' ? 'stats.decoderHw' : 'stats.decoderNative')}${local.codec ? ` · ${local.codec}` : ''}`
        : '-',
    ],
    [t('stats.decode'), local && local.decodeMs > 0 ? `${local.decodeMs.toFixed(1)} ms` : '-'],
    [t('stats.encryption'), t('stats.encryptionValue')],
    ...(timeToPicture
      ? ([[t('stats.firstPicture'), `${(timeToPicture / 1000).toFixed(2)} s`]] as [string, ReactNode][])
      : []),
  ]
  return (
    <Popover {...menuProps}>
      <Tip label={t('tb.details')}>
        <PopoverTrigger asChild>
          <button
            type="button"
            aria-label={t('tb.details')}
            className="mx-0.5 inline-flex h-[30px] items-center gap-2 rounded-[9px] px-2 text-[12px] font-medium whitespace-nowrap text-white/80 outline-none transition-colors hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-white/60 data-[state=open]:bg-white/15 max-[720px]:hidden"
          >
            <span className="tabular">
              <span className="inline-block min-w-[3ch] text-right">{fps}</span> fps
            </span>
            <span className="text-white/35">·</span>
            <span className="tabular">
              <span className="inline-block min-w-[3ch] text-right">{rtt[0]}</span> {rtt[1]}
            </span>
            <span
              className={cn(
                'min-w-[52px] rounded-[5px] px-1.5 py-px text-center text-[10px] font-semibold tracking-[0.02em] uppercase',
                PATH_TONE[stats.path],
              )}
            >
              {t(`path.${stats.path}`)}
            </span>
          </button>
        </PopoverTrigger>
      </Tip>
      <PopoverContent align="end" sideOffset={10} className="w-[280px] p-0">
        <div className="flex items-center gap-2 px-3.5 pt-3 pb-2">
          <ArrowLeftRight className="size-3.5 text-muted-foreground" />
          <span className="text-sm font-semibold">{t('tb.details')}</span>
        </div>
        <dl className="px-3.5 pb-3 text-xs">
          {rows.map(([k, v]) => (
            <div key={k} className="flex justify-between gap-4 border-t border-separator py-1.5 first:border-t-0">
              <dt className="text-muted-foreground">{k}</dt>
              <dd className="truncate text-right font-medium tabular">{v}</dd>
            </div>
          ))}
          {host?.fingerprint && (
            <div className="flex justify-between gap-4 border-t border-separator py-1.5">
              <dt className="text-muted-foreground">{t('stats.fingerprint')}</dt>
              <dd className="font-mono text-[11px]">{host.fingerprint}</dd>
            </div>
          )}
        </dl>
      </PopoverContent>
    </Popover>
  )
}

function Tip({ label, sideOffset = 10, children }: { label: string; sideOffset?: number; children: ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side="bottom" sideOffset={sideOffset}>
        {label}
      </TooltipContent>
    </Tooltip>
  )
}

/** Unavailable buttons stay hoverable (aria-disabled): a disabled one never closes its tooltip again. */
function TbButton({
  pressed,
  disabled,
  onClick,
  className,
  children,
  ...props
}: React.ComponentProps<'button'> & { pressed?: boolean }) {
  return (
    <button
      type="button"
      {...props}
      aria-disabled={disabled || undefined}
      onClick={disabled ? undefined : onClick}
      className={cn(
        'relative inline-flex h-[30px] min-w-[32px] items-center justify-center rounded-[9px] px-1.5 text-white/85 outline-none transition-colors duration-150 hover:bg-white/10 hover:text-white focus-visible:ring-2 focus-visible:ring-white/60 aria-disabled:opacity-35 aria-disabled:hover:bg-transparent data-[state=open]:bg-white/15 [&_svg]:size-[17px] [&_svg]:shrink-0',
        pressed && 'bg-white/16 text-white',
        className,
      )}
    >
      {children}
    </button>
  )
}

function Badge({ n }: { n: number }) {
  if (!n) return null
  return (
    <span className="absolute -top-0.5 -right-0.5 inline-flex h-[15px] min-w-[15px] items-center justify-center rounded-full bg-[#ff453a] px-1 text-[10px] leading-none font-bold text-white tabular">
      {n > 9 ? '9+' : n}
    </span>
  )
}

function Sep({ className }: { className?: string }) {
  return <span className={cn('mx-1 h-4 w-px bg-white/14', className)} aria-hidden />
}
