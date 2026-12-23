import { Directory, Paths } from 'expo-file-system'
import { isAvailableAsync, shareAsync } from 'expo-sharing'
import { AppState, Platform } from 'react-native'

import { type ConnectOptions, type Quality, RemoteEngine, type SessionCommand, type SessionEvent } from '@/engine'
import { t } from '@/i18n'
import { toUri } from '@/lib/paths'
import { findComputer, rememberHost, savePassword, savePicture, updateComputer } from '@/state/computers'
import { readPassword } from '@/state/passwords'
import { changeSettings, settings } from '@/state/settings'
import { toast } from '@/state/toast'

import { reconnectsOnReturn } from './covering'
import { emptyOutbox } from './outbox'
import { INITIAL, reduceSession } from './state'
import { IDLE, useSession } from './store'

const PICTURE_WIDTH = 1280

type Attempt = { password: string | undefined; remember: boolean }

/** Android 13 and later show what was copied on their own. */
const systemShowsCopies = Platform.OS === 'android' && Platform.Version >= 33

/** Kept outside the store: a password never becomes part of state that is shown or logged. */
let attempt: Attempt = { password: undefined, remember: true }

const live = new Set<string>()

let started = 0

const state = () => useSession.getState()

function folder(name: string): string {
  const directory = new Directory(Paths.document, name)
  if (!directory.exists) directory.create({ intermediates: true })
  return directory.uri
}

function open(id: string): void {
  const { relayUrl, quality, clipboardSync, keyboardLayout } = settings()
  const options: ConnectOptions = {
    deviceId: id,
    quality,
    maxFps: 0,
    direct: true,
    reconnect: true,
    clipboardSync,
    keyboardLayout,
    downloadsDir: folder('Downloads'),
  }
  if (attempt.password) options.password = attempt.password
  const relay = state().relay ?? relayUrl
  if (relay) options.relayUrl = relay
  const name = findComputer(id)?.name
  if (name) options.name = name
  const handle = RemoteEngine.connect(options)
  live.add(handle)
  useSession.setState({ ...INITIAL, quality, handle, hasPicture: false })
}

function close(): void {
  const { handle } = state()
  if (handle && live.delete(handle)) RemoteEngine.disconnect(handle)
}

export type Given = { password?: string; remember: boolean; relay?: string | null }

export function startSession(id: string, given?: Given): void {
  close()
  started += 1
  emptyOutbox()
  const { pointerMode, sound } = settings()
  attempt = { password: given?.password ?? readPassword(id) ?? undefined, remember: given?.remember ?? true }
  const relay = given?.relay === undefined ? (findComputer(id)?.relay ?? null) : given.relay
  useSession.setState({ ...IDLE, deviceId: id, relay, pointerMode, sound }, true)
  open(id)
}

/** The same computer again, after the connection ended. */
export function reconnect(): void {
  const { deviceId } = state()
  if (!deviceId) return
  close()
  open(deviceId)
}

/** Without the password: someone at the computer has to accept. */
export function askThere(): void {
  attempt = { password: undefined, remember: true }
  reconnect()
}

export function retryWithPassword(password: string, remember: boolean): void {
  const { handle } = state()
  attempt = { password, remember }
  if (handle) RemoteEngine.retryWithPassword(handle, password)
}

export function trustNewKey(): void {
  const { handle } = state()
  if (handle) RemoteEngine.acceptHostKey(handle)
}

/** Saves the picture for the card on the home screen and for the next time this session starts. */
export async function keepLastPicture(): Promise<void> {
  const { handle, deviceId, aspect, hasPicture } = state()
  if (!handle || !deviceId || !hasPicture) return
  try {
    const uri = await RemoteEngine.snapshot(handle, { maxWidth: PICTURE_WIDTH, format: 'jpeg' })
    if (uri) savePicture(deviceId, uri, aspect)
  } catch {
    // The card keeps its older picture.
  }
}

function endSession(): void {
  const { deviceId, everConnected, host } = state()
  if (everConnected && host?.authMode === 'one-time-password' && settings().passwordHint === null) {
    changeSettings({ passwordHint: deviceId })
  }
  close()
  attempt = { password: undefined, remember: true }
  useSession.setState(IDLE, true)
}

/** Ends the session together with its screen, unless a link has started another one in the meantime. */
export function endWithScreen(): () => void {
  const mine = started
  return () => {
    if (mine === started) endSession()
  }
}

export function command(value: SessionCommand): void {
  const { handle } = state()
  if (handle) RemoteEngine.command(handle, value)
}

export function setQuality(quality: Quality): void {
  useSession.setState({ quality })
  command({ t: 'quality', quality, maxFps: 0 })
}

export function setSound(sound: boolean): void {
  useSession.setState({ sound })
  command({ t: 'audio', enabled: sound })
}

export function toggleRecording(): void {
  const active = !!state().recording
  command(active ? { t: 'record', enabled: false } : { t: 'record', enabled: true, dir: folder('Recordings') })
}

export async function sendClipboard(paste: boolean): Promise<void> {
  const { handle } = state()
  if (!handle) return
  try {
    const sent = await RemoteEngine.sendClipboard(handle, { paste })
    if (sent === 'empty') toast(t('toast.clipboardEmpty'))
    else if (!paste) toast(t('toast.clipboardSent'))
  } catch {
    toast(t('toast.failed'))
  }
}

export async function share(uri: string, mimeType?: string): Promise<void> {
  try {
    if (await isAvailableAsync()) await shareAsync(uri, mimeType ? { mimeType } : undefined)
  } catch {
    // Another share sheet is open; the file stays in the app's folder.
  }
}

export async function shareScreenshot(): Promise<void> {
  const { handle } = state()
  const uri = handle ? await RemoteEngine.snapshot(handle, { format: 'png' }).catch(() => null) : null
  if (uri) await share(uri, 'image/png')
  else toast(t('toast.noPicture'))
}

/** Saves what a working connection told about the computer. A one-time password is never kept. */
function rememberComputer(id: string): void {
  const { host, relay } = state()
  if (!host) return
  rememberHost(id, host, relay)
  const { password, remember } = attempt
  if (password && remember && host.authMode === 'permanent-password') savePassword(id, password)
}

function react(id: string, event: SessionEvent): void {
  const name = findComputer(id)?.name ?? state().host?.name ?? ''
  switch (event.type) {
    case 'status':
      if (event.status === 'connected') {
        rememberComputer(id)
        if (state().sound) command({ t: 'audio', enabled: true })
      }
      if (event.status === 'closed') void keepLastPicture()
      break
    case 'host':
      if (state().status === 'connected') rememberComputer(id)
      break
    case 'wake-info':
      updateComputer(id, { macs: event.macs })
      break
    case 'clipboard':
      if (event.direction === 'received' && !systemShowsCopies) toast(t('toast.clipboardReceived'))
      break
    case 'action':
      if (event.error) toast(t(event.action === 'lock' ? 'toast.lockFailed' : 'toast.restartFailed', { name }))
      else if (event.action === 'lock') toast(t('toast.locked', { name }))
      break
    case 'recording':
      if (event.active) break
      if (event.error) toast(t('toast.recordingFailed'))
      if (event.path) void share(toUri(event.path), 'video/mp4')
      break
    case 'file':
      if (event.transfer.status === 'done' && event.transfer.direction === 'download' && event.transfer.path) {
        void share(toUri(event.transfer.path))
      }
      break
  }
}

/** Called once when the app starts. */
export function listenToSessions(): void {
  RemoteEngine.addListener('onSessionEvent', ({ session, event }) => {
    const { handle, deviceId } = state()
    if (session !== handle || !deviceId) return
    useSession.setState((s) => reduceSession(s, event))
    react(deviceId, event)
  })
  AppState.addEventListener('change', (next) => {
    if (next === 'background') void keepLastPicture()
    if (next === 'active' && reconnectsOnReturn(state())) reconnect()
  })
}
