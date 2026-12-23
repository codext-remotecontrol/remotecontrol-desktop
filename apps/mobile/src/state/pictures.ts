import { Directory, File } from 'expo-file-system'

import { privateFolder } from './privateFolder'

const folder = new Directory(privateFolder, 'pictures')

/** Only the name is stored: the path of the folder changes with app updates. */
export function pictureUri(name: string): string {
  return new File(folder, name).uri
}

export function keepPicture(id: string, uri: string): string {
  if (!folder.exists) folder.create({ intermediates: true })
  const source = new File(uri)
  const name = `${id}-${Date.now()}${source.extension}`
  source.moveSync(new File(folder, name))
  return name
}

export function deletePicture(name: string | null): void {
  if (!name) return
  const file = new File(folder, name)
  if (file.exists) file.delete()
}
