import type { DirEntry } from '@/engine/types'
import type { IconName } from '@/ui/icons'

const IMAGES = new Set(['png', 'jpg', 'jpeg', 'gif', 'heic', 'webp', 'tiff', 'svg'])
const TEXTS = new Set(['txt', 'md', 'pdf', 'doc', 'docx', 'rtf', 'pages', 'xls', 'xlsx', 'csv', 'numbers'])

export function fileIcon(entry: Pick<DirEntry, 'name' | 'isDir'>): IconName {
  if (entry.isDir) return 'folder'
  const extension = entry.name.split('.').pop()?.toLowerCase() ?? ''
  if (IMAGES.has(extension)) return 'image'
  return TEXTS.has(extension) ? 'fileText' : 'file'
}

/** Folders first, then by name; hidden files stay out of the way. */
export function visibleEntries(entries: DirEntry[]): DirEntry[] {
  return entries
    .filter((e) => !e.name.startsWith('.'))
    .sort((a, b) => Number(b.isDir) - Number(a.isDir) || a.name.localeCompare(b.name, undefined, { numeric: true }))
}
