/** The engine works with plain paths, Expo with file URIs. */
export function toPath(uri: string): string {
  return uri.startsWith('file://') ? decodeURIComponent(uri.slice('file://'.length)) : uri
}

export function toUri(path: string): string {
  return path.startsWith('file://') ? path : `file://${path.split('/').map(encodeURIComponent).join('/')}`
}

/** A folder or file on the computer, which may use backslashes. */
export function joinRemote(folder: string, name: string): string {
  const separator = folder.includes('\\') && !folder.includes('/') ? '\\' : '/'
  return folder.endsWith(separator) ? folder + name : folder + separator + name
}

export function remoteName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

/** A name that is safe for a file on this phone. */
export function fileName(name: string): string {
  const safe = name.replace(/[\\/:]/g, '-')
  return /^\.{0,2}$/.test(safe) ? 'file' : safe
}
