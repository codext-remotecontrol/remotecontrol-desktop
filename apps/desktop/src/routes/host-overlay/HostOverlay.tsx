import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { AlertTriangle, ChevronUp, MessageCircle, Pause, Play, Send, X } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { api, lateUnlisten, listen } from '@/lib/api'
import { formatDuration, safeText } from '@/lib/format'
import { forceDark } from '@/lib/prefs'
import { hideWindow, resizeCentered, setWindowTitle } from '@/lib/platform'
import { useApp, useT } from '@/lib/store'
import type { ChatMessage, HostSession } from '@/lib/types'
import { cn } from '@/lib/utils'

const NO_SESSIONS: HostSession[] = []
const COLLAPSED = { width: 600, height: 64 }
const EXPANDED = { width: 600, height: 420 }

export default function HostOverlay() {
  const t = useT()
  const sessions = useApp((s) => s.state?.hostSessions ?? NO_SESSIONS)
  const earlierError = useApp((s) => s.state?.hostError?.message ?? null)
  const [now, setNow] = useState(Date.now())
  const [expanded, setExpanded] = useState(false)
  const [chat, setChat] = useState<Record<string, ChatMessage[]>>({})
  const [unread, setUnread] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const expandedRef = useRef(expanded)
  expandedRef.current = expanded

  useLayoutEffect(() => {
    forceDark(true)
    const html = document.documentElement
    html.style.background = 'transparent'
    document.body.style.background = 'transparent'
    return () => {
      forceDark(false)
      html.style.background = ''
      document.body.style.background = ''
    }
  }, [])

  useEffect(() => {
    void setWindowTitle('RemoteControl')
    const id = setInterval(() => setNow(Date.now()), 1000)
    const off = lateUnlisten(
      listen('host-chat', (m) => {
        setChat((c) => ({ ...c, [m.sessionId]: [...(c[m.sessionId] ?? []), { from: m.from, text: m.text, ts: m.ts }] }))
        if (m.from === 'peer' && !expandedRef.current) setUnread((n) => n + 1)
      }),
    )
    const offError = lateUnlisten(
      listen('host-error', (e) => {
        setError(e.message)
        setExpanded(false)
      }),
    )
    return () => {
      clearInterval(id)
      off()
      offError()
    }
  }, [])

  useEffect(() => {
    const size = expanded ? EXPANDED : COLLAPSED
    void resizeCentered(size.width, size.height).catch(() => {})
    if (expanded) setUnread(0)
  }, [expanded])

  const primary: HostSession | undefined = sessions[sessions.length - 1]
  const shownError = error ?? earlierError
  if (shownError && !primary) {
    return (
      <div className="flex h-full w-full flex-col items-center px-2 pt-2 text-white">
        <motion.div
          role="alert"
          initial={{ y: -10, opacity: 0 }}
          animate={{ y: 0, opacity: 1 }}
          className="flex h-11 max-w-full items-center gap-2.5 rounded-full py-1 pr-1 pl-3.5 material-solid-dark"
        >
          <AlertTriangle className="size-4 shrink-0 text-[#ffb340]" />
          <span className="min-w-0 truncate text-[13px] font-medium" title={shownError}>
            {/screen recording/i.test(shownError) ? t('overlay.errorScreen') : t('overlay.error', { message: shownError })}
          </span>
          <PillButton label={t('common.close')} onClick={() => void hideWindow()}>
            <X className="size-4" />
          </PillButton>
        </motion.div>
      </div>
    )
  }
  if (!primary) return null

  const many = sessions.length > 1
  const anyControl = sessions.some((s) => s.permissions.control)
  const label = many
    ? t('overlay.many', { n: sessions.length })
    : t(primary.permissions.control ? 'overlay.controlling' : 'overlay.viewing', {
        name: safeText(primary.viewerName, 40),
      })
  const elapsed = formatDuration(now - Math.min(...sessions.map((s) => s.startedAt)))

  const togglePause = () => {
    for (const s of sessions) {
      void api.hostSessionUpdate(s.sessionId, { ...s.permissions, control: !anyControl }).catch(() => {})
    }
  }
  const stop = () => {
    for (const s of sessions) void api.hostSessionDisconnect(s.sessionId).catch(() => {})
  }

  return (
    <div className="flex h-full w-full flex-col items-center px-2 pt-2 text-white">
      <motion.div
        role="status"
        aria-live="polite"
        initial={{ y: -10, opacity: 0 }}
        animate={{ y: 0, opacity: 1 }}
        transition={{ type: 'spring', stiffness: 420, damping: 32 }}
        className="flex h-11 max-w-full items-center gap-1 rounded-full py-1 pr-1 pl-3.5 material-solid-dark"
      >
        <div data-tauri-drag-region="deep" className="flex min-w-0 items-center gap-2.5 pr-1.5">
          <span className="relative inline-flex size-2 shrink-0">
            <span
              className="absolute inset-0 rounded-full bg-[#ff453a]"
              style={{ animation: 'rc-pulse-ring 1.8s ease-out infinite' }}
            />
            <span className="relative size-2 rounded-full bg-[#ff453a]" />
          </span>
          <span className="truncate text-[13px] font-medium">{label}</span>
          <span className="shrink-0 text-[13px] text-white/55 tabular">{elapsed}</span>
        </div>
        <PillButton label={anyControl ? t('overlay.pause') : t('overlay.resume')} onClick={togglePause}>
          {anyControl ? (
            <Pause className="size-3.5" fill="currentColor" />
          ) : (
            <Play className="size-3.5" fill="currentColor" />
          )}
        </PillButton>
        <PillButton
          label={expanded ? t('overlay.collapse') : t('overlay.chat')}
          onClick={() => setExpanded((v) => !v)}
          pressed={expanded}
        >
          {expanded ? <ChevronUp className="size-4" /> : <MessageCircle className="size-4" />}
          {unread > 0 && !expanded && (
            <span className="absolute -top-0.5 -right-0.5 inline-flex h-[14px] min-w-[14px] items-center justify-center rounded-full bg-[#2b8cff] px-1 text-[9px] font-bold tabular">
              {unread}
            </span>
          )}
        </PillButton>
        <button
          type="button"
          onClick={stop}
          className="ml-0.5 h-8 rounded-full bg-[#ff453a] px-3.5 text-[13px] font-semibold text-white outline-none transition-colors hover:bg-[#ff5a50] active:bg-[#e63d33] focus-visible:ring-2 focus-visible:ring-white/70"
        >
          {many ? t('overlay.stopAll') : t('overlay.stop')}
        </button>
      </motion.div>
      <AnimatePresence>
        {expanded && (
          <motion.div
            initial={{ opacity: 0, y: -8, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -8, scale: 0.98 }}
            transition={{ type: 'spring', stiffness: 460, damping: 36 }}
            className="mt-2 flex min-h-0 w-full flex-1 flex-col overflow-hidden rounded-[18px] material-solid-dark"
            style={{ maxHeight: EXPANDED.height - 64 }}
          >
            <OverlayChat session={primary} messages={chat[primary.sessionId] ?? []} />
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  )
}

function OverlayChat({ session, messages }: { session: HostSession; messages: ChatMessage[] }) {
  const t = useT()
  const [text, setText] = useState('')
  const endRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    endRef.current?.scrollIntoView({ block: 'end' })
  }, [messages.length])
  return (
    <>
      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-3">
        {messages.length === 0 ? (
          <p className="pt-10 text-center text-xs text-white/45">{t('chat.empty')}</p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {messages.map((m, i) => (
              <li key={i} className={cn('flex', m.from === 'me' ? 'justify-end' : 'justify-start')}>
                <span
                  className={cn(
                    'max-w-[340px] rounded-[16px] px-3 py-1.5 text-[13px] leading-[18px] break-words select-text',
                    m.from === 'me' ? 'rounded-br-[6px] bg-[#2b8cff]' : 'rounded-bl-[6px] bg-white/12',
                  )}
                >
                  {m.text}
                </span>
              </li>
            ))}
          </ul>
        )}
        <div ref={endRef} />
      </div>
      <form
        className="flex items-center gap-2 border-t border-white/8 p-2"
        onSubmit={(e) => {
          e.preventDefault()
          const v = text.trim()
          if (!v) return
          void api.hostChat(session.sessionId, v).catch(() => {})
          setText('')
        }}
      >
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          autoFocus
          placeholder={t('chat.placeholder')}
          aria-label={t('chat.placeholder')}
          className="h-[34px] flex-1 rounded-full bg-white/8 px-3.5 text-[13px] text-white outline-none placeholder:text-white/35 focus:bg-white/12 focus-visible:ring-2 focus-visible:ring-[#2b8cff]/60"
        />
        <button
          type="submit"
          aria-label={t('chat.send')}
          disabled={!text.trim()}
          className="inline-flex size-[34px] items-center justify-center rounded-full bg-[#2b8cff] outline-none disabled:opacity-30 focus-visible:ring-2 focus-visible:ring-white/70"
        >
          <Send className="size-4" />
        </button>
      </form>
    </>
  )
}

function PillButton({
  label,
  onClick,
  children,
  pressed,
}: {
  label: string
  onClick: () => void
  children: React.ReactNode
  pressed?: boolean
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={pressed}
      onClick={onClick}
      className={cn(
        'relative inline-flex size-8 items-center justify-center rounded-full text-white/85 outline-none transition-colors hover:bg-white/12 hover:text-white focus-visible:ring-2 focus-visible:ring-white/60',
        pressed && 'bg-white/14 text-white',
      )}
    >
      {children}
    </button>
  )
}
