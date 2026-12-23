import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { Upload } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { toast } from '@/components/toast'
import { api, lateUnlisten } from '@/lib/api'
import { computeLayout, snapToDevicePixels, type Rect, type ScaleMode } from '@/lib/input/coords'
import { InputController } from '@/lib/input/controller'
import { cursorCssCandidates, remoteCursorIndependent } from '@/lib/input/cursor'
import { forceDark } from '@/lib/prefs'
import {
  closeWindow,
  isFullscreen,
  isMac,
  localPlatform,
  onFileDrop,
  pickFiles,
  revealPath,
  setFullscreen,
  setWindowTitle,
} from '@/lib/platform'
import { recordingOutcome, revealLabelKey } from '@/lib/recording'
import { bytesToBase64 } from '@/lib/screenshot'
import { formatId } from '@/lib/id'
import { atLoginScreen } from '@/lib/login-screen'
import { useApp, useT } from '@/lib/store'
import type { Quality, SessionCommand, SessionEvent } from '@/lib/types'
import { VideoPipeline, type DecodeMode } from '@/lib/video/pipeline'
import { AudioPlayer } from '@/lib/audio/player'
import { Samples } from '@/lib/samples'
import { applyEvent, applySnapshot, storeLockOnDisconnect, useSession } from './store'
import { Toolbar, type ToolbarActions } from './Toolbar'
import { StatusOverlay, type OverlayActions } from './StatusOverlay'
import { SidePanel } from './SidePanels'
import { RemoteFiles } from './RemoteFiles'
import { connectTo } from '../main/ConnectCard'

export default function SessionWindow({ sessionId }: { sessionId: string }) {
  const t = useT()
  const containerRef = useRef<HTMLDivElement>(null)
  const surfaceRef = useRef<HTMLDivElement>(null)
  const keyboardRef = useRef<HTMLTextAreaElement>(null)
  const canvasRef = useRef<HTMLCanvasElement | null>(null)
  const pipelineRef = useRef<VideoPipeline | null>(null)
  const audioRef = useRef<AudioPlayer | null>(null)
  const controllerRef = useRef<InputController | null>(null)
  const localPointer = useRef({ localX: 0.5, localY: 0.5, localAt: 0, pointerInside: false })
  const [mode, setMode] = useState<DecodeMode>('webcodecs')
  const [container, setContainer] = useState({ width: 0, height: 0 })
  const [fullscreen, setFs] = useState(false)
  const [dragging, setDragging] = useState(false)
  const [remoteFilesOpen, setRemoteFilesOpen] = useState(false)
  const [showRemoteCursor, setShowRemoteCursor] = useState(false)

  const status = useSession((s) => s.status)
  const video = useSession((s) => s.video)
  const host = useSession((s) => s.host)
  const scale = useSession((s) => s.scale)
  const viewOnly = useSession((s) => s.viewOnly)
  const permissions = useSession((s) => s.permissions)
  const cursorShapes = useSession((s) => s.cursorShapes)
  const cursorId = useSession((s) => s.cursorId)
  const cursorPos = useSession((s) => s.cursorPos)
  const firstFrame = useSession((s) => s.firstFrame)
  const settings = useApp((s) => s.settings)
  const savedName = useSession((s) => s.savedName)
  const frameSize = useSession((s) => s.frameSize)
  const everConnected = useSession((s) => s.everConnected)

  const command = useCallback(
    (c: SessionCommand) => {
      api.sessionCommand(sessionId, c).catch((e) => toast(e instanceof Error ? e.message : String(e), 'error'))
    },
    [sessionId],
  )

  useLayoutEffect(() => {
    forceDark(true)
    return () => forceDark(false)
  }, [])

  useEffect(() => {
    const player = new AudioPlayer(
      (audioState) => useSession.setState({ audioState }),
      (ms) => void api.logMetric('sound_on_to_first_sound', ms),
    )
    audioRef.current = player
    return () => {
      player.destroy()
      audioRef.current = null
    }
  }, [])

  const quiet = useCallback(
    (c: SessionCommand) => {
      if (useSession.getState().status !== 'connected') return
      api.sessionCommand(sessionId, c).catch(() => {})
    },
    [sessionId],
  )

  useEffect(() => {
    useSession.setState({
      sessionId,
      panel: null,
      chat: [],
      unread: 0,
      transfers: {},
      firstFrame: false,
      frameSize: undefined,
      audioConfig: undefined,
      audioOn: false,
      audioState: 'off',
      recording: undefined,
    })
    const pipeline = new VideoPipeline({
      requestKeyframe: () => quiet({ t: 'keyframe' }),
      setDecodeMode: (m) => quiet({ t: 'decode-mode', mode: m }),
      onModeChange: (m) => setMode(m),
      onFirstFrame: () => {
        useSession.setState({ firstFrame: true })
        const at = Number(localStorage.getItem('rc.connectAt') ?? 0)
        if (at && Date.now() - at < 60_000) {
          localStorage.removeItem('rc.connectAt')
          const ms = Date.now() - at
          useSession.setState({ timeToPicture: ms })
          void api.logMetric('connect_to_first_frame', ms)
        }
      },
      onFrameSize: (width, height) => useSession.setState({ frameSize: { width, height } }),
      onStats: (s) => useSession.setState({ local: s }),
      onAudio: (tsUs, data) => audioRef.current?.push(tsUs, data),
    })
    pipelineRef.current = pipeline
    setMode(pipeline.mode)
    pipeline.attachCanvas(canvasRef.current)
    let alive = true
    let ready = false
    let early: SessionEvent[] = []
    const handle = (e: SessionEvent) => {
      const before = useSession.getState().status
      const recordingBefore = useSession.getState().recording
      applyEvent(e)
      if (e.type === 'video-config') pipeline.resetForNewStream()
      else if (e.type === 'audio-config') audioRef.current?.configure(e.sampleRate, e.channels)
      else if (e.type === 'clipboard' && e.direction === 'received') {
        toast(t('clip.received', { name: useSession.getState().host?.name ?? '' }))
      } else if (e.type === 'error') toast(e.message, 'error')
      else if (e.type === 'action') {
        const st = useSession.getState()
        const name = st.host?.name ?? st.savedName ?? formatId(st.deviceId)
        if (e.error) toast(t(`actions.failed.${e.action}`, { name, error: e.error }), 'error')
        else toast(t(e.action === 'lock' ? 'actions.locked' : 'actions.restartStarted', { name }))
      } else if (e.type === 'recording') {
        const outcome = recordingOutcome(recordingBefore, e)
        if (outcome?.kind === 'saved') {
          toast(t('rec.saved'), 'default', {
            label: t(revealLabelKey(localPlatform)),
            run: () => void revealPath(outcome.path).catch((err) => toast(String(err?.message ?? err), 'error')),
          })
        } else if (outcome?.kind === 'failed') toast(t('rec.failed', { message: outcome.message }), 'error')
      } else if (e.type === 'status') {
        if (e.status === 'connected' && before !== 'connected') {
          pipeline.onConnected()
          setTimeout(() => controllerRef.current?.capture(), 50)
        } else if (e.status !== 'connected' && before === 'connected') {
          pipeline.onDisconnected()
          if (e.status === 'closed') {
            void audioRef.current?.setEnabled(false)
            useSession.setState({ audioOn: false })
          }
        }
      }
    }
    const onEvent = (e: SessionEvent) => {
      if (!alive) return
      if (ready) handle(e)
      else early.push(e)
    }
    const attach = setTimeout(() => {
      api
        .sessionAttach(sessionId, onEvent, (buf) => alive && pipeline.push(buf))
        .then((snap) => {
          if (!alive) return
          applySnapshot(snap)
          if (snap.status === 'connected') pipeline.onConnected()
          ready = true
          const queued = early
          early = []
          queued.forEach(handle)
          api
            .listDevices()
            .then((list) => {
              const d = list.find((x) => x.id === snap.deviceId)
              if (alive && d) useSession.setState({ savedName: d.name, savedOs: d.os })
            })
            .catch(() => {})
        })
        .catch((e) => {
          if (!alive) return
          toast(e instanceof Error ? e.message : String(e), 'error')
          useSession.setState({ status: 'closed', closeCode: 'network' })
        })
    }, 0)
    return () => {
      alive = false
      clearTimeout(attach)
      pipeline.destroy()
      pipelineRef.current = null
    }
  }, [sessionId, quiet])

  const setCanvas = useCallback((el: HTMLCanvasElement | null) => {
    canvasRef.current = el
    pipelineRef.current?.attachCanvas(el)
  }, [])

  useEffect(() => {
    const st = useSession.getState()
    const name = host?.name ?? st.savedName ?? formatId(st.deviceId || '')
    if (name) void setWindowTitle(`${name} - RemoteControl`)
  }, [host?.name, savedName])

  const loginScreen = atLoginScreen(host)
  useEffect(() => {
    if (!loginScreen) return
    useSession.setState({ panel: null })
    setRemoteFilesOpen(false)
  }, [loginScreen])

  const appliedDefaults = useRef(false)
  useEffect(() => {
    if (status !== 'connected' || appliedDefaults.current || !settings) return
    appliedDefaults.current = true
    useSession.setState({
      quality: settings.defaultQuality,
      maxFps: settings.maxFps,
      clipboardSync: settings.syncClipboard,
    })
    command({ t: 'quality', quality: settings.defaultQuality, maxFps: settings.maxFps })
    command({ t: 'clipboard-sync', enabled: settings.syncClipboard })
    if (useSession.getState().lockOnDisconnect) command({ t: 'lock-on-disconnect', enabled: true })
  }, [status, settings, command])

  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    const ro = new ResizeObserver(([entry]) => {
      setContainer({ width: entry.contentRect.width, height: entry.contentRect.height })
    })
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
  const picture = frameSize ?? (video ? { width: video.width, height: video.height } : null)
  const rect: Rect | null = useMemo(() => {
    if (!picture) return null
    return snapToDevicePixels(computeLayout(container, picture, scale, dpr), dpr)
  }, [container, picture?.width, picture?.height, scale, dpr])

  useEffect(() => {
    const surface = surfaceRef.current
    const keyboard = keyboardRef.current
    if (!surface || !keyboard) return
    let inputChain: Promise<void> = Promise.resolve()
    // How long input takes from the DOM event until the engine has queued it for the network.
    const lag = new Samples()
    const report = () => {
      const r = lag.take()
      if (!r) return
      void api.logMetric('input_to_engine_p50', r.p50)
      void api.logMetric('input_to_engine_p95', r.p95)
    }
    const c = new InputController({
      surface,
      keyboard,
      getRect: () => canvasRef.current?.getBoundingClientRect() ?? null,
      send: (events) => {
        const at = performance.now()
        inputChain = inputChain
          .then(() => api.sessionInput(sessionId, events))
          .then(() => {
            lag.add(performance.now() - at)
            if (lag.size >= 200) report()
          })
          .catch(() => {})
      },
      isMac,
      onReleaseFocus: () => toast(t('kb.released')),
      onCaptureChange: (captured) => useSession.setState({ captured }),
      onLocalPointer: (x, y, inside) => {
        localPointer.current = { localX: x, localY: y, localAt: performance.now(), pointerInside: inside }
      },
    })
    controllerRef.current = c
    return () => {
      c.destroy()
      controllerRef.current = null
      report()
    }
  }, [sessionId])

  const controlAllowed = status === 'connected' && !viewOnly && (permissions?.control ?? true)
  useEffect(() => {
    controllerRef.current?.setEnabled(controlAllowed)
  }, [controlAllowed])

  useEffect(() => {
    if (status !== 'connected' || !video) {
      setShowRemoteCursor(false)
      return
    }
    const check = () => {
      const pos = useSession.getState().cursorPos
      const size = useSession.getState().frameSize ?? video
      const independent = remoteCursorIndependent(pos, localPointer.current, performance.now(), size.width, size.height)
      setShowRemoteCursor(viewOnly ? pos.visible : independent)
    }
    check()
    const id = setInterval(check, 120)
    return () => clearInterval(id)
  }, [status, video, viewOnly, cursorPos])

  const shape = cursorId != null ? cursorShapes[cursorId] : undefined
  const displayScale = rect && picture ? rect.width / picture.width : 1
  useEffect(() => {
    const el = surfaceRef.current
    if (!el) return
    if (status !== 'connected') {
      el.style.cursor = 'default'
      return
    }
    if (!shape || viewOnly || !cursorPos.visible) {
      el.style.cursor = 'default'
      return
    }
    for (const candidate of cursorCssCandidates(shape, displayScale)) {
      el.style.cursor = ''
      el.style.cursor = candidate
      if (el.style.cursor) return
    }
    el.style.cursor = 'default'
  }, [shape, displayScale, status, cursorPos.visible, viewOnly])

  useEffect(() => {
    const off = lateUnlisten(
      onFileDrop((e) => {
        if (e.type === 'enter' || e.type === 'over') setDragging(true)
        else if (e.type === 'leave') setDragging(false)
        else if (e.type === 'drop') {
          setDragging(false)
          const st = useSession.getState()
          if (st.status !== 'connected' || !e.paths.length) return
          if (atLoginScreen(st.host)) {
            toast(t('tb.afterLogin', { feature: t('tb.files') }))
            return
          }
          if (st.permissions && !st.permissions.files) {
            toast(t('files.noPermission', { name: st.host?.name ?? '' }), 'error')
            return
          }
          command({ t: 'send-files', paths: e.paths })
          useSession.setState({ panel: 'files' })
        }
      }),
    )
    return off
  }, [command])

  useEffect(() => {
    const sync = () => void isFullscreen().then(setFs)
    sync()
    window.addEventListener('resize', sync)
    document.addEventListener('fullscreenchange', sync)
    return () => {
      window.removeEventListener('resize', sync)
      document.removeEventListener('fullscreenchange', sync)
    }
  }, [])

  const reconnect = useCallback(async () => {
    const st = useSession.getState()
    const failure = await connectTo(st.deviceId, t)
    if (failure) toast(failure, 'error')
    else void closeWindow()
  }, [t])

  const toolbarActions: ToolbarActions = {
    selectDisplay: (id) => {
      command({ t: 'select-display', id })
      pipelineRef.current?.resetForNewStream()
    },
    setScale: (s: ScaleMode) => useSession.setState({ scale: s }),
    setQuality: (q: Quality, fps: number) => {
      useSession.setState({ quality: q, maxFps: fps })
      command({ t: 'quality', quality: q, maxFps: fps })
    },
    toggleViewOnly: () => {
      const v = !useSession.getState().viewOnly
      useSession.setState({ viewOnly: v })
      if (v) toast(t('tb.viewOnlyOn'))
    },
    toggleAudio: () => {
      const on = !useSession.getState().audioOn
      useSession.setState({ audioOn: on })
      const cfg = useSession.getState().audioConfig
      if (cfg) audioRef.current?.configure(cfg.sampleRate, cfg.channels)
      void audioRef.current?.setEnabled(on)
      command({ t: 'audio', enabled: on })
    },
    toggleClipboard: () => {
      const v = !useSession.getState().clipboardSync
      useSession.setState({ clipboardSync: v })
      command({ t: 'clipboard-sync', enabled: v })
    },
    sendCombo: (codes) => {
      controllerRef.current?.sendCombo(codes)
      controllerRef.current?.capture()
    },
    sendSecureAttention: () => controllerRef.current?.sendSecureAttention(),
    togglePanel: (p) => {
      const cur = useSession.getState().panel
      useSession.setState({ panel: cur === p ? null : p, unread: p === 'chat' ? 0 : useSession.getState().unread })
    },
    toggleRecording: () => {
      const st = useSession.getState()
      const enabled = !st.recording?.active
      if (enabled && st.audioOn) toast(t('rec.noSound'))
      command({ t: 'record', enabled })
    },
    screenshot: () => {
      const pipeline = pipelineRef.current
      if (!pipeline) return
      void pipeline
        .snapshot()
        .then(async (blob) => {
          if (!blob) return
          const path = await api.saveScreenshot(sessionId, bytesToBase64(new Uint8Array(await blob.arrayBuffer())))
          toast(t('shot.saved'), 'default', {
            label: t(revealLabelKey(localPlatform)),
            run: () => void revealPath(path).catch((err) => toast(String(err?.message ?? err), 'error')),
          })
        })
        .catch((err) => toast(t('shot.failed', { message: String(err?.message ?? err) }), 'error'))
    },
    toggleFullscreen: () => void setFullscreen(!fullscreen).then(() => isFullscreen().then(setFs)),
    lockScreen: () => command({ t: 'lock-screen' }),
    restart: () => command({ t: 'restart' }),
    setLockOnDisconnect: (on) => {
      useSession.setState({ lockOnDisconnect: on })
      storeLockOnDisconnect(on)
      command({ t: 'lock-on-disconnect', enabled: on })
    },
    disconnect: () => command({ t: 'disconnect' }),
  }

  const overlayActions: OverlayActions = {
    cancel: () => command({ t: 'disconnect' }),
    reconnect: () => void reconnect(),
    closeWindow: () => void closeWindow(),
    retryWithPassword: (password, remember) =>
      void api
        .sessionRetryWithPassword(sessionId, password, remember)
        .catch((e) => toast(String(e?.message ?? e), 'error')),
    trustNewKey: () => void api.acceptHostKeyChange(sessionId).catch((e) => toast(String(e?.message ?? e), 'error')),
    secondFactor: (code, trust) => command({ t: 'second-factor', code, trust }),
  }

  const scaledDown = rect && picture ? rect.width * dpr < picture.width - 1 : false
  const showVideo =
    status === 'connected' ||
    status === 'reconnecting' ||
    status === 'restarting' ||
    status === 'switching' ||
    (status === 'closed' && firstFrame)

  return (
    <div className="dark relative h-full w-full overflow-hidden bg-[#0b0b0d] text-white select-none">
      <div
        ref={containerRef}
        data-tauri-drag-region
        className={scale === 'actual' ? 'absolute inset-0 overflow-auto' : 'absolute inset-0 overflow-hidden'}
      >
        <div
          style={
            scale === 'actual' && rect
              ? {
                  width: Math.max(container.width, rect.width),
                  height: Math.max(container.height, rect.height),
                  position: 'relative',
                }
              : { position: 'absolute', inset: 0 }
          }
          data-tauri-drag-region
        >
          <div
            ref={surfaceRef}
            className="absolute touch-none outline-none"
            style={
              rect
                ? { left: rect.left, top: rect.top, width: rect.width, height: rect.height, opacity: showVideo ? 1 : 0 }
                : { inset: 0, opacity: 0 }
            }
          >
            <canvas
              key={mode}
              ref={setCanvas}
              aria-label={host ? `${host.name}` : undefined}
              className="block h-full w-full transition-[filter] duration-300"
              style={{
                imageRendering: scaledDown ? 'auto' : 'pixelated',
                filter: status === 'closed' ? 'blur(6px) brightness(0.45)' : undefined,
              }}
            />
            {showRemoteCursor && shape && rect && video && (
              <img
                alt=""
                src={shape.png}
                className="pointer-events-none absolute"
                style={{
                  left: cursorPos.x * rect.width - shape.hotX * displayScale,
                  top: cursorPos.y * rect.height - shape.hotY * displayScale,
                  width: shape.width * displayScale,
                  height: shape.height * displayScale,
                  opacity: 0.9,
                }}
              />
            )}
          </div>
        </div>
      </div>
      <textarea
        ref={keyboardRef}
        aria-label={t('session.keyboardField')}
        autoCapitalize="off"
        autoCorrect="off"
        autoComplete="off"
        spellCheck={false}
        tabIndex={-1}
        className="pointer-events-none fixed top-0 left-0 h-px w-px resize-none border-0 bg-transparent p-0 text-transparent opacity-0 caret-transparent outline-none"
      />
      <StatusOverlay actions={overlayActions} />
      {everConnected && status !== 'closed' && <Toolbar actions={toolbarActions} fullscreen={fullscreen} />}
      <SidePanel
        onClose={() => {
          useSession.setState({ panel: null })
          controllerRef.current?.capture()
        }}
        onSendFiles={() => void pickFiles().then((paths) => paths.length && command({ t: 'send-files', paths }))}
        onBrowse={() => setRemoteFilesOpen(true)}
        onCancelTransfer={(id) => command({ t: 'cancel-file', id })}
        onChat={(text) => command({ t: 'chat', text })}
      />
      <RemoteFiles
        open={remoteFilesOpen}
        onOpenChange={setRemoteFilesOpen}
        list={(req, path) => command({ t: 'list-dir', req, path })}
        fetchFile={(path) => {
          command({ t: 'fetch-file', path })
          toast(t('remote.downloadStarted', { name: path.split(/[\\/]/).pop() ?? path }))
        }}
      />
      <AnimatePresence>
        {dragging && status === 'connected' && !loginScreen && (
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.15 }}
            className="pointer-events-none absolute inset-0 z-50 flex items-center justify-center bg-black/45 p-5"
          >
            <div className="flex h-full w-full flex-col items-center justify-center rounded-[22px] border-2 border-dashed border-white/35 text-center">
              <span className="inline-flex size-14 items-center justify-center rounded-[16px] bg-white/12">
                <Upload className="size-6" />
              </span>
              <p className="mt-4 text-[17px] font-semibold">{t('files.drop', { name: host?.name ?? '' })}</p>
              <p className="mt-1 text-[13px] text-white/60">{t('files.dropHint')}</p>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  )
}
