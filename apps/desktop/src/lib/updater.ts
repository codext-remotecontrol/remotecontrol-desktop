import { create } from 'zustand'
import { isTauri } from './transport'
import { useApp } from './store'

type Phase = 'idle' | 'checking' | 'available' | 'up-to-date' | 'downloading' | 'installing' | 'error'

type PendingUpdate = {
  version: string
  notes?: string
  download: (onProgress: (fraction: number | null) => void) => Promise<void>
  install: () => Promise<void>
}

type UpdaterState = {
  phase: Phase
  version: string | null
  progress: number | null
  error: string | null
  lastChecked: number | null
}

export const useUpdater = create<UpdaterState>(() => ({
  phase: 'idle',
  version: null,
  progress: null,
  error: null,
  lastChecked: null,
}))

let pending: PendingUpdate | null = null
let downloaded = false
let timer: ReturnType<typeof setInterval> | null = null

async function fetchUpdate(): Promise<PendingUpdate | null> {
  if (!isTauri) {
    const wants = new URLSearchParams(window.location.search).get('mock')?.split(',').includes('update')
    if (!wants) return null
    return {
      version: '2.0.1',
      download: async (onProgress) => {
        for (let i = 0; i <= 10; i++) {
          onProgress(i / 10)
          await new Promise((r) => setTimeout(r, 120))
        }
      },
      install: async () => {},
    }
  }
  const { check } = await import('@tauri-apps/plugin-updater')
  const update = await check({ timeout: 30_000 })
  if (!update) return null
  return {
    version: update.version,
    notes: update.body,
    download: async (onProgress) => {
      let total = 0
      let done = 0
      await update.download((e) => {
        if (e.event === 'Started') total = e.data.contentLength ?? 0
        else if (e.event === 'Progress') {
          done += e.data.chunkLength
          onProgress(total > 0 ? done / total : null)
        } else if (e.event === 'Finished') onProgress(1)
      })
    },
    install: () => update.install(),
  }
}

function busy(): boolean {
  const s = useApp.getState().state
  return !!s && (s.hostSessions.length > 0 || s.viewerSessions.length > 0)
}

export async function checkForUpdates(opts: { silent?: boolean } = {}): Promise<void> {
  const st = useUpdater.getState()
  if (st.phase === 'checking' || st.phase === 'downloading' || st.phase === 'installing') return
  useUpdater.setState({ phase: 'checking', error: null })
  try {
    const u = await fetchUpdate()
    if (!u) {
      pending = null
      downloaded = false
      useUpdater.setState({ phase: 'up-to-date', version: null, lastChecked: Date.now() })
      return
    }
    if (u.version !== pending?.version) {
      pending = u
      downloaded = false
    }
    useUpdater.setState({ phase: 'available', version: u.version, lastChecked: Date.now() })
    const settings = useApp.getState().settings
    if (opts.silent && settings?.autoUpdate && !busy()) await installUpdate({ onlyWhenIdle: true })
  } catch (e) {
    useUpdater.setState({
      phase: opts.silent ? 'idle' : 'error',
      error: e instanceof Error ? e.message : String(e),
      lastChecked: Date.now(),
    })
  }
}

export async function installUpdate(opts: { onlyWhenIdle?: boolean } = {}): Promise<void> {
  if (!pending) return
  const update = pending
  try {
    if (!downloaded) {
      useUpdater.setState({ phase: 'downloading', progress: 0 })
      await update.download((p) => useUpdater.setState({ progress: p }))
      downloaded = true
    }
    if (opts.onlyWhenIdle && busy()) {
      useUpdater.setState({ phase: 'available', progress: null })
      return
    }
    useUpdater.setState({ phase: 'installing' })
    await update.install()
    if (isTauri) {
      const { relaunch } = await import('@tauri-apps/plugin-process')
      await relaunch()
    } else {
      setTimeout(() => useUpdater.setState({ phase: 'up-to-date', version: null, progress: null }), 800)
    }
  } catch (e) {
    useUpdater.setState({ phase: 'error', error: e instanceof Error ? e.message : String(e) })
  }
}

export function startUpdateChecks() {
  if (timer) return
  void checkForUpdates({ silent: true })
  timer = setInterval(() => void checkForUpdates({ silent: true }), 6 * 3600_000)
}
