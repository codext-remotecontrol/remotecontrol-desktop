import { ArrowDownCircle, Settings2 } from 'lucide-react'
import { motion, AnimatePresence } from 'motion/react'
import { IconButton, LogoMark, Spinner } from '@/components/common'
import { useT } from '@/lib/store'
import { installUpdate, useUpdater } from '@/lib/updater'
import { isMac } from '@/lib/platform'
import { isTauri } from '@/lib/transport'
import { cn } from '@/lib/utils'

export function Header({ onOpenSettings }: { onOpenSettings: () => void }) {
  const t = useT()
  const phase = useUpdater((s) => s.phase)
  const version = useUpdater((s) => s.version)
  const progress = useUpdater((s) => s.progress)
  const showChip = phase === 'available' || phase === 'downloading' || phase === 'installing'
  const overlayTitleBar = isMac && isTauri
  return (
    <header
      data-tauri-drag-region="deep"
      className={cn('flex h-[52px] shrink-0 items-center gap-3 pr-4', overlayTitleBar ? 'pl-[84px]' : 'pl-5')}
    >
      <div className="flex items-center gap-2">
        <LogoMark className="size-[18px]" />
        <span className="text-sm font-semibold tracking-[-0.01em]">RemoteControl</span>
      </div>
      <div className="flex-1" />
      <AnimatePresence>
        {showChip && version && (
          <motion.button
            key="update"
            type="button"
            initial={{ opacity: 0, scale: 0.94 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.94 }}
            transition={{ type: 'spring', stiffness: 500, damping: 32 }}
            onClick={() => phase === 'available' && void installUpdate()}
            disabled={phase !== 'available'}
            className="relative inline-flex h-[26px] items-center gap-1.5 overflow-hidden rounded-full bg-primary/10 pr-3 pl-2 text-xs font-semibold text-primary outline-none transition-colors hover:bg-primary/15 focus-visible:ring-[3px] focus-visible:ring-ring/60 disabled:cursor-default"
          >
            {phase === 'available' ? <ArrowDownCircle className="size-3.5" /> : <Spinner className="size-3.5" />}
            {phase === 'available' ? t('header.update', { version }) : t('header.updating')}
            {phase === 'downloading' && progress != null && (
              <span className="absolute inset-x-0 bottom-0 h-[2px] bg-primary/20">
                <span
                  className="block h-full bg-primary transition-[width]"
                  style={{ width: `${Math.round(progress * 100)}%` }}
                />
              </span>
            )}
          </motion.button>
        )}
      </AnimatePresence>
      <IconButton label={t('header.settings')} onClick={onOpenSettings} shortcut={isMac ? '⌘,' : 'Ctrl+,'}>
        <Settings2 />
      </IconButton>
    </header>
  )
}
