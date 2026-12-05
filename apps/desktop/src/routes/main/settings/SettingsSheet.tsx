import { useEffect, useState } from 'react'
import { Dialog as DialogPrimitive } from 'radix-ui'
import { Info, Lock, Network, ShieldCheck, SlidersHorizontal, X } from 'lucide-react'
import { useApp, useT } from '@/lib/store'
import { cn } from '@/lib/utils'
import { GeneralSection } from './GeneralSection'
import { SecuritySection } from './SecuritySection'
import { ConnectionSection } from './ConnectionSection'
import { AboutSection } from './AboutSection'

export type SettingsTab = 'general' | 'security' | 'connection' | 'about'

const TABS: {
  id: SettingsTab
  icon: typeof Info
  label: 'settings.general' | 'settings.security' | 'settings.connection' | 'settings.about'
}[] = [
  { id: 'general', icon: SlidersHorizontal, label: 'settings.general' },
  { id: 'security', icon: ShieldCheck, label: 'settings.security' },
  { id: 'connection', icon: Network, label: 'settings.connection' },
  { id: 'about', icon: Info, label: 'settings.about' },
]

export function SettingsSheet({
  open,
  onOpenChange,
  initialTab = 'general',
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  initialTab?: SettingsTab
}) {
  const t = useT()
  const [tab, setTab] = useState<SettingsTab>(initialTab)
  const locked = useApp((s) => (s.state?.hostSessions.length ?? 0) > 0)
  useEffect(() => {
    if (open) setTab(initialTab)
  }, [open, initialTab])

  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-black/20 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:animate-in data-[state=open]:fade-in-0 dark:bg-black/40" />
        <DialogPrimitive.Content
          aria-describedby={undefined}
          onOpenAutoFocus={(e) => {
            e.preventDefault()
            ;(e.currentTarget as HTMLElement | null)?.focus()
          }}
          className="fixed top-1/2 left-1/2 z-40 flex h-[min(540px,calc(100vh-48px))] w-[min(740px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 overflow-hidden rounded-[14px] bg-background elevated outline-none duration-200 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-[0.98] data-[state=open]:animate-in data-[state=open]:fade-in-0 data-[state=open]:zoom-in-[0.98]"
        >
          <nav
            aria-label={t('settings.title')}
            className="flex w-[188px] shrink-0 flex-col border-r border-separator bg-fill px-2.5 pt-4 pb-3"
          >
            <DialogPrimitive.Title className="px-2 pb-3 text-base font-semibold">
              {t('settings.title')}
            </DialogPrimitive.Title>
            <div role="tablist" aria-orientation="vertical" className="flex flex-col gap-0.5">
              {TABS.map(({ id, icon: Icon, label }) => (
                <button
                  key={id}
                  role="tab"
                  type="button"
                  id={`settings-tab-${id}`}
                  aria-selected={tab === id}
                  aria-controls={`settings-panel-${id}`}
                  onClick={() => setTab(id)}
                  onKeyDown={(e) => {
                    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
                    e.preventDefault()
                    const i = TABS.findIndex((x) => x.id === tab)
                    const next = TABS[(i + (e.key === 'ArrowDown' ? 1 : TABS.length - 1)) % TABS.length]
                    setTab(next.id)
                    document.getElementById(`settings-tab-${next.id}`)?.focus()
                  }}
                  tabIndex={tab === id ? 0 : -1}
                  className={cn(
                    'flex h-8 items-center gap-2.5 rounded-[7px] px-2 text-left text-sm outline-none transition-colors focus-visible:ring-[3px] focus-visible:ring-ring/60',
                    tab === id ? 'bg-fill-strong font-medium text-foreground' : 'text-foreground/80 hover:bg-accent',
                  )}
                >
                  <Icon
                    className={cn('size-4', tab === id ? 'text-primary' : 'text-muted-foreground')}
                    strokeWidth={1.75}
                  />
                  {t(label)}
                </button>
              ))}
            </div>
          </nav>
          <div
            role="tabpanel"
            id={`settings-panel-${tab}`}
            aria-labelledby={`settings-tab-${tab}`}
            className="relative min-w-0 flex-1 overflow-y-auto px-6 pt-4 pb-2"
          >
            {locked && tab !== 'about' && (
              <div
                role="status"
                className="mb-4 flex items-start gap-2 rounded-[10px] bg-warning/12 px-3 py-2 text-xs leading-[16px] text-foreground"
              >
                <Lock className="mt-px size-3.5 shrink-0 text-warning" />
                {t('settings.locked')}
              </div>
            )}
            {tab !== 'about' && (
              <h2 className="pb-4 text-[17px] leading-[22px] font-semibold">
                {t(TABS.find((x) => x.id === tab)!.label)}
              </h2>
            )}
            {tab === 'general' && <GeneralSection />}
            {tab === 'security' && <SecuritySection />}
            {tab === 'connection' && <ConnectionSection />}
            {tab === 'about' && <AboutSection />}
          </div>
          <DialogPrimitive.Close
            aria-label={t('common.close')}
            className="absolute top-3 right-3 inline-flex size-6 items-center justify-center rounded-full text-muted-foreground outline-none transition-colors hover:bg-fill-strong hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/60"
          >
            <X className="size-3.5" strokeWidth={2.25} />
          </DialogPrimitive.Close>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}
