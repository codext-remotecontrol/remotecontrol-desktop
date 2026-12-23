import { create } from 'zustand'

import { settings } from './settings'

/** Locked until the owner proves it is them; nothing may reach a computer before that. */
export const useLock = create(() => ({ locked: settings().appLock }))
