import * as React from 'react'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'
import { Slot } from 'radix-ui'

const buttonVariants = cva(
  "inline-flex shrink-0 select-none items-center justify-center gap-1.5 rounded-[7px] text-sm font-medium whitespace-nowrap transition-[background-color,color,box-shadow,opacity] duration-150 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/60 disabled:pointer-events-none disabled:opacity-45 aria-invalid:ring-destructive/25 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        default: 'bg-primary text-primary-foreground hover:bg-primary/90 active:bg-primary/80',
        destructive: 'bg-destructive text-white hover:bg-destructive/90 active:bg-destructive/80 focus-visible:ring-destructive/30',
        outline: 'bg-card text-foreground shadow-[0_0_0_1px_var(--input)] hover:bg-accent active:bg-fill-strong',
        secondary: 'bg-secondary text-secondary-foreground hover:bg-fill-strong active:bg-fill-strong/80',
        tinted: 'bg-primary/10 text-primary hover:bg-primary/15 active:bg-primary/20',
        ghost: 'text-foreground hover:bg-accent active:bg-fill-strong',
        quiet: 'text-muted-foreground hover:bg-accent hover:text-foreground active:bg-fill-strong',
        link: 'text-primary underline-offset-4 hover:underline',
      },
      size: {
        default: 'h-[30px] px-3.5',
        xs: "h-6 gap-1 rounded-[6px] px-2 text-xs [&_svg:not([class*='size-'])]:size-3.5",
        sm: 'h-[26px] gap-1 rounded-[6px] px-2.5',
        lg: 'h-9 rounded-[8px] px-4 text-base',
        xl: 'h-11 rounded-[10px] px-5 text-base font-semibold',
        icon: 'size-[30px]',
        'icon-xs': "size-6 rounded-[6px] [&_svg:not([class*='size-'])]:size-3.5",
        'icon-sm': 'size-7 rounded-[6px]',
        'icon-lg': 'size-9',
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'default',
    },
  },
)

function Button({
  className,
  variant = 'default',
  size = 'default',
  asChild = false,
  ...props
}: React.ComponentProps<'button'> &
  VariantProps<typeof buttonVariants> & {
    asChild?: boolean
  }) {
  const Comp = asChild ? Slot.Root : 'button'

  return (
    <Comp
      data-slot="button"
      data-variant={variant}
      data-size={size}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  )
}

export { Button, buttonVariants }
