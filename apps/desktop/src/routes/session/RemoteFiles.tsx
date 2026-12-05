import { useEffect, useRef, useState } from 'react'
import { Dialog as DialogPrimitive } from 'radix-ui'
import { ChevronLeft, ChevronRight, Download, File, FileText, Folder, Home, Image, X } from 'lucide-react'
import { Spinner } from '@/components/common'
import { formatBytes, formatDateTime } from '@/lib/format'
import { useApp, useT } from '@/lib/store'
import type { DirEntry } from '@/lib/types'
import { cn } from '@/lib/utils'
import { useSession } from './store'

let reqCounter = 1

function iconFor(e: DirEntry) {
  if (e.isDir) return Folder
  const ext = e.name.split('.').pop()?.toLowerCase() ?? ''
  if (['png', 'jpg', 'jpeg', 'gif', 'heic', 'webp'].includes(ext)) return Image
  if (['txt', 'md', 'pdf', 'doc', 'docx', 'rtf'].includes(ext)) return FileText
  return File
}

function join(dir: string, name: string) {
  const sep = dir.includes('\\') && !dir.includes('/') ? '\\' : '/'
  return dir.endsWith(sep) ? dir + name : dir + sep + name
}

function crumbs(path: string): { label: string; path: string }[] {
  const sep = path.includes('\\') && !path.includes('/') ? '\\' : '/'
  const parts = path.split(sep).filter(Boolean)
  const out: { label: string; path: string }[] = []
  let acc = path.startsWith(sep) ? '' : ''
  for (const p of parts) {
    acc = acc ? `${acc}${sep}${p}` : path.startsWith(sep) ? `${sep}${p}` : p
    out.push({ label: p, path: acc })
  }
  return out
}

export function RemoteFiles({
  open,
  onOpenChange,
  list,
  fetchFile,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  list: (req: number, path: string) => void
  fetchFile: (path: string) => void
}) {
  const t = useT()
  const locale = useApp((s) => s.locale)
  const name = useSession((s) => s.host?.name ?? '')
  const listing = useSession((s) => s.listing)
  const [req, setReq] = useState(0)
  const [home, setHome] = useState<string | null>(null)
  const [history, setHistory] = useState<string[]>([])
  const [selected, setSelected] = useState<string | null>(null)
  const listRef = useRef<HTMLDivElement>(null)

  const go = (path: string, push = true) => {
    const r = reqCounter++
    setReq(r)
    setSelected(null)
    if (push && listing && listing.req === req) setHistory((h) => [...h, listing.path])
    list(r, path)
  }

  useEffect(() => {
    if (open) {
      setHistory([])
      setHome(null)
      go('', false)
    }
  }, [open])

  const current = listing && listing.req === req ? listing : null
  const loading = !current
  useEffect(() => {
    if (current && home === null && !current.error) setHome(current.path)
  }, [current, home])

  const entries = current
    ? [...current.entries].sort((a, b) => (a.isDir !== b.isDir ? (a.isDir ? -1 : 1) : a.name.localeCompare(b.name)))
    : []

  const activate = (e: DirEntry) => {
    if (!current) return
    if (e.isDir) go(join(current.path, e.name))
    else fetchFile(join(current.path, e.name))
  }

  const back = () => {
    const prev = history[history.length - 1]
    if (prev == null) return
    setHistory((h) => h.slice(0, -1))
    go(prev, false)
  }

  const onKeyDown = (ev: React.KeyboardEvent) => {
    if (!entries.length) return
    const i = entries.findIndex((e) => e.name === selected)
    if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
      ev.preventDefault()
      const next = entries[Math.max(0, Math.min(entries.length - 1, i + (ev.key === 'ArrowDown' ? 1 : -1)))]
      setSelected(next.name)
      listRef.current?.querySelector(`[data-name="${CSS.escape(next.name)}"]`)?.scrollIntoView({ block: 'nearest' })
    } else if (ev.key === 'Enter' && i >= 0) {
      ev.preventDefault()
      activate(entries[i])
    } else if ((ev.key === 'Backspace' || (ev.key === 'ArrowLeft' && (ev.metaKey || ev.altKey))) && history.length) {
      ev.preventDefault()
      back()
    }
  }

  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-black/40 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:animate-in data-[state=open]:fade-in-0" />
        <DialogPrimitive.Content
          aria-describedby={undefined}
          onKeyDown={onKeyDown}
          className="fixed top-1/2 left-1/2 z-40 flex h-[min(480px,calc(100vh-64px))] w-[min(680px,calc(100vw-48px))] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-[18px] bg-[#232326] text-white shadow-[0_0_0_1px_rgb(255_255_255/0.09),0_24px_60px_rgb(0_0_0/0.5)] outline-none data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-[0.98] data-[state=open]:animate-in data-[state=open]:fade-in-0 data-[state=open]:zoom-in-[0.98]"
        >
          <div className="flex h-12 shrink-0 items-center gap-1 border-b border-white/8 pr-2 pl-2">
            <button
              type="button"
              aria-label={t('remote.back')}
              onClick={back}
              disabled={!history.length}
              className="inline-flex size-7 items-center justify-center rounded-[8px] text-white/70 outline-none hover:bg-white/10 disabled:opacity-30 focus-visible:ring-2 focus-visible:ring-white/60"
            >
              <ChevronLeft className="size-4" />
            </button>
            <DialogPrimitive.Title className="sr-only">{t('remote.title', { name })}</DialogPrimitive.Title>
            <nav
              aria-label={t('remote.title', { name })}
              className="flex min-w-0 flex-1 items-center gap-0.5 overflow-hidden text-[13px]"
            >
              <button
                type="button"
                onClick={() => home && go(home)}
                className="inline-flex shrink-0 items-center gap-1.5 rounded-[7px] px-2 py-1 font-medium text-white/80 outline-none hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-white/60"
              >
                <Home className="size-3.5" />
                {name}
              </button>
              {current &&
                home &&
                crumbs(current.path)
                  .filter((c) => c.path.length > home.length)
                  .map((c) => (
                    <span key={c.path} className="flex min-w-0 items-center gap-0.5">
                      <ChevronRight className="size-3.5 shrink-0 text-white/30" />
                      <button
                        type="button"
                        onClick={() => go(c.path)}
                        className="truncate rounded-[7px] px-2 py-1 text-white/80 outline-none last:font-medium hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-white/60"
                      >
                        {c.label}
                      </button>
                    </span>
                  ))}
            </nav>
            <DialogPrimitive.Close
              aria-label={t('common.close')}
              className="inline-flex size-7 items-center justify-center rounded-full text-white/60 outline-none hover:bg-white/10 hover:text-white focus-visible:ring-2 focus-visible:ring-white/60"
            >
              <X className="size-4" />
            </DialogPrimitive.Close>
          </div>
          <div className="grid shrink-0 grid-cols-[minmax(0,1fr)_96px_150px_40px] gap-2 border-b border-white/6 px-4 py-1.5 text-[11px] font-medium text-white/40">
            <span>{t('remote.name')}</span>
            <span className="text-right">{t('remote.size')}</span>
            <span>{t('remote.modified')}</span>
            <span />
          </div>
          <div
            ref={listRef}
            className="min-h-0 flex-1 overflow-y-auto px-1.5 py-1"
            role="listbox"
            aria-label={t('remote.title', { name })}
            tabIndex={0}
          >
            {loading && (
              <div className="flex h-full items-center justify-center gap-2 text-xs text-white/50">
                <Spinner className="size-3.5" />
                {t('remote.loading')}
              </div>
            )}
            {current?.error && (
              <div className="flex h-full flex-col items-center justify-center text-center">
                <p className="text-sm font-medium">{t('remote.error')}</p>
                <p className="mt-1 text-xs text-white/50">{current.error}</p>
              </div>
            )}
            {current && !current.error && entries.length === 0 && (
              <div className="flex h-full items-center justify-center text-xs text-white/45">{t('remote.empty')}</div>
            )}
            {current &&
              !current.error &&
              entries.map((e) => {
                const Icon = iconFor(e)
                const sel = selected === e.name
                return (
                  <div
                    key={e.name}
                    data-name={e.name}
                    role="option"
                    aria-selected={sel}
                    onClick={() => setSelected(e.name)}
                    onDoubleClick={() => activate(e)}
                    className={cn(
                      'group grid h-9 grid-cols-[minmax(0,1fr)_96px_150px_40px] items-center gap-2 rounded-[8px] px-2.5 text-[13px]',
                      sel ? 'bg-[#2b8cff] text-white' : 'hover:bg-white/5',
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2.5">
                      <Icon
                        className={cn(
                          'size-4 shrink-0',
                          e.isDir ? (sel ? 'text-white' : 'text-[#64b5ff]') : sel ? 'text-white' : 'text-white/55',
                        )}
                      />
                      <span className="truncate">{e.name}</span>
                    </span>
                    <span className={cn('text-right text-xs tabular', sel ? 'text-white/85' : 'text-white/45')}>
                      {e.isDir ? '' : formatBytes(e.size, locale)}
                    </span>
                    <span className={cn('truncate text-xs', sel ? 'text-white/85' : 'text-white/45')}>
                      {formatDateTime(e.modified, locale)}
                    </span>
                    <span className="flex justify-end">
                      {!e.isDir && (
                        <button
                          type="button"
                          aria-label={`${t('remote.download')} ${e.name}`}
                          onClick={(ev) => {
                            ev.stopPropagation()
                            activate(e)
                          }}
                          className={cn(
                            'inline-flex size-7 items-center justify-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-white/60',
                            sel
                              ? 'text-white hover:bg-white/20'
                              : 'text-white/60 opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100',
                          )}
                        >
                          <Download className="size-3.5" />
                        </button>
                      )}
                    </span>
                  </div>
                )
              })}
          </div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}
