import { getTransport } from './transport'
import type {
  AppEvents,
  AppState,
  DebugAction,
  HistoryEntry,
  IncomingRequest,
  InputEvent,
  PermissionKind,
  Permissions,
  Presence,
  RelayTestResult,
  ApprovedDevice,
  SavedDevice,
  SecondFactorSetup,
  SessionCommand,
  SessionEvent,
  SessionSnapshot,
  Settings,
} from './types'

export class ApiError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

export function toApiError(e: unknown): ApiError {
  if (e instanceof ApiError) return e
  if (e && typeof e === 'object' && 'message' in e) {
    const o = e as { code?: unknown; message?: unknown }
    return new ApiError(typeof o.code === 'string' ? o.code : 'internal', String(o.message))
  }
  if (typeof e === 'string') {
    try {
      const parsed = JSON.parse(e) as { code?: string; message?: string }
      if (parsed && typeof parsed.message === 'string') return new ApiError(parsed.code ?? 'internal', parsed.message)
    } catch {
      return new ApiError('internal', e)
    }
    return new ApiError('internal', e)
  }
  return new ApiError('internal', 'Unknown error')
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const t = await getTransport()
  try {
    return await t.invoke<T>(cmd, args)
  } catch (e) {
    throw toApiError(e)
  }
}

export const api = {
  appState: () => call<AppState>('app_state'),
  getSettings: () => call<Settings>('get_settings'),
  updateSettings: (patch: Partial<Settings>) => call<Settings>('update_settings', { patch }),
  refreshOneTimePassword: () => call<string>('refresh_one_time_password'),
  setPermanentPassword: (password: string | null) => call<void>('set_permanent_password', { password }),
  testRelay: (url: string) => call<RelayTestResult>('test_relay', { url }),
  requestPermission: (kind: PermissionKind) => call<void>('request_permission', { kind }),
  openPermissionSettings: (kind: PermissionKind) => call<void>('open_permission_settings', { kind }),
  copyText: (text: string) => call<void>('copy_text', { text }),

  listDevices: () => call<SavedDevice[]>('list_devices'),
  saveDevice: (args: {
    id: string
    name?: string
    password?: string | null
    pinned?: boolean
    group?: string | null
  }) => call<SavedDevice>('save_device', args),
  removeDevice: (id: string) => call<void>('remove_device', { id }),
  presence: (ids: string[]) => call<Record<string, Presence>>('presence', { ids }),
  wakeDevice: (id: string) => call<void>('wake_device', { id }),
  /** Saves a PNG (base64) of a session's screen; returns the file's path. */
  saveScreenshot: (sessionId: string, png: string) => call<string>('save_screenshot', { sessionId, png }),

  listHistory: () => call<HistoryEntry[]>('list_history'),
  clearHistory: () => call<void>('clear_history'),

  connect: (id: string, password?: string, remember?: boolean) =>
    call<{ sessionId: string }>('connect', { id, password, remember }),
  sessionAttach: async (
    sessionId: string,
    onEvent: (e: SessionEvent) => void,
    onVideo: (data: ArrayBuffer) => void,
  ): Promise<SessionSnapshot> => {
    const t = await getTransport()
    const events = t.channel<SessionEvent>(onEvent)
    const video = t.channel<ArrayBuffer>(onVideo)
    try {
      return await t.invoke<SessionSnapshot>('session_attach', { sessionId, events, video })
    } catch (e) {
      throw toApiError(e)
    }
  },
  sessionInput: (sessionId: string, events: InputEvent[]) => call<void>('session_input', { sessionId, events }),
  sessionCommand: (sessionId: string, command: SessionCommand) => call<void>('session_command', { sessionId, command }),
  sessionRetryWithPassword: (sessionId: string, password: string, remember?: boolean) =>
    call<void>('session_retry_with_password', { sessionId, password, remember }),
  acceptHostKeyChange: (sessionId: string) => call<void>('accept_host_key_change', { sessionId }),

  incomingGet: (requestId: string) => call<IncomingRequest>('incoming_get', { requestId }),
  incomingRespond: (requestId: string, accept: boolean, permissions?: Permissions) =>
    call<void>('incoming_respond', { requestId, accept, permissions }),
  hostSessionUpdate: (sessionId: string, permissions: Permissions) =>
    call<void>('host_session_update', { sessionId, permissions }),
  hostSessionDisconnect: (sessionId: string) => call<void>('host_session_disconnect', { sessionId }),
  hostChat: (sessionId: string, text: string) => call<void>('host_chat', { sessionId, text }),
  qrCode: (text: string) => call<string>('qr_code', { text }),
  secondFactorSetup: () => call<SecondFactorSetup>('second_factor_setup'),
  secondFactorEnable: (code: string) => call<void>('second_factor_enable', { code }),
  secondFactorDisable: () => call<void>('second_factor_disable'),
  /** Both show the system's administrator prompt and return once it is answered. */
  loginScreenEnable: () => call<void>('login_screen_enable'),
  loginScreenDisable: () => call<void>('login_screen_disable'),
  forgetTrustedDevices: () => call<void>('forget_trusted_devices'),
  listApprovedDevices: () => call<ApprovedDevice[]>('list_approved_devices'),
  forgetApprovedDevice: (fingerprint: string) => call<void>('forget_approved_device', { fingerprint }),

  debugAction: (action: DebugAction) => call<void>('debug_action', { action }),
  uiReady: () => call<void>('ui_ready').catch(() => {}),
  logMetric: (name: string, ms: number) => call<void>('log_metric', { name, ms }).catch(() => {}),
}

export function lateUnlisten(pending: Promise<() => void>): () => void {
  let off: (() => void) | null = null
  let cancelled = false
  void pending.then((fn) => {
    if (cancelled) fn()
    else off = fn
  })
  return () => {
    cancelled = true
    off?.()
  }
}

export async function listen<K extends keyof AppEvents>(
  event: K,
  cb: (payload: AppEvents[K]) => void,
): Promise<() => void> {
  const t = await getTransport()
  return t.listen(event, cb)
}
