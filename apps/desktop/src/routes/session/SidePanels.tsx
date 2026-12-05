import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ArrowDown, ArrowUp, FolderOpen, FolderSearch, Lock, Send, Upload, X } from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { Button } from '@/components/ui/button'
import { formatBytes } from '@/lib/format'
import { revealPath } from '@/lib/platform'
import { isTauri } from '@/lib/transport'
import { useApp, useT } from '@/lib/store'
import type { FileTransfer } from '@/lib/types'
import { cn } from '@/lib/utils'
import { useSession } from './store'

export function SidePanel({
  onClose,
  onSendFiles,
  onBrowse,
  onCancelTransfer,
  onChat,
}: {
  onClose: () => void
  onSendFiles: () => void
  onBrowse: () => void
  onCancelTransfer: (id: number) => void
  onChat: (text: string) => void
}) {
  const panel = useSession((s) => s.panel)
  return (
    <AnimatePresence>
      {panel && (
        <motion.aside
          key={panel}
          initial={{ x: 24, opacity: 0 }}
          animate={{ x: 0, opacity: 1 }}
          exit={{ x: 24, opacity: 0 }}
          transition={{ type: 'spring', stiffness: 460, damping: 38 }}
          className="absolute top-[62px] right-2.5 bottom-2.5 z-30 flex w-[320px] flex-col overflow-hidden rounded-[18px] text-white material-dark"
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation()
              onClose()
            }
          }}
        >
          {panel === 'files' ? (
            <FilesPanel onClose={onClose} onSendFiles={onSendFiles} onBrowse={onBrowse} onCancel={onCancelTransfer} />
          ) : (
            <ChatPanel onClose={onClose} onSend={onChat} />
          )}
        </motion.aside>
      )}
    </AnimatePresence>
  )
}

function PanelHeader({ title, onClose }: { title: string; onClose: () => void }) {
  const t = useT()
  return (
    <div className="flex h-12 shrink-0 items-center justify-between border-b border-white/8 pr-2 pl-4">
      <h2 className="truncate text-[13px] font-semibold">{title}</h2>
      <button
        type="button"
        aria-label={t('common.close')}
        onClick={onClose}
        className="inline-flex size-7 items-center justify-center rounded-full text-white/60 outline-none hover:bg-white/10 hover:text-white focus-visible:ring-2 focus-visible:ring-white/60"
      >
        <X className="size-4" />
      </button>
    </div>
  )
}

function FilesPanel({
  onClose,
  onSendFiles,
  onBrowse,
  onCancel,
}: {
  onClose: () => void
  onSendFiles: () => void
  onBrowse: () => void
  onCancel: (id: number) => void
}) {
  const t = useT()
  const transfers = useSession((s) => s.transfers)
  const name = useSession((s) => s.host?.name ?? '')
  const allowed = useSession((s) => s.permissions?.files ?? true)
  const connected = useSession((s) => s.status === 'connected')
  const list = useMemo(() => Object.values(transfers).sort((a, b) => b.id - a.id), [transfers])
  return (
    <>
      <PanelHeader title={t('files.title')} onClose={onClose} />
      <div className="p-3">
        {allowed ? (
          <div className="rounded-[14px] border border-dashed border-white/18 px-4 py-4 text-center">
            <Upload className="mx-auto size-5 text-white/50" />
            <p className="mt-1.5 text-xs leading-[16px] text-white/60">{t('files.emptyHint')}</p>
            <div className="mt-3 flex flex-col gap-1.5">
              <Button size="sm" onClick={onSendFiles} disabled={!connected}>
                {t('files.send')}
              </Button>
              <Button size="sm" variant="secondary" onClick={onBrowse} disabled={!connected}>
                <FolderSearch className="size-3.5" />
                <span className="truncate">{t('files.browse', { name })}</span>
              </Button>
            </div>
          </div>
        ) : (
          <div className="flex items-start gap-2 rounded-[12px] bg-white/6 px-3 py-2.5 text-xs text-white/70">
            <Lock className="mt-px size-3.5 shrink-0" />
            {t('files.noPermission', { name })}
          </div>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
        {list.length === 0 ? (
          <p className="pt-6 text-center text-xs text-white/40">{t('files.empty')}</p>
        ) : (
          <ul className="space-y-1">
            <AnimatePresence initial={false}>
              {list.map((tr) => (
                <motion.li key={tr.id} layout initial={{ opacity: 0, y: -4 }} animate={{ opacity: 1, y: 0 }}>
                  <TransferRow tr={tr} name={name} onCancel={() => onCancel(tr.id)} />
                </motion.li>
              ))}
            </AnimatePresence>
          </ul>
        )}
      </div>
    </>
  )
}

function TransferRow({ tr, name, onCancel }: { tr: FileTransfer; name: string; onCancel: () => void }) {
  const t = useT()
  const locale = useApp((s) => s.locale)
  const pct = tr.size > 0 ? Math.min(100, (tr.transferred / tr.size) * 100) : tr.status === 'done' ? 100 : 0
  const active = tr.status === 'active' || tr.status === 'waiting'
  let detail: ReactNode
  if (tr.status === 'active')
    detail = t('files.of', { done: formatBytes(tr.transferred, locale), total: formatBytes(tr.size, locale) })
  else if (tr.status === 'waiting') detail = t('files.waiting')
  else if (tr.status === 'done') detail = `${formatBytes(tr.size, locale)} · ${t('files.done')}`
  else if (tr.status === 'failed') detail = tr.error ? `${t('files.failed')}: ${tr.error}` : t('files.failed')
  else detail = t('files.cancelled')
  return (
    <div className="group flex items-center gap-3 rounded-[12px] px-2 py-2 hover:bg-white/5">
      <span
        className={cn(
          'inline-flex size-8 shrink-0 items-center justify-center rounded-[9px]',
          tr.status === 'failed'
            ? 'bg-[#ff453a]/15 text-[#ff6961]'
            : tr.status === 'done'
              ? 'bg-[#30d158]/15 text-[#6ee391]'
              : 'bg-white/8 text-white/75',
        )}
      >
        {tr.direction === 'upload' ? <ArrowUp className="size-4" /> : <ArrowDown className="size-4" />}
      </span>
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13px] font-medium">{tr.name}</div>
        <div className="truncate text-[11px] text-white/50 tabular">
          {tr.direction === 'upload' ? t('files.upload', { name }) : t('files.download', { name })} · {detail}
        </div>
        {active && (
          <div
            className="mt-1.5 h-[3px] overflow-hidden rounded-full bg-white/10"
            role="progressbar"
            aria-valuenow={Math.round(pct)}
            aria-valuemin={0}
            aria-valuemax={100}
          >
            <div
              className="h-full rounded-full bg-[#2b8cff] transition-[width] duration-200"
              style={{ width: `${pct}%` }}
            />
          </div>
        )}
      </div>
      {active ? (
        <button
          type="button"
          aria-label={t('files.cancel')}
          onClick={onCancel}
          className="inline-flex size-6 shrink-0 items-center justify-center rounded-full bg-white/8 text-white/70 outline-none hover:bg-white/15 hover:text-white focus-visible:ring-2 focus-visible:ring-white/60"
        >
          <X className="size-3.5" />
        </button>
      ) : tr.status === 'done' && tr.direction === 'download' && tr.path && isTauri ? (
        <button
          type="button"
          aria-label={t('files.show')}
          onClick={() => void revealPath(tr.path!)}
          className="inline-flex size-6 shrink-0 items-center justify-center rounded-full text-white/60 opacity-0 outline-none group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-white/60"
        >
          <FolderOpen className="size-3.5" />
        </button>
      ) : null}
    </div>
  )
}

function ChatPanel({ onClose, onSend }: { onClose: () => void; onSend: (text: string) => void }) {
  const t = useT()
  const chat = useSession((s) => s.chat)
  const name = useSession((s) => s.host?.name ?? '')
  const connected = useSession((s) => s.status === 'connected')
  const [text, setText] = useState('')
  const endRef = useRef<HTMLDivElement>(null)
  const locale = useApp((s) => s.locale)
  useEffect(() => {
    useSession.setState({ unread: 0 })
  }, [chat.length])
  useEffect(() => {
    endRef.current?.scrollIntoView({ block: 'end' })
  }, [chat.length])
  const time = (ts: number) => new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' }).format(ts)
  return (
    <>
      <PanelHeader title={t('chat.title', { name })} onClose={onClose} />
      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-3" aria-live="polite">
        {chat.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center text-center">
            <Lock className="size-4 text-white/35" />
            <p className="mt-2 max-w-[200px] text-xs text-white/45">{t('chat.empty')}</p>
          </div>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {chat.map((m, i) => {
              const prev = chat[i - 1]
              const grouped = prev && prev.from === m.from && m.ts - prev.ts < 60_000
              return (
                <li
                  key={i}
                  className={cn(
                    'flex flex-col',
                    m.from === 'me' ? 'items-end' : 'items-start',
                    !grouped && i > 0 && 'mt-2',
                  )}
                >
                  {!grouped && <span className="mb-1 px-1 text-[10px] text-white/35 tabular">{time(m.ts)}</span>}
                  <span
                    className={cn(
                      'max-w-[240px] rounded-[16px] px-3 py-1.5 text-[13px] leading-[18px] break-words whitespace-pre-wrap select-text',
                      m.from === 'me'
                        ? 'rounded-br-[6px] bg-[#2b8cff] text-white'
                        : 'rounded-bl-[6px] bg-white/12 text-white',
                    )}
                  >
                    {m.text}
                  </span>
                </li>
              )
            })}
          </ul>
        )}
        <div ref={endRef} />
      </div>
      <form
        className="flex items-end gap-2 border-t border-white/8 p-2.5"
        onSubmit={(e) => {
          e.preventDefault()
          const v = text.trim()
          if (!v) return
          onSend(v)
          setText('')
        }}
      >
        <textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              e.currentTarget.form?.requestSubmit()
            }
          }}
          rows={1}
          autoFocus
          disabled={!connected}
          placeholder={t('chat.placeholder')}
          aria-label={t('chat.placeholder')}
          className="max-h-28 min-h-[34px] flex-1 resize-none rounded-[17px] bg-white/8 px-3.5 py-[7px] text-[13px] leading-[20px] text-white outline-none placeholder:text-white/35 focus:bg-white/12 focus-visible:ring-2 focus-visible:ring-[#2b8cff]/60"
        />
        <button
          type="submit"
          aria-label={t('chat.send')}
          disabled={!text.trim() || !connected}
          className="inline-flex size-[34px] shrink-0 items-center justify-center rounded-full bg-[#2b8cff] text-white outline-none transition-opacity disabled:opacity-30 focus-visible:ring-2 focus-visible:ring-white/70"
        >
          <Send className="size-4" />
        </button>
      </form>
    </>
  )
}
