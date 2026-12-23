import { Directory, File, Paths } from 'expo-file-system'

// The leading dot keeps the folder out of the Files app, which shows the documents folder.
const folder = new Directory(Paths.document, '.pictures')

/** Only the name is stored: the path of the documents folder changes with app updates. */
export function pictureUri(name: string): string {
  return new File(folder, name).uri
}

export function keepPicture(id: string, uri: string): string {
  if (!folder.exists) folder.create({ intermediates: true })
  const source = new File(uri)
  const name = `${id}-${Date.now()}${source.extension}`
  source.copySync(new File(folder, name))
  return name
}

export function deletePicture(name: string | null): void {
  if (!name) return
  const file = new File(folder, name)
  if (file.exists) file.delete()
}
