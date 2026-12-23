import * as SecureStore from 'expo-secure-store'

const options: SecureStore.SecureStoreOptions = {
  keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
}
const key = (id: string) => `password.${id}`

export function readPassword(id: string): string | null {
  try {
    return SecureStore.getItem(key(id), options)
  } catch {
    return null
  }
}

/** Tells whether a password is stored now. Without a safe place it is not kept at all. */
export function writePassword(id: string, password: string | null): boolean {
  if (!password) {
    void SecureStore.deleteItemAsync(key(id), options).catch(() => {})
    return false
  }
  try {
    SecureStore.setItem(key(id), password, options)
    return true
  } catch {
    return false
  }
}
