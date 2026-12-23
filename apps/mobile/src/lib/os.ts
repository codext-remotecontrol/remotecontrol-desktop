import type { Os } from '@/engine/types'
import type { IconName } from '@/ui/icons'

const names: Partial<Record<Os, IconName>> = { macos: 'desktop', windows: 'pc', linux: 'linux' }

export const osIcon = (os: Os | null): IconName => (os && names[os]) || 'display'
