import * as React from 'react'
import { cn } from '@/lib/utils'

function Input({ className, type, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      type={type}
      data-slot="input"
      spellCheck={false}
      autoCorrect="off"
      autoCapitalize="off"
      className={cn(
        'h-[30px] w-full min-w-0 rounded-[7px] bg-card px-2.5 text-sm text-foreground shadow-[0_0_0_1px_var(--input)] transition-[box-shadow] duration-150 outline-none placeholder:text-tertiary disabled:pointer-events-none disabled:opacity-50 dark:bg-fill',
        'focus-visible:shadow-[0_0_0_1px_var(--primary),0_0_0_4px_var(--ring)]',
        'aria-invalid:shadow-[0_0_0_1px_var(--destructive)] aria-invalid:focus-visible:shadow-[0_0_0_1px_var(--destructive),0_0_0_4px_color-mix(in_srgb,var(--destructive)_30%,transparent)]',
        className,
      )}
      {...props}
    />
  )
}

export { Input }
