import { Paths } from 'expo-file-system'
import { openDatabaseSync } from 'expo-sqlite'
import { createJSONStorage } from 'zustand/middleware'

/** The Files app shows the documents folder with the downloads; it leaves out names with a dot. */
const db = openDatabaseSync('state.db', {}, `${Paths.document.uri.replace(/\/$/, '')}/.state`)
db.execSync('CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)')

/** Synchronous, so the first frame already shows what is stored. */
export const syncStorage = <T>() =>
  createJSONStorage<T>(() => ({
    getItem: (key) => db.getFirstSync<{ value: string }>('SELECT value FROM state WHERE key = ?', key)?.value ?? null,
    setItem: (key, value) => void db.runSync('INSERT OR REPLACE INTO state (key, value) VALUES (?, ?)', key, value),
    removeItem: (key) => void db.runSync('DELETE FROM state WHERE key = ?', key),
  }))
