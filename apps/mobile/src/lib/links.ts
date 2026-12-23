import { findId, idProblem } from './id'
import { DEFAULT_RELAY, normalizeRelay } from './relay'

/** `relay` is missing when only an ID is known; a link always means one. */
export type ConnectTarget = { id: string; password?: string; relay?: string }

const LINK = /(?:https:\/\/codext\.de\/remotecontrol\/connect\/?|remotecontrol:\/{2,3}connect\/?)[?#](\S+)/i
const MAX_PASSWORD = 256

function params(query: string): Map<string, string> {
  const out = new Map<string, string>()
  for (const part of query.split(/[&#?]/)) {
    const at = part.indexOf('=')
    if (at < 1) continue
    try {
      out.set(part.slice(0, at), decodeURIComponent(part.slice(at + 1)))
    } catch {
      continue
    }
  }
  return out
}

/** Reads the connect link in a text (docs/MOBILE.md), or null. */
export function parseConnectLink(text: string): ConnectTarget | null {
  const query = text.match(LINK)?.[1]
  if (!query) return null
  const values = params(query)
  const id = values.get('id') ?? ''
  if (!/^\d+$/.test(id) || idProblem(id)) return null
  const relay = values.has('relay') ? normalizeRelay(values.get('relay') ?? '') : DEFAULT_RELAY
  if (!relay) return null
  const target: ConnectTarget = { id, relay }
  const password = values.get('pw')
  if (password && password.length <= MAX_PASSWORD) target.password = password
  return target
}

/** What someone pasted: a connect link, or a text with an ID in it. */
export function parsePasted(text: string): ConnectTarget | null {
  const link = parseConnectLink(text)
  if (link) return link
  const id = findId(text)
  return id ? { id } : null
}
