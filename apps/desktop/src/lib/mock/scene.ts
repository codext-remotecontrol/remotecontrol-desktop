import type { Os } from '../types'

type Ctx = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D
type AnyCanvas = HTMLCanvasElement | OffscreenCanvas

export type DirtyRect = { x: number; y: number; w: number; h: number }

const CODE: [string, string][][] = [
  [
    ['kw', 'pub async fn '],
    ['fn', 'connect'],
    ['p', '(&self, id: &'],
    ['ty', 'str'],
    ['p', ') -> '],
    ['ty', 'Result'],
    ['p', '<'],
    ['ty', 'Session'],
    ['p', '> {'],
  ],
  [
    ['p', '    let '],
    ['id', 'id'],
    ['p', ' = '],
    ['fn', 'normalize_id'],
    ['p', '(id).'],
    ['fn', 'ok_or'],
    ['p', '('],
    ['ty', 'Error'],
    ['p', '::InvalidId)?;'],
  ],
  [
    ['p', '    let '],
    ['id', 'relay'],
    ['p', ' = self.relay.'],
    ['fn', 'open'],
    ['p', '(&id).'],
    ['kw', 'await'],
    ['p', '?;'],
  ],
  [
    ['p', '    let '],
    ['id', 'hello'],
    ['p', ' = '],
    ['ty', 'ViewerHandshake'],
    ['p', '::'],
    ['fn', 'start'],
    ['p', '(self.info(), None);'],
  ],
  [['cm', '    // Try LAN and Tailscale first, keep the relay as fallback']],
  [
    ['p', '    let '],
    ['id', 'path'],
    ['p', ' = '],
    ['fn', 'race_direct'],
    ['p', '(&relay, '],
    ['num', '1500'],
    ['p', ').'],
    ['kw', 'await'],
    ['p', ';'],
  ],
  [
    ['p', '    '],
    ['kw', 'match '],
    ['id', 'path'],
    ['p', ' {'],
  ],
  [
    ['p', '        '],
    ['ty', 'Some'],
    ['p', '(link) => '],
    ['fn', 'tracing::info!'],
    ['p', '('],
    ['str', '"direct {}"'],
    ['p', ', link.kind),'],
  ],
  [
    ['p', '        '],
    ['ty', 'None'],
    ['p', ' => '],
    ['fn', 'tracing::info!'],
    ['p', '('],
    ['str', '"relay"'],
    ['p', '),'],
  ],
  [['p', '    }']],
  [
    ['p', '    '],
    ['ty', 'Ok'],
    ['p', '('],
    ['ty', 'Session'],
    ['p', '::'],
    ['fn', 'new'],
    ['p', '(id, relay, path))'],
  ],
  [['p', '}']],
  [['p', '']],
  [
    ['kw', 'fn '],
    ['fn', 'frame_budget'],
    ['p', '(fps: '],
    ['ty', 'u32'],
    ['p', ') -> '],
    ['ty', 'Duration'],
    ['p', ' {'],
  ],
  [
    ['p', '    '],
    ['ty', 'Duration'],
    ['p', '::'],
    ['fn', 'from_micros'],
    ['p', '('],
    ['num', '1_000_000'],
    ['p', ' / fps.'],
    ['fn', 'max'],
    ['p', '('],
    ['num', '1'],
    ['p', ') '],
    ['kw', 'as '],
    ['ty', 'u64'],
    ['p', ')'],
  ],
  [['p', '}']],
]

const SYNTAX: Record<string, string> = {
  kw: '#ff7ab2',
  fn: '#67b7ff',
  ty: '#d9c97c',
  id: '#e8e8ea',
  p: '#dcdce0',
  cm: '#7f8c98',
  str: '#ff8170',
  num: '#d0bf69',
}

function makeCanvas(w: number, h: number): AnyCanvas {
  if (typeof OffscreenCanvas !== 'undefined') return new OffscreenCanvas(w, h)
  const c = document.createElement('canvas')
  c.width = w
  c.height = h
  return c
}

function rr(ctx: Ctx, x: number, y: number, w: number, h: number, r: number) {
  ctx.beginPath()
  ctx.roundRect(x, y, w, h, r)
}

export class DesktopScene {
  readonly canvas: AnyCanvas
  readonly ctx: Ctx
  private readonly k: number
  private typed = ''
  private chart: number[] = []
  private lastSecond = -1
  private lastChart = 0
  private dirty: DirtyRect[] = []

  constructor(
    readonly width: number,
    readonly height: number,
    readonly os: Os,
    readonly hostName: string,
    /** The login screen instead of a desktop. */
    readonly login = false,
  ) {
    this.canvas = makeCanvas(width, height)
    const ctx = this.canvas.getContext('2d', { willReadFrequently: true, alpha: false })
    if (!ctx) throw new Error('2d context unavailable')
    this.ctx = ctx as Ctx
    this.k = height / 900
    for (let i = 0; i < 60; i++) this.chart.push(this.sample(i))
    this.drawAll(new Date())
  }

  private sample(i: number) {
    return 0.45 + 0.25 * Math.sin(i / 4.2) + 0.12 * Math.sin(i / 1.7 + 1) + 0.06 * Math.sin(i * 1.3)
  }

  private p(v: number) {
    return Math.round(v * this.k)
  }

  get fullRect(): DirtyRect {
    return { x: 0, y: 0, w: this.width, h: this.height }
  }

  takeDirty(): DirtyRect[] {
    const d = this.dirty
    this.dirty = []
    return d
  }

  private markDirty(r: DirtyRect) {
    const x = Math.max(0, Math.floor(r.x))
    const y = Math.max(0, Math.floor(r.y))
    const w = Math.min(this.width - x, Math.ceil(r.w))
    const h = Math.min(this.height - y, Math.ceil(r.h))
    if (w > 0 && h > 0) this.dirty.push({ x, y, w, h })
  }

  private drawAll(now: Date) {
    this.drawWallpaper()
    if (this.login) {
      this.drawLogin()
      this.drawLoginClock(now)
      return this.markDirty(this.fullRect)
    }
    this.drawBackWindow()
    this.drawEditor()
    this.drawChrome(now)
    this.drawChartArea()
    this.markDirty(this.fullRect)
  }

  private drawWallpaper() {
    const { ctx, width: w, height: h } = this
    const base = ctx.createLinearGradient(0, 0, w, h)
    if (this.os === 'windows') {
      base.addColorStop(0, '#0b2a5b')
      base.addColorStop(1, '#3d7bd9')
    } else if (this.os === 'linux') {
      base.addColorStop(0, '#2a1d3f')
      base.addColorStop(1, '#a4466b')
    } else {
      base.addColorStop(0, '#26355f')
      base.addColorStop(0.55, '#5568b8')
      base.addColorStop(1, '#c58fb3')
    }
    ctx.fillStyle = base
    ctx.fillRect(0, 0, w, h)
    const glow = (x: number, y: number, r: number, color: string) => {
      const g = ctx.createRadialGradient(x, y, 0, x, y, r)
      g.addColorStop(0, color)
      g.addColorStop(1, 'rgba(0,0,0,0)')
      ctx.fillStyle = g
      ctx.fillRect(0, 0, w, h)
    }
    glow(w * 0.82, h * 0.85, w * 0.45, 'rgba(255,190,200,0.35)')
    glow(w * 0.15, h * 0.1, w * 0.4, 'rgba(140,200,255,0.30)')
  }

  /** Who logs in, with a password field that shows a dot per typed character. */
  private drawLogin() {
    const { ctx } = this
    const cx = this.width / 2
    const area = { x: cx - this.p(150), y: this.p(590), w: this.p(300), h: this.p(210) }
    this.redrawWallpaperRegion(area)
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillStyle = 'rgba(255,255,255,0.28)'
    ctx.beginPath()
    ctx.arc(cx, area.y + this.p(48), this.p(40), 0, Math.PI * 2)
    ctx.fill()
    ctx.fillStyle = '#ffffff'
    ctx.font = `500 ${this.p(34)}px -apple-system, "Segoe UI", Inter, sans-serif`
    ctx.fillText('A', cx, area.y + this.p(50))
    ctx.font = `600 ${this.p(17)}px -apple-system, "Segoe UI", Inter, sans-serif`
    ctx.fillText('Anna', cx, area.y + this.p(116))
    ctx.fillStyle = 'rgba(255,255,255,0.22)'
    rr(
      ctx,
      cx - this.p(95),
      area.y + this.p(144),
      this.p(190),
      this.p(32),
      this.os === 'windows' ? this.p(5) : this.p(16),
    )
    ctx.fill()
    ctx.fillStyle = this.typed ? '#ffffff' : 'rgba(255,255,255,0.72)'
    ctx.font = `400 ${this.p(13)}px -apple-system, "Segoe UI", Inter, sans-serif`
    ctx.fillText(this.typed ? '•'.repeat(Math.min(this.typed.length, 20)) : 'Password', cx, area.y + this.p(160))
    ctx.textAlign = 'left'
    this.markDirty(area)
  }

  private drawLoginClock(now: Date) {
    const { ctx } = this
    const area = { x: this.width / 2 - this.p(260), y: this.p(80), w: this.p(520), h: this.p(180) }
    this.redrawWallpaperRegion(area)
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillStyle = 'rgba(255,255,255,0.9)'
    ctx.font = `500 ${this.p(24)}px -apple-system, "Segoe UI", Inter, sans-serif`
    const date = now.toLocaleDateString('en-US', { weekday: 'long', month: 'long', day: 'numeric' })
    ctx.fillText(date, this.width / 2, area.y + this.p(28))
    ctx.font = `600 ${this.p(108)}px -apple-system, "Segoe UI", Inter, sans-serif`
    const time = now.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })
    ctx.fillText(time, this.width / 2, area.y + this.p(108))
    ctx.textAlign = 'left'
    this.markDirty(area)
  }

  private windowFrame(x: number, y: number, w: number, h: number, dark: boolean, title: string) {
    const { ctx } = this
    const r = this.os === 'windows' ? this.p(8) : this.p(11)
    ctx.save()
    ctx.shadowColor = 'rgba(0,0,0,0.35)'
    ctx.shadowBlur = this.p(30)
    ctx.shadowOffsetY = this.p(10)
    rr(ctx, x, y, w, h, r)
    ctx.fillStyle = dark ? '#1f1f24' : '#fbfbfc'
    ctx.fill()
    ctx.restore()
    ctx.save()
    rr(ctx, x, y, w, h, r)
    ctx.clip()
    const bar = this.p(30)
    ctx.fillStyle = dark ? '#2a2a30' : '#ececef'
    ctx.fillRect(x, y, w, bar)
    ctx.fillStyle = dark ? 'rgba(255,255,255,0.06)' : 'rgba(0,0,0,0.08)'
    ctx.fillRect(x, y + bar - 1, w, 1)
    ctx.font = `600 ${this.p(12)}px -apple-system, "Segoe UI", Inter, sans-serif`
    ctx.fillStyle = dark ? '#c9c9cf' : '#4a4a50'
    ctx.textBaseline = 'middle'
    if (this.os === 'windows') {
      ctx.textAlign = 'left'
      ctx.fillText(title, x + this.p(14), y + bar / 2)
      ctx.strokeStyle = dark ? '#c9c9cf' : '#4a4a50'
      ctx.lineWidth = Math.max(1, this.p(1))
      const cy = y + bar / 2
      const right = x + w - this.p(18)
      ctx.beginPath()
      ctx.moveTo(right - this.p(5), cy - this.p(5))
      ctx.lineTo(right + this.p(5), cy + this.p(5))
      ctx.moveTo(right + this.p(5), cy - this.p(5))
      ctx.lineTo(right - this.p(5), cy + this.p(5))
      ctx.stroke()
      ctx.strokeRect(right - this.p(50), cy - this.p(5), this.p(10), this.p(10))
      ctx.beginPath()
      ctx.moveTo(right - this.p(95), cy)
      ctx.lineTo(right - this.p(85), cy)
      ctx.stroke()
    } else {
      const colors = ['#ff5f57', '#febc2e', '#28c840']
      colors.forEach((c, i) => {
        ctx.beginPath()
        ctx.arc(x + this.p(16 + i * 20), y + bar / 2, this.p(6), 0, Math.PI * 2)
        ctx.fillStyle = c
        ctx.fill()
      })
      ctx.textAlign = 'center'
      ctx.fillStyle = dark ? '#c9c9cf' : '#4a4a50'
      ctx.fillText(title, x + w / 2, y + bar / 2)
    }
    ctx.restore()
    ctx.textAlign = 'left'
    return bar
  }

  private get editorRect() {
    return { x: this.p(110), y: this.p(90), w: this.p(820), h: this.p(560) }
  }

  private get chartRect() {
    return { x: this.p(990), y: this.p(190), w: this.p(400), h: this.p(230) }
  }

  private drawBackWindow() {
    const { ctx } = this
    const r = this.chartRect
    const x = r.x - this.p(20)
    const y = r.y - this.p(80)
    const w = r.w + this.p(40)
    const h = this.p(540)
    const bar = this.windowFrame(x, y, w, h, false, 'Activity')
    ctx.font = `600 ${this.p(13)}px -apple-system, "Segoe UI", Inter, sans-serif`
    ctx.fillStyle = '#1d1d1f'
    ctx.fillText('Network', x + this.p(20), y + bar + this.p(22))
    const rows: [string, string][] = [
      ['Data received', '1.24 GB'],
      ['Data sent', '318 MB'],
      ['Packets in', '2,118,402'],
      ['Packets out', '1,402,977'],
    ]
    ctx.font = `400 ${this.p(12)}px -apple-system, "Segoe UI", Inter, sans-serif`
    rows.forEach(([k, v], i) => {
      const ry = y + this.p(400) + i * this.p(30)
      ctx.fillStyle = '#6e6e73'
      ctx.fillText(k, x + this.p(20), ry)
      ctx.fillStyle = '#1d1d1f'
      ctx.textAlign = 'right'
      ctx.fillText(v, x + w - this.p(20), ry)
      ctx.textAlign = 'left'
      ctx.fillStyle = 'rgba(0,0,0,0.07)'
      ctx.fillRect(x + this.p(20), ry + this.p(13), w - this.p(40), 1)
    })
  }

  private drawChartArea() {
    const { ctx } = this
    const r = this.chartRect
    ctx.fillStyle = '#fbfbfc'
    ctx.fillRect(r.x, r.y, r.w, r.h)
    ctx.strokeStyle = 'rgba(0,0,0,0.06)'
    ctx.lineWidth = 1
    for (let i = 1; i < 4; i++) {
      const gy = r.y + (r.h * i) / 4
      ctx.beginPath()
      ctx.moveTo(r.x, gy)
      ctx.lineTo(r.x + r.w, gy)
      ctx.stroke()
    }
    const pts = this.chart
    const step = r.w / (pts.length - 1)
    ctx.beginPath()
    pts.forEach((v, i) => {
      const px = r.x + i * step
      const py = r.y + r.h - v * r.h * 0.9
      if (i === 0) ctx.moveTo(px, py)
      else ctx.lineTo(px, py)
    })
    ctx.lineTo(r.x + r.w, r.y + r.h)
    ctx.lineTo(r.x, r.y + r.h)
    ctx.closePath()
    const fill = ctx.createLinearGradient(0, r.y, 0, r.y + r.h)
    fill.addColorStop(0, 'rgba(10,108,240,0.28)')
    fill.addColorStop(1, 'rgba(10,108,240,0.02)')
    ctx.fillStyle = fill
    ctx.fill()
    ctx.beginPath()
    pts.forEach((v, i) => {
      const px = r.x + i * step
      const py = r.y + r.h - v * r.h * 0.9
      if (i === 0) ctx.moveTo(px, py)
      else ctx.lineTo(px, py)
    })
    ctx.strokeStyle = '#0a6cf0'
    ctx.lineWidth = Math.max(1.5, this.p(2))
    ctx.stroke()
    this.markDirty(r)
  }

  private drawEditor() {
    const { ctx } = this
    const r = this.editorRect
    const bar = this.windowFrame(r.x, r.y, r.w, r.h, true, 'session.rs - remotecontrol')
    const side = this.p(190)
    ctx.fillStyle = '#25252b'
    ctx.fillRect(r.x, r.y + bar, side, r.h - bar)
    ctx.font = `500 ${this.p(12)}px -apple-system, "Segoe UI", Inter, sans-serif`
    const files = ['src', '  backend.rs', '  commands.rs', '  session.rs', '  video.rs', 'Cargo.toml', 'README.md']
    files.forEach((f, i) => {
      const fy = r.y + bar + this.p(26 + i * 26)
      if (i === 3) {
        ctx.fillStyle = 'rgba(10,108,240,0.35)'
        rr(ctx, r.x + this.p(8), fy - this.p(11), side - this.p(16), this.p(22), this.p(5))
        ctx.fill()
      }
      ctx.fillStyle = i === 3 ? '#ffffff' : '#a9a9b2'
      ctx.fillText(f, r.x + this.p(18), fy)
    })
    this.drawCode()
  }

  private get codeRect() {
    const r = this.editorRect
    const bar = this.p(30)
    return { x: r.x + this.p(190), y: r.y + bar, w: r.w - this.p(190), h: r.h - bar - this.p(11) }
  }

  private drawCode() {
    const { ctx } = this
    const c = this.codeRect
    ctx.fillStyle = '#1f1f24'
    ctx.fillRect(c.x, c.y, c.w, c.h)
    const lh = this.p(22)
    ctx.font = `400 ${this.p(13)}px ui-monospace, "SF Mono", Menlo, Consolas, monospace`
    ctx.textBaseline = 'middle'
    const lines = [...CODE, [['cm', `    // ${this.typed}`]] as [string, string][]]
    lines.forEach((tokens, i) => {
      const ly = c.y + this.p(24) + i * lh
      ctx.fillStyle = '#5c5c66'
      ctx.textAlign = 'right'
      ctx.fillText(String(i + 1), c.x + this.p(34), ly)
      ctx.textAlign = 'left'
      let lx = c.x + this.p(50)
      for (const [kind, text] of tokens) {
        ctx.fillStyle = SYNTAX[kind] ?? SYNTAX.p
        ctx.fillText(text, lx, ly)
        lx += ctx.measureText(text).width
      }
      if (i === lines.length - 1) {
        ctx.fillStyle = '#67b7ff'
        ctx.fillRect(lx + 1, ly - this.p(9), Math.max(2, this.p(2)), this.p(18))
      }
    })
    this.markDirty(c)
  }

  private drawChrome(now: Date) {
    const { ctx, width: w, height: h } = this
    ctx.textBaseline = 'middle'
    if (this.os === 'windows') {
      const th = this.p(48)
      ctx.fillStyle = 'rgba(32,32,36,0.86)'
      ctx.fillRect(0, h - th, w, th)
      const icons = ['#3b82f6', '#f59e0b', '#10b981', '#ef4444', '#8b5cf6', '#0ea5e9']
      const size = this.p(26)
      const gap = this.p(14)
      const total = icons.length * size + (icons.length - 1) * gap
      icons.forEach((c, i) => {
        const ix = w / 2 - total / 2 + i * (size + gap)
        rr(ctx, ix, h - th / 2 - size / 2, size, size, this.p(6))
        ctx.fillStyle = c
        ctx.fill()
      })
      this.drawClock(now)
    } else if (this.os === 'linux') {
      const bh = this.p(28)
      ctx.fillStyle = '#121214'
      ctx.fillRect(0, 0, w, bh)
      ctx.font = `600 ${this.p(13)}px Inter, -apple-system, sans-serif`
      ctx.fillStyle = '#f2f2f2'
      ctx.textAlign = 'left'
      ctx.fillText('Activities', this.p(14), bh / 2)
      this.drawClock(now)
    } else {
      const bh = this.p(26)
      ctx.fillStyle = 'rgba(255,255,255,0.32)'
      ctx.fillRect(0, 0, w, bh)
      ctx.font = `700 ${this.p(13)}px -apple-system, "Segoe UI", Inter, sans-serif`
      ctx.fillStyle = '#111'
      ctx.textAlign = 'left'
      let x = this.p(18)
      ;['Code', 'File', 'Edit', 'Selection', 'View', 'Go', 'Window', 'Help'].forEach((item, i) => {
        ctx.font = `${i === 0 ? 700 : 400} ${this.p(13)}px -apple-system, "Segoe UI", Inter, sans-serif`
        ctx.fillText(item, x, bh / 2)
        x += ctx.measureText(item).width + this.p(20)
      })
      this.drawClock(now)
      const dockW = this.p(520)
      const dockH = this.p(62)
      const dx = w / 2 - dockW / 2
      const dy = h - dockH - this.p(8)
      rr(ctx, dx, dy, dockW, dockH, this.p(18))
      ctx.fillStyle = 'rgba(255,255,255,0.3)'
      ctx.fill()
      ctx.strokeStyle = 'rgba(255,255,255,0.4)'
      ctx.lineWidth = 1
      ctx.stroke()
      const apps = ['#0a84ff', '#30d158', '#ff9f0a', '#ff375f', '#5e5ce6', '#64d2ff', '#2c2c30', '#ffd60a']
      const size = this.p(48)
      const gap = (dockW - apps.length * size) / (apps.length + 1)
      apps.forEach((c, i) => {
        const ax = dx + gap + i * (size + gap)
        const ay = dy + (dockH - size) / 2
        rr(ctx, ax, ay, size, size, this.p(11))
        ctx.fillStyle = c
        ctx.fill()
        ctx.fillStyle = 'rgba(255,255,255,0.92)'
        ctx.strokeStyle = 'rgba(255,255,255,0.92)'
        ctx.lineWidth = this.p(3)
        const cx = ax + size / 2
        const cy = ay + size / 2
        const u = size / 6
        ctx.beginPath()
        switch (i % 8) {
          case 0:
            ctx.arc(cx, cy, u * 1.6, 0, Math.PI * 2)
            ctx.stroke()
            ctx.beginPath()
            ctx.moveTo(cx - u * 0.6, cy + u * 0.6)
            ctx.lineTo(cx + u * 0.9, cy - u * 0.9)
            ctx.stroke()
            break
          case 1:
            rr(ctx, cx - u * 1.7, cy - u * 1.2, u * 3.4, u * 2.4, u * 0.5)
            ctx.stroke()
            break
          case 2:
            ctx.moveTo(cx - u * 1.6, cy + u * 1.2)
            ctx.lineTo(cx, cy - u * 1.5)
            ctx.lineTo(cx + u * 1.6, cy + u * 1.2)
            ctx.closePath()
            ctx.fill()
            break
          case 3:
            ctx.arc(cx, cy, u * 1.5, 0, Math.PI * 2)
            ctx.fill()
            break
          case 4:
            for (let k = -1; k <= 1; k++) ctx.fillRect(cx - u * 1.6, cy + k * u * 1.1 - u * 0.3, u * 3.2, u * 0.6)
            break
          case 5:
            ctx.moveTo(cx - u * 1.6, cy)
            ctx.quadraticCurveTo(cx, cy - u * 2.4, cx + u * 1.6, cy)
            ctx.quadraticCurveTo(cx, cy + u * 2.4, cx - u * 1.6, cy)
            ctx.fill()
            break
          case 6:
            ctx.font = `600 ${Math.round(u * 2)}px ui-monospace, Menlo, monospace`
            ctx.textAlign = 'center'
            ctx.textBaseline = 'middle'
            ctx.fillText('>_', cx, cy)
            ctx.textAlign = 'left'
            break
          default:
            rr(ctx, cx - u * 1.4, cy - u * 1.6, u * 2.8, u * 3.2, u * 0.4)
            ctx.fill()
            ctx.fillStyle = c
            ctx.fillRect(cx - u * 0.9, cy - u * 0.8, u * 1.8, u * 0.35)
            ctx.fillRect(cx - u * 0.9, cy, u * 1.8, u * 0.35)
        }
      })
    }
  }

  private clockRect(): DirtyRect {
    if (this.os === 'windows') {
      const th = this.p(48)
      return { x: this.width - this.p(130), y: this.height - th, w: this.p(130), h: th }
    }
    if (this.os === 'linux') return { x: this.width / 2 - this.p(90), y: 0, w: this.p(180), h: this.p(28) }
    return { x: this.width - this.p(190), y: 0, w: this.p(190), h: this.p(26) }
  }

  private drawClock(now: Date) {
    const { ctx } = this
    const r = this.clockRect()
    const day = now.toLocaleDateString('en-US', { weekday: 'short' })
    const time = now.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit', second: '2-digit' })
    ctx.save()
    ctx.beginPath()
    ctx.rect(r.x, r.y, r.w, r.h)
    ctx.clip()
    if (this.os === 'windows') {
      this.redrawWallpaperRegion(r)
      ctx.fillStyle = 'rgba(32,32,36,0.86)'
      ctx.fillRect(r.x, r.y, r.w, r.h)
      ctx.fillStyle = '#f2f2f2'
      ctx.textAlign = 'right'
      ctx.font = `400 ${this.p(12)}px "Segoe UI", Inter, sans-serif`
      ctx.fillText(time, r.x + r.w - this.p(14), r.y + r.h / 2 - this.p(8))
      ctx.fillText(now.toLocaleDateString('en-GB'), r.x + r.w - this.p(14), r.y + r.h / 2 + this.p(9))
    } else if (this.os === 'linux') {
      ctx.fillStyle = '#121214'
      ctx.fillRect(r.x, r.y, r.w, r.h)
      ctx.fillStyle = '#f2f2f2'
      ctx.textAlign = 'center'
      ctx.font = `600 ${this.p(13)}px Inter, sans-serif`
      ctx.fillText(`${day} ${time}`, r.x + r.w / 2, r.y + r.h / 2)
    } else {
      this.redrawWallpaperRegion(r)
      ctx.fillStyle = 'rgba(255,255,255,0.32)'
      ctx.fillRect(r.x, r.y, r.w, r.h)
      ctx.fillStyle = '#111'
      ctx.textAlign = 'right'
      ctx.font = `500 ${this.p(13)}px -apple-system, "Segoe UI", Inter, sans-serif`
      ctx.fillText(`${day} ${time}`, r.x + r.w - this.p(18), r.y + r.h / 2)
    }
    ctx.restore()
    ctx.textAlign = 'left'
    this.markDirty(r)
  }

  private redrawWallpaperRegion(r: DirtyRect) {
    const { ctx } = this
    ctx.save()
    ctx.beginPath()
    ctx.rect(r.x, r.y, r.w, r.h)
    ctx.clip()
    this.drawWallpaper()
    ctx.restore()
  }

  tick(nowMs: number) {
    const now = new Date(nowMs)
    const sec = Math.floor(nowMs / 1000)
    if (sec !== this.lastSecond) {
      this.lastSecond = sec
      if (!this.login) this.drawClock(now)
      else if (now.getSeconds() === 0) this.drawLoginClock(now)
    }
    if (this.login) return
    if (nowMs - this.lastChart > 120) {
      this.lastChart = nowMs
      this.chart.shift()
      this.chart.push(this.sample(nowMs / 120))
      this.drawChartArea()
    }
  }

  key(code: string, shift: boolean) {
    let changed = true
    if (code === 'Backspace') this.typed = this.typed.slice(0, -1)
    else if (code === 'Space') this.typed += ' '
    else if (code.startsWith('Key')) this.typed += shift ? code.slice(3) : code.slice(3).toLowerCase()
    else if (code.startsWith('Digit')) this.typed += code.slice(5)
    else if (code === 'Period') this.typed += '.'
    else if (code === 'Comma') this.typed += ','
    else if (code === 'Minus') this.typed += '-'
    else if (code === 'Enter') this.typed = ''
    else changed = false
    if (this.typed.length > 48) this.typed = this.typed.slice(-48)
    if (changed) this.drawTyped()
  }

  text(t: string) {
    this.typed = (this.typed + t).slice(-48)
    this.drawTyped()
  }

  private drawTyped() {
    if (this.login) this.drawLogin()
    else this.drawCode()
  }
}
