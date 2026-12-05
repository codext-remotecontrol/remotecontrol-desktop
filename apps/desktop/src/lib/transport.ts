import type { AppEvents } from './types'

export type ChannelLike<T> = { onmessage: (message: T) => void }

export interface Transport {
  readonly isTauri: boolean
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>
  listen<K extends keyof AppEvents>(event: K, cb: (payload: AppEvents[K]) => void): Promise<() => void>
  channel<T>(onmessage: (message: T) => void): ChannelLike<T>
}

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

let transport: Promise<Transport> | null = null

async function tauriTransport(): Promise<Transport> {
  const core = await import('@tauri-apps/api/core')
  const event = await import('@tauri-apps/api/event')
  const { getCurrentWebviewWindow } = await import('@tauri-apps/api/webviewWindow')
  const label = getCurrentWebviewWindow().label
  return {
    isTauri: true,
    invoke: (cmd, args) => core.invoke(cmd, args),
    listen: async (name, cb) =>
      event.listen(name, (e) => cb(e.payload as never), { target: { kind: 'WebviewWindow', label } }),
    channel: <T>(onmessage: (m: T) => void) => {
      const ch = new core.Channel<T>()
      ch.onmessage = onmessage
      return ch
    },
  }
}

export function getTransport(): Promise<Transport> {
  if (!transport) {
    transport = isTauri ? tauriTransport() : import('./mock/browser-backend').then((m) => m.createMockTransport())
  }
  return transport
}
