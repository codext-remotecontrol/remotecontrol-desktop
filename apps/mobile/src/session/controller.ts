import { Directory, File, Paths } from 'expo-file-system'
import { isAvailableAsync, shareAsync } from 'expo-sharing'
import { AppState, Platform } from 'react-native'

import { type ConnectOptions, type Quality, RemoteEngine, type SessionCommand, type SessionEvent } from '@/engine'
import { t } from '@/i18n'
import type { KeyAction } from '@/lib/keys'
import { toUri } from '@/lib/paths'
import { findComputer, rememberHost, savePassword, savePicture, updateComputer } from '@/state/computers'
import { useLock } from '@/state/lock'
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

/** From Android 10 on an app may add to the phone's Downloads. */
const savesToDownloads = Platform.OS === 'android' && Platform.Version >= 29
const SWEEP_AFTER_MS = 3000
const VIDEO = 'video/mp4'

/** Kept outside the store: a password never becomes part of state that is shown or logged. */
let attempt: Attempt = { password: undefined, remember: true }

/** What the engine asks for on its own after an interruption. */
let openedWith: Quality | null = null

const live = new Set<string>()

let started = 0

const state = () => useSession.getState()

function folder(name: string): string {
  const directory = new Directory(Paths.document, name)
  if (!directory.exists) directory.create({ intermediates: true })
  return directory.uri
}

function open(id: string): void {
  const { relayUrl, deviceName, clipboardSync, keyboardLayout } = settings()
  const { quality, chat } = state()
  const options: ConnectOptions = {
    deviceId: id,
    name: deviceName,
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
  const handle = RemoteEngine.connect(options)
  live.add(handle)
  openedWith = quality
  useSession.setState({ ...INITIAL, quality, chat, handle, hasPicture: false, zoomed: false })
}

function close(): void {
  const { handle } = state()
  if (handle && live.delete(handle)) RemoteEngine.disconnect(handle)
}

/** iOS keeps passwords when the app is deleted; without its computer an old one doesn't count. */
const savedPassword = (id: string) => (findComputer(id)?.hasPassword ? (readPassword(id) ?? undefined) : undefined)

export type Given = { password?: string; remember: boolean; relay?: string | null }

export function startSession(id: string, given?: Given): void {
  close()
  started += 1
  emptyOutbox()
  const { pointerMode, sound, quality } = settings()
  attempt = { password: given?.password ?? savedPassword(id), remember: given?.remember ?? true }
  const relay = given?.relay === undefined ? (findComputer(id)?.relay ?? null) : given.relay
  useSession.setState({ ...IDLE, deviceId: id, relay, pointerMode, sound, quality }, true)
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
  const { deviceId, everConnected, host, recording } = state()
  if (everConnected && host?.authMode === 'one-time-password' && settings().passwordHint === null) {
    changeSettings({ passwordHint: deviceId })
  }
  close()
  attempt = { password: undefined, remember: true }
  useSession.setState(IDLE, true)
  // Nobody asked for a share sheet, so only say where the recording is.
  if (recording && Platform.OS === 'ios') toast(t('toast.recordingKept'))
  // By then the engine has completed a recording that was still running.
  setTimeout(() => void saveLeftovers(), SWEEP_AFTER_MS)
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

export function pressKey(action: KeyAction, modifiers = 0): void {
  const { handle } = state()
  if (!handle || action.type === 'modifier') return
  if (action.type === 'paste') void sendClipboard(true)
  else RemoteEngine.tapKey(handle, action.modifiers | modifiers, action.code)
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

/** Gives the person a file from the computer: in the phone's Downloads, or else through the share sheet. */
async function handOver(uri: string, mimeType?: string): Promise<void> {
  if (!savesToDownloads || !RemoteEngine.saveToDownloads) return share(uri, mimeType)
  try {
    await RemoteEngine.saveToDownloads(uri, mimeType)
    toast(t('toast.saved'))
  } catch {
    await share(uri, mimeType)
  }
}

/** Files that arrived when nobody listened any more would stay out of reach in the app's own folders. */
async function saveLeftovers(): Promise<void> {
  if (!savesToDownloads || !RemoteEngine.saveToDownloads) return
  let saved = false
  for (const [name, mimeType] of [['Downloads'], ['Recordings', VIDEO]] as const) {
    for (const file of new Directory(folder(name)).list()) {
      // The engine names a download with a dot in front until all of it is there.
      if (!(file instanceof File) || file.name.startsWith('.') || !file.size) continue
      try {
        await RemoteEngine.saveToDownloads(file.uri, mimeType)
        saved = true
      } catch {
        // Not complete, or another try next time.
      }
    }
  }
  if (saved) toast(t('toast.saved'))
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
  // It worked once and never again, another try would only count as a wrong password.
  if (host.authMode === 'one-time-password') attempt.password = savedPassword(id)
}

function react(id: string, event: SessionEvent): void {
  const name = findComputer(id)?.name ?? state().host?.name ?? ''
  switch (event.type) {
    case 'status':
      if (event.status === 'connected') {
        rememberComputer(id)
        if (state().sound) command({ t: 'audio', enabled: true })
        if (state().quality !== openedWith) setQuality(state().quality)
      }
      if (event.status === 'closed') void keepLastPicture()
      break
    case 'host':
      if (state().status === 'connected') rememberComputer(id)
      if (!event.permissions.control) toast(t('session.viewOnly', { name: event.name }))
      break
    case 'permissions':
      if (!event.permissions.control) toast(t('session.viewOnly', { name }))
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
      if (event.path) void handOver(toUri(event.path), VIDEO)
      break
    case 'file':
      if (event.transfer.status === 'done' && event.transfer.direction === 'download' && event.transfer.path) {
        void handOver(toUri(event.transfer.path))
      }
      break
  }
}

/** Called once when the app starts. */
export function listenToSessions(): void {
  void saveLeftovers()
  RemoteEngine.addListener('onSessionEvent', ({ session, event }) => {
    const { handle, deviceId } = state()
    if (session !== handle || !deviceId) return
    useSession.setState((s) => reduceSession(s, event))
    react(deviceId, event)
  })
  const comeBack = () => {
    if (!useLock.getState().locked && reconnectsOnReturn(state())) reconnect()
  }
  AppState.addEventListener('change', (next) => {
    if (next === 'background') void keepLastPicture()
    if (next === 'active') comeBack()
  })
  useLock.subscribe(comeBack)
}
