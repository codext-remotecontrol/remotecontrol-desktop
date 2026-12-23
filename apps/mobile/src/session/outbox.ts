import { Directory, File, Paths } from 'expo-file-system'

import { fileName } from '@/lib/paths'

const outbox = new Directory(Paths.cache, 'Outbox')
let next = 0

/** The pickers name files by a random ID. The computer should get the name the file has on the phone. */
export function toOutbox(uri: string, name: string | null | undefined): string {
  if (!name) return uri
  const folder = new Directory(outbox, `${Date.now()}-${next++}`)
  folder.create({ intermediates: true })
  const file = new File(uri)
  file.moveSync(new File(folder, fileName(name)))
  return file.uri
}

export function emptyOutbox(): void {
  if (outbox.exists) outbox.delete()
}
