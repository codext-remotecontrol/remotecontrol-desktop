import { getLocales } from 'expo-localization'

import { de } from './de'
import { en, type MessageKey } from './en'

export type { MessageKey }

const phone = getLocales()[0]

export const language = phone?.languageCode === 'de' ? 'de' : 'en'
/** For dates and numbers: the phone's own region, as long as it speaks the app's language. */
export const locale = phone && phone.languageCode === language ? phone.languageTag : language

const messages = language === 'de' ? de : en

export function t(key: MessageKey, vars?: Record<string, string | number>): string {
  const text = messages[key]
  return vars ? text.replace(/\{(\w+)\}/g, (match, name: string) => String(vars[name] ?? match)) : text
}
