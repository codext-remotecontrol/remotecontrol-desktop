import type { MessageKey } from './i18n'
import type { LocalPlatform } from './platform'
import type { RecordingEvent } from './types'

/** Time since the recording was started, never negative. */
export function recordingElapsed(rec: Pick<RecordingEvent, 'startedAt'>, now: number): number {
  return Math.max(0, now - rec.startedAt)
}

/** Last component of a macOS, Linux or Windows path. */
export function fileName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean)
  return parts[parts.length - 1] ?? path
}

export type RecordingOutcome =
  { kind: 'saved'; path: string; name: string } | { kind: 'failed'; message: string } | null

/** What to tell the user about a recording event: null while it runs, when nothing was written or for repeats. */
export function recordingOutcome(prev: RecordingEvent | undefined, next: RecordingEvent): RecordingOutcome {
  if (next.active) return null
  if (next.error)
    return prev && !prev.active && prev.error === next.error ? null : { kind: 'failed', message: next.error }
  if (!prev?.active || !next.path) return null
  return { kind: 'saved', path: next.path, name: fileName(next.path) }
}

/** "Show in Finder" / "Show in Explorer" / "Show in folder". */
export function revealLabelKey(platform: LocalPlatform): MessageKey {
  if (platform === 'macos') return 'rec.showMac'
  if (platform === 'windows') return 'rec.showWindows'
  return 'rec.showLinux'
}
