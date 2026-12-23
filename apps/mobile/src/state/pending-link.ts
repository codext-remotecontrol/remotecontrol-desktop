import { create } from 'zustand'

import type { ConnectTarget } from '@/lib/links'

/** A link opened from outside waits here for the connect sheet, so its password never becomes part of a route. */
export const usePendingLink = create<{ target: ConnectTarget | null }>(() => ({ target: null }))
