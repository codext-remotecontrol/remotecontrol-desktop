import { Storage } from 'expo-sqlite/kv-store'
import { createJSONStorage } from 'zustand/middleware'

/** Synchronous, so the first frame already shows what is stored. */
export const syncStorage = <T>() =>
  createJSONStorage<T>(() => ({
    getItem: (key) => Storage.getItemSync(key),
    setItem: (key, value) => Storage.setItemSync(key, value),
    removeItem: (key) => void Storage.removeItemSync(key),
  }))
