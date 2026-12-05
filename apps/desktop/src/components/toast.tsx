import { AnimatePresence, motion } from 'motion/react'
import { create } from 'zustand'
import { cn } from '@/lib/utils'

type Toast = { id: number; text: string; tone: 'default' | 'error' }

const useToasts = create<{ items: Toast[] }>(() => ({ items: [] }))
let nextId = 1

export function toast(text: string, tone: Toast['tone'] = 'default') {
  const id = nextId++
  useToasts.setState((s) => ({ items: [...s.items.filter((t) => t.text !== text), { id, text, tone }].slice(-3) }))
  setTimeout(
    () => useToasts.setState((s) => ({ items: s.items.filter((t) => t.id !== id) })),
    tone === 'error' ? 4500 : 1800,
  )
}

export function Toaster({ className }: { className?: string }) {
  const items = useToasts((s) => s.items)
  return (
    <div
      aria-live="polite"
      className={cn('pointer-events-none fixed inset-x-0 bottom-5 z-[100] flex flex-col items-center gap-2', className)}
    >
      <AnimatePresence initial={false}>
        {items.map((t) => (
          <motion.div
            key={t.id}
            layout
            initial={{ opacity: 0, y: 8, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 4, scale: 0.98 }}
            transition={{ type: 'spring', stiffness: 520, damping: 34 }}
            className={cn(
              'rounded-full px-3.5 py-1.5 text-sm font-medium text-white material-solid-dark',
              t.tone === 'error' && 'text-[#ffb4ae]',
            )}
          >
            {t.text}
          </motion.div>
        ))}
      </AnimatePresence>
    </div>
  )
}
