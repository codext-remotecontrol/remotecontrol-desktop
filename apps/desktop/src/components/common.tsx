import * as React from 'react'
import { Check, Command, Copy, Globe, LayoutGrid, Monitor, Terminal } from 'lucide-react'
import { ToggleGroup as ToggleGroupPrimitive } from 'radix-ui'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import type { Os } from '@/lib/types'
import { api } from '@/lib/api'
import { toast } from './toast'

export function OsGlyph({ os, className }: { os: Os | null | undefined; className?: string }) {
  const props = { className: cn('size-4', className), strokeWidth: 1.75, 'aria-hidden': true }
  switch (os) {
    case 'macos':
      return <Command {...props} />
    case 'windows':
      return <LayoutGrid {...props} />
    case 'linux':
      return <Terminal {...props} />
    case 'web':
      return <Globe {...props} />
    default:
      return <Monitor {...props} />
  }
}

export function DeviceTile({
  os,
  online,
  size = 'md',
  className,
}: {
  os: Os | null | undefined
  online?: boolean | null
  size?: 'sm' | 'md' | 'lg' | 'xl'
  className?: string
}) {
  const box = {
    sm: 'size-7 rounded-[8px]',
    md: 'size-9 rounded-[10px]',
    lg: 'size-11 rounded-[12px]',
    xl: 'size-16 rounded-[18px]',
  }[size]
  const icon = { sm: 'size-3.5', md: 'size-[18px]', lg: 'size-5', xl: 'size-7' }[size]
  return (
    <span
      className={cn(
        'relative inline-flex shrink-0 items-center justify-center bg-fill-strong text-foreground/80',
        box,
        className,
      )}
    >
      <OsGlyph os={os} className={icon} />
      {online != null && (
        <span
          className={cn(
            'absolute -right-0.5 -bottom-0.5 size-[11px] rounded-full ring-[2.5px] ring-card transition-colors',
            online ? 'bg-success' : 'bg-tertiary',
          )}
        />
      )}
    </span>
  )
}

export type DotTone = 'online' | 'connecting' | 'offline' | 'error' | 'warning'

export function StatusDot({ tone, className }: { tone: DotTone; className?: string }) {
  const color = {
    online: 'bg-success',
    connecting: 'bg-warning',
    offline: 'bg-tertiary',
    error: 'bg-destructive',
    warning: 'bg-warning',
  }[tone]
  return (
    <span className={cn('relative inline-flex size-2 shrink-0', className)} aria-hidden>
      {tone === 'connecting' && (
        <span
          className={cn('absolute inset-0 rounded-full', color)}
          style={{ animation: 'rc-pulse-ring 1.4s ease-out infinite' }}
        />
      )}
      <span className={cn('relative inline-flex size-2 rounded-full', color)} />
    </span>
  )
}

export async function copyToClipboard(text: string, message?: string) {
  try {
    await api.copyText(text)
  } catch {
    await navigator.clipboard?.writeText(text).catch(() => {})
  }
  if (message) toast(message)
}

export function IconButton({
  label,
  children,
  side = 'bottom',
  className,
  variant = 'quiet',
  size = 'icon-sm',
  shortcut,
  ...props
}: React.ComponentProps<typeof Button> & {
  label: string
  side?: 'top' | 'bottom' | 'left' | 'right'
  shortcut?: string
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant={variant} size={size} aria-label={label} className={className} {...props}>
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent side={side}>
        {label}
        {shortcut && <Kbd className="ml-1.5">{shortcut}</Kbd>}
      </TooltipContent>
    </Tooltip>
  )
}

export function CopyIconButton({ text, label, copiedMessage }: { text: string; label: string; copiedMessage: string }) {
  const [done, setDone] = React.useState(false)
  React.useEffect(() => {
    if (!done) return
    const id = setTimeout(() => setDone(false), 1400)
    return () => clearTimeout(id)
  }, [done])
  return (
    <IconButton
      label={label}
      onClick={() => {
        void copyToClipboard(text, copiedMessage)
        setDone(true)
      }}
    >
      {done ? <Check className="text-success" /> : <Copy />}
    </IconButton>
  )
}

export function Kbd({ children, className }: { children: React.ReactNode; className?: string }) {
  return (
    <kbd
      className={cn(
        'inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-[5px] bg-fill-strong px-1 font-sans text-[11px] font-medium text-current/80 tabular',
        className,
      )}
    >
      {children}
    </kbd>
  )
}

export function Spinner({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 16 16" className={cn('size-4 animate-spin', className)} aria-hidden>
      <circle cx="8" cy="8" r="6.25" fill="none" stroke="currentColor" strokeOpacity="0.2" strokeWidth="1.75" />
      <path
        d="M14.25 8A6.25 6.25 0 0 0 8 1.75"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
      />
    </svg>
  )
}

export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
  className,
  size = 'md',
  disabled,
}: {
  value: T
  disabled?: boolean
  onChange: (v: T) => void
  options: { value: T; label: React.ReactNode; title?: string }[]
  label: string
  className?: string
  size?: 'sm' | 'md'
}) {
  return (
    <ToggleGroupPrimitive.Root
      type="single"
      value={value}
      onValueChange={(v) => v && onChange(v as T)}
      aria-label={label}
      disabled={disabled}
      className={cn(
        'inline-flex items-center rounded-[8px] bg-fill-strong p-[2px] data-[disabled]:opacity-50',
        className,
      )}
    >
      {options.map((o) => (
        <ToggleGroupPrimitive.Item
          key={o.value}
          value={o.value}
          title={o.title}
          className={cn(
            'relative flex-1 rounded-[6px] px-3 text-center font-medium whitespace-nowrap text-foreground/75 transition-[background-color,color,box-shadow] duration-150 outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/60 data-[state=on]:bg-card data-[state=on]:text-foreground data-[state=on]:shadow-[0_1px_2px_rgb(0_0_0/0.12),0_0_0_0.5px_rgb(0_0_0/0.06)] dark:data-[state=on]:bg-white/18',
            size === 'sm' ? 'h-[22px] text-xs' : 'h-[26px] text-sm',
          )}
        >
          {o.label}
        </ToggleGroupPrimitive.Item>
      ))}
    </ToggleGroupPrimitive.Root>
  )
}

export function LogoMark({ className }: { className?: string }) {
  const id = React.useId()
  return (
    <svg viewBox="100 100 824 824" className={cn('size-5', className)} aria-hidden>
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#2E8CFF" />
          <stop offset="1" stopColor="#0A5BDB" />
        </linearGradient>
      </defs>
      <rect x="100" y="100" width="824" height="824" rx="186" fill={`url(#${id})`} />
      <rect x="226" y="246" width="572" height="408" rx="70" fill="#fff" />
      <path
        d="M420 320 V716 L518 623 L584 768 L656 736 L590 593 H726 Z"
        fill="#0A62E6"
        stroke="#fff"
        strokeWidth="34"
        strokeLinejoin="round"
      />
    </svg>
  )
}

export function SectionLabel({ children, className }: { children: React.ReactNode; className?: string }) {
  return <h2 className={cn('px-1 pb-1.5 text-xs font-semibold text-muted-foreground', className)}>{children}</h2>
}
