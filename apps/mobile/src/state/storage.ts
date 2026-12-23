import { deleteDatabaseSync, openDatabaseSync } from 'expo-sqlite'
import { createJSONStorage } from 'zustand/middleware'

import { privateFolder } from './privateFolder'

const FILE = 'state.db'

function open() {
  const db = openDatabaseSync(FILE, {}, privateFolder)
  try {
    db.execSync('CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)')
    return db
  } catch (e) {
    db.closeSync()
    throw e
  }
}

/** A damaged file costs the list of computers, but the app still starts. */
function openOrStartAgain() {
  try {
    return open()
  } catch {
    deleteDatabaseSync(FILE, privateFolder)
    return open()
  }
}

const db = openOrStartAgain()

/** Synchronous, so the first frame already shows what is stored. */
export const syncStorage = <T>() =>
  createJSONStorage<T>(() => ({
    getItem: (key) => db.getFirstSync<{ value: string }>('SELECT value FROM state WHERE key = ?', key)?.value ?? null,
    setItem: (key, value) => void db.runSync('INSERT OR REPLACE INTO state (key, value) VALUES (?, ?)', key, value),
    removeItem: (key) => void db.runSync('DELETE FROM state WHERE key = ?', key),
  }))
