import type { ReactNode } from 'react'
import { Info, TriangleAlert } from 'lucide-react'
import { cn } from '@/lib/utils'

export function Group({
  title,
  footer,
  children,
  className,
}: {
  title?: ReactNode
  footer?: ReactNode
  children: ReactNode
  className?: string
}) {
  return (
    <div className={cn('mb-5', className)}>
      {title && <h3 className="px-1 pb-1.5 text-xs font-semibold text-muted-foreground">{title}</h3>}
      <div className="rounded-[10px] bg-card hairline [&>*+*]:border-t [&>*+*]:border-separator">{children}</div>
      {footer && <p className="px-1 pt-1.5 text-xs leading-[16px] text-muted-foreground">{footer}</p>}
    </div>
  )
}

/** Something to know, below the hint of a row. */
export function RowNote({ tone, children }: { tone: 'info' | 'warning'; children: ReactNode }) {
  const Icon = tone === 'warning' ? TriangleAlert : Info
  return (
    <span className="mt-1.5 flex gap-1.5">
      <Icon
        className={cn('mt-px size-3.5 shrink-0', tone === 'warning' && 'text-warning')}
        strokeWidth={1.75}
        aria-hidden
      />
      {children}
    </span>
  )
}

export function Row({
  label,
  hint,
  children,
  htmlFor,
  className,
  stacked,
}: {
  label: ReactNode
  hint?: ReactNode
  children?: ReactNode
  htmlFor?: string
  className?: string
  stacked?: boolean
}) {
  return (
    <div
      className={cn(
        'flex gap-4 px-3.5 py-2.5',
        stacked ? 'flex-col items-stretch gap-2' : 'min-h-[44px] items-center',
        className,
      )}
    >
      <div className="min-w-0 flex-1">
        <label htmlFor={htmlFor} className="block text-sm">
          {label}
        </label>
        {hint && <p className="mt-0.5 text-xs leading-[16px] text-muted-foreground">{hint}</p>}
      </div>
      {children && <div className={cn('flex shrink-0 items-center gap-2', stacked && 'w-full')}>{children}</div>}
    </div>
  )
}
