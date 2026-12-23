import type { AuthMode, DirEntry, DisplayInfo, HostInfo, Os } from '../../modules/remote-engine/types'

export type Fate =
  | 'connects'
  | 'approval'
  | 'second-factor'
  | 'wrong-password'
  | 'offline'
  | 'changed-key'
  | 'drops'
  | 'locked-out'
  | 'denied'
  | 'version'
  | 'closes'

export type MockComputer = {
  id: string
  name: string
  os: Os
  fate: Fate
  authMode: AuthMode
  pictures: number[]
  displays: DisplayInfo[]
  lastSeen: number | null
}

const picture = {
  mac: require('./pictures/mac.jpg') as number,
  mac2: require('./pictures/mac2.jpg') as number,
  windows: require('./pictures/windows.jpg') as number,
  linux: require('./pictures/linux.jpg') as number,
}

const display = (id: number, name: string, width: number, height: number): DisplayInfo => ({
  id,
  name,
  width,
  height,
  scale: 1,
  x: 0,
  y: 0,
  primary: id === 1,
})

const shapes = {
  mac: { os: 'macos' as const, pictures: [picture.mac], displays: [display(1, 'Built-in Display', 1728, 1117)] },
  twoDisplays: {
    os: 'macos' as const,
    pictures: [picture.mac, picture.mac2],
    displays: [display(1, 'Built-in Display', 1728, 1117), display(2, 'Studio Display', 2560, 1440)],
  },
  windows: { os: 'windows' as const, pictures: [picture.windows], displays: [display(1, 'DELL U2723', 1920, 1080)] },
  linux: { os: 'linux' as const, pictures: [picture.linux], displays: [display(1, 'HDMI-1', 1920, 1200)] },
}

const HOUR = 3_600_000
const permanent = 'permanent-password' as const

export const computers: MockComputer[] = [
  {
    id: '111111111',
    name: 'MacBook Pro',
    fate: 'connects',
    authMode: permanent,
    lastSeen: null,
    ...shapes.twoDisplays,
  },
  { id: '222222222', name: 'Studio PC', fate: 'approval', authMode: 'approved', lastSeen: null, ...shapes.windows },
  { id: '333333333', name: 'Mac mini', fate: 'second-factor', authMode: permanent, lastSeen: null, ...shapes.mac },
  {
    id: '444444444',
    name: 'Home server',
    fate: 'wrong-password',
    authMode: permanent,
    lastSeen: null,
    ...shapes.linux,
  },
  { id: '555555555', name: 'iMac upstairs', fate: 'offline', authMode: permanent, lastSeen: -26 * HOUR, ...shapes.mac },
  { id: '666666666', name: 'Front desk', fate: 'changed-key', authMode: permanent, lastSeen: null, ...shapes.windows },
  { id: '777777777', name: 'Train laptop', fate: 'drops', authMode: permanent, lastSeen: null, ...shapes.windows },
  { id: '811111111', name: 'Anna’s Mac', fate: 'denied', authMode: 'approved', lastSeen: null, ...shapes.mac },
  { id: '822222222', name: 'Workshop', fate: 'locked-out', authMode: permanent, lastSeen: null, ...shapes.linux },
  { id: '833333333', name: 'Old laptop', fate: 'version', authMode: permanent, lastSeen: null, ...shapes.windows },
  { id: '844444444', name: 'Reception', fate: 'closes', authMode: 'one-time-password', lastSeen: null, ...shapes.mac },
]

export const hostInfo = (c: MockComputer, activeDisplay: number): HostInfo => ({
  name: c.name,
  os: c.os,
  hostname: `${c.name.toLowerCase().replaceAll(' ', '-')}.local`,
  displays: c.displays,
  activeDisplay,
  permissions: { control: true, clipboard: true, files: true, audio: true },
  authMode: c.authMode,
  fingerprint: 'A41C 09F2 77BE 5D10 C3E8 1F64',
  features: ['restart', 'lock', 'autostart', 'wake-info'],
})

const DAY = 24 * HOUR
const folder = (name: string, days: number): DirEntry => ({
  name,
  isDir: true,
  size: 0,
  modified: Date.now() - days * DAY,
})
const file = (name: string, size: number, days: number): DirEntry => ({
  name,
  isDir: false,
  size,
  modified: Date.now() - days * DAY,
})

export function listFolder(path: string): DirEntry[] {
  if (path === '/Users/anna') {
    return [
      folder('Desktop', 0),
      folder('Documents', 1),
      folder('Downloads', 0),
      folder('Movies', 40),
      folder('Music', 90),
      folder('Pictures', 3),
      folder('Projects', 2),
      file('Budget 2026.xlsx', 184_320, 1),
      file('Trip to Lisbon.pdf', 2_411_520, 2),
    ]
  }
  if (path.endsWith('/Music')) return []
  return [
    folder('Archive', 60),
    file('Contract for the new office, signed version (final).pdf', 1_203_400, 4),
    file('Holiday.mov', 1_834_220_100, 12),
    file('IMG_2041.heic', 3_120_400, 3),
    file('Notes.md', 4_120, 1),
    file('Presentation.key', 48_220_000, 9),
  ]
}
