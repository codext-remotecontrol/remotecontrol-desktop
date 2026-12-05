import { isTauri } from './transport'

export type LocalPlatform = 'macos' | 'windows' | 'linux'

function detect(): LocalPlatform {
  if (typeof navigator === 'undefined') return 'linux'
  const p = `${navigator.userAgent} ${(navigator as { platform?: string }).platform ?? ''}`.toLowerCase()
  if (p.includes('mac')) return 'macos'
  if (p.includes('win')) return 'windows'
  return 'linux'
}

export const localPlatform: LocalPlatform = detect()
export const isMac = localPlatform === 'macos'

export async function currentWindowLabel(): Promise<string> {
  if (!isTauri) return 'main'
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  return getCurrentWindow().label
}

async function win() {
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  return getCurrentWindow()
}

export async function setWindowTitle(title: string) {
  document.title = title
  if (isTauri) await (await win()).setTitle(title)
}

export async function isFullscreen(): Promise<boolean> {
  if (isTauri) return (await win()).isFullscreen()
  return !!document.fullscreenElement
}

export async function setFullscreen(on: boolean) {
  if (isTauri) {
    await (await win()).setFullscreen(on)
    return
  }
  if (on && !document.fullscreenElement) await document.documentElement.requestFullscreen().catch(() => {})
  if (!on && document.fullscreenElement) await document.exitFullscreen().catch(() => {})
}

export async function closeWindow() {
  if (isTauri) await (await win()).close()
  else window.history.back()
}

export async function hideWindow() {
  if (isTauri) await (await win()).hide()
}

export async function setWindowSize(width: number, height: number) {
  if (!isTauri) return
  const { LogicalSize } = await import('@tauri-apps/api/dpi')
  await (await win()).setSize(new LogicalSize(width, height))
}

export async function resizeCentered(width: number, height: number) {
  if (!isTauri) return
  const w = await win()
  const { LogicalPosition, LogicalSize } = await import('@tauri-apps/api/dpi')
  const scale = await w.scaleFactor()
  const pos = (await w.outerPosition()).toLogical(scale)
  const size = (await w.outerSize()).toLogical(scale)
  if (Math.round(size.width) === width && Math.round(size.height) === height) return
  const centerX = pos.x + size.width / 2
  await w.setSize(new LogicalSize(width, height))
  await w.setPosition(new LogicalPosition(Math.round(centerX - width / 2), Math.round(pos.y)))
}

export async function startDragging() {
  if (isTauri) await (await win()).startDragging()
}

export async function onWindowFocus(cb: (focused: boolean) => void): Promise<() => void> {
  if (isTauri) {
    return (await win()).onFocusChanged((e) => cb(e.payload))
  }
  const f = () => cb(true)
  const b = () => cb(false)
  window.addEventListener('focus', f)
  window.addEventListener('blur', b)
  return () => {
    window.removeEventListener('focus', f)
    window.removeEventListener('blur', b)
  }
}

export type DropEvent =
  { type: 'enter' | 'over'; x: number; y: number } | { type: 'leave' } | { type: 'drop'; paths: string[] }

export async function onFileDrop(cb: (e: DropEvent) => void): Promise<() => void> {
  if (isTauri) {
    const { getCurrentWebview } = await import('@tauri-apps/api/webview')
    return getCurrentWebview().onDragDropEvent((ev) => {
      const p = ev.payload
      if (p.type === 'enter' || p.type === 'over') {
        cb({ type: p.type, x: p.position.x / devicePixelRatio, y: p.position.y / devicePixelRatio })
      } else if (p.type === 'leave') cb({ type: 'leave' })
      else if (p.type === 'drop') cb({ type: 'drop', paths: p.paths })
    })
  }
  let depth = 0
  const over = (e: DragEvent) => {
    if (!e.dataTransfer?.types.includes('Files')) return
    e.preventDefault()
    cb({ type: 'over', x: e.clientX, y: e.clientY })
  }
  const enter = (e: DragEvent) => {
    if (!e.dataTransfer?.types.includes('Files')) return
    depth++
    cb({ type: 'enter', x: e.clientX, y: e.clientY })
  }
  const leave = () => {
    depth = Math.max(0, depth - 1)
    if (depth === 0) cb({ type: 'leave' })
  }
  const drop = (e: DragEvent) => {
    e.preventDefault()
    depth = 0
    const files = Array.from(e.dataTransfer?.files ?? [])
    rememberBrowserFiles(files)
    cb({ type: 'drop', paths: files.map((f) => f.name) })
  }
  window.addEventListener('dragover', over)
  window.addEventListener('dragenter', enter)
  window.addEventListener('dragleave', leave)
  window.addEventListener('drop', drop)
  return () => {
    window.removeEventListener('dragover', over)
    window.removeEventListener('dragenter', enter)
    window.removeEventListener('dragleave', leave)
    window.removeEventListener('drop', drop)
  }
}

export const browserFileSizes = new Map<string, number>()
function rememberBrowserFiles(files: File[]) {
  for (const f of files) browserFileSizes.set(f.name, f.size)
}

export async function pickFiles(): Promise<string[]> {
  if (isTauri) {
    const { open } = await import('@tauri-apps/plugin-dialog')
    const res = await open({ multiple: true, directory: false })
    if (!res) return []
    return Array.isArray(res) ? res : [res]
  }
  return new Promise((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.multiple = true
    input.onchange = () => {
      const files = Array.from(input.files ?? [])
      rememberBrowserFiles(files)
      resolve(files.map((f) => f.name))
    }
    input.click()
  })
}

export async function openUrl(url: string) {
  if (isTauri) {
    const { openUrl: open } = await import('@tauri-apps/plugin-opener')
    await open(url)
  } else {
    window.open(url, '_blank', 'noopener')
  }
}

export async function revealPath(path: string) {
  if (!isTauri) return
  const { revealItemInDir } = await import('@tauri-apps/plugin-opener')
  await revealItemInDir(path)
}
