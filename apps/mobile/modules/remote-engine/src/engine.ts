import { type NativeModule, requireNativeModule } from 'expo'

import type { ConnectOptions, Presence, RelayCheck, SessionCommand, SessionEvent } from '../types'

type Events = {
  /** Every session event except cursor events, which stay native. Starts with the state so far. */
  onSessionEvent: (e: { session: string; event: SessionEvent }) => void
}

/**
 * The native engine. A session is a string handle from `connect`; it lives until `disconnect`, also while no
 * `RemoteScreen` shows it.
 */
declare class RemoteEngineModule extends NativeModule<Events> {
  /** iOS: folder for the app's own state, as a file:// URI. Unlike Documents, the Files app does not show it. */
  readonly privateDir?: string
  /** Starts the engine once; `deviceName` is what computers show when this phone asks to connect. */
  initialize(options: { deviceName: string; appVersion: string }): boolean
  /** Fingerprint of this phone's key, as computers show it. */
  fingerprint(): string
  /** Fingerprint of the key pinned for a computer. */
  hostFingerprint(deviceId: string): string | null
  /** Forgets the pinned key; the next connection trusts the computer again. */
  forgetHost(deviceId: string): void
  /** Android: keeps what the app shows out of the list of recent apps. */
  setPrivate?(on: boolean): void
  presence(deviceIds: string[], relayUrl: string | null): Promise<Presence>
  checkRelay(url: string): Promise<RelayCheck>
  /** Wake-on-LAN. Rejects where the system does not allow broadcasts (iOS). */
  wake(macs: string[]): Promise<number>

  connect(options: ConnectOptions): string
  /** Ends the session and frees it. The handle is dead afterwards. */
  disconnect(session: string): void
  command(session: string, command: SessionCommand): void
  retryWithPassword(session: string, password: string): void
  acceptHostKey(session: string): void
  /** The changed key the computer presented (status closed, code host-key-changed). */
  offeredFingerprint(session: string): string | null

  /** Types text on the computer. */
  text(session: string, text: string): void
  /** Presses a key (`KeyboardEvent.code`) with modifiers (`Mod` bits) and lets go. */
  tapKey(session: string, modifiers: number, code: string): void
  keyDown(session: string, code: string): void
  keyUp(session: string, code: string): void
  /**
   * Reads the phone's clipboard, puts it on the computer's and, with `paste`, pastes it there. Resolves with what
   * was sent; `empty` also when the user did not allow reading it.
   */
  sendClipboard(session: string, options: { paste: boolean }): Promise<'text' | 'image' | 'empty'>
  /** The current picture as a file:// URI in the cache folder, at most `maxWidth` wide; null before the first frame. */
  snapshot(session: string, options: { maxWidth?: number; format: 'jpeg' | 'png' }): Promise<string | null>
  /**
   * Android 10 and later: moves a file:// URI into the phone's Downloads, folder "RemoteControl". Resolves with its new
   * URI. Rejects, also for a video/mp4 that was not completed.
   */
  saveToDownloads?(uri: string, mimeType?: string): Promise<string>
}

export const RemoteEngine = requireNativeModule<RemoteEngineModule>('RemoteEngine')
