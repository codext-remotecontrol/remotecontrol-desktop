export const VERSION = "2.0.0";

export const MAX_FRAME = 256 * 1024;
/** Viewers waiting for one host at a time. */
export const MAX_PENDING = 10;
export const MAX_IDS = 100;
export const MAX_NAME = 64;
export const MAX_OS = 32;

export const Close = {
  ID_TAKEN: 4001,
  REPLACED: 4002,
  BAD_AUTH: 4003,
  OFFLINE: 4004,
  TIMEOUT: 4005,
  BAD_REQUEST: 4006,
  RATE_LIMITED: 4008,
  PEER_LEFT: 4010,
} as const;

const ID_RE = /^[1-9][0-9]{8}$/;
const SID_RE = /^[0-9a-f]{16}$/;
const B64_RE = /^[A-Za-z0-9+/]*={0,2}$/;
const B64URL_RE = /^[A-Za-z0-9_-]*={0,2}$/;

export const isId = (s: string): boolean => ID_RE.test(s);
export const isSid = (s: string): boolean => SID_RE.test(s);

export function b64decode(s: string): Uint8Array | null {
  if (!B64_RE.test(s) || s.length % 4 === 1) return null;
  try {
    const bin = atob(s);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  } catch {
    return null;
  }
}

export function b64urlDecode(s: string): Uint8Array | null {
  if (!B64URL_RE.test(s)) return null;
  return b64decode(s.replaceAll("-", "+").replaceAll("_", "/"));
}

export function b64encode(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin);
}

export function randomHex(n: number): string {
  const b = crypto.getRandomValues(new Uint8Array(n));
  let s = "";
  for (const x of b) s += x.toString(16).padStart(2, "0");
  return s;
}

export function randomB64(n: number): string {
  return b64encode(crypto.getRandomValues(new Uint8Array(n)));
}

// Encodings of the 8 small-order points of Ed25519 plus their non-canonical twins, sign bit cleared.
// A small-order public key would let anyone forge signatures for it, so such keys are refused.
const SMALL_ORDER = [
  "0000000000000000000000000000000000000000000000000000000000000000",
  "0100000000000000000000000000000000000000000000000000000000000000",
  "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
  "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
  "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
  "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
  "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
].map((h) => Uint8Array.from(h.match(/../g)!, (x) => parseInt(x, 16)));

export function hasSmallOrder(key: Uint8Array): boolean {
  return SMALL_ORDER.some((bad) => {
    let diff = (key[31]! & 0x7f) ^ bad[31]!;
    for (let i = 0; i < 31; i++) diff |= key[i]! ^ bad[i]!;
    return diff === 0;
  });
}

const encoder = new TextEncoder();

export async function verifyEd25519(key: Uint8Array, sig: Uint8Array, msg: string): Promise<boolean> {
  if (key.length !== 32 || sig.length !== 64 || hasSmallOrder(key)) return false;
  try {
    const k = await crypto.subtle.importKey("raw", key, { name: "Ed25519" }, false, ["verify"]);
    return await crypto.subtle.verify("Ed25519", k, sig, encoder.encode(msg));
  } catch {
    return false;
  }
}

// `relayHost` is the host[:port] the client connected to (URL.host: lowercase, default port omitted).
export const authMessage = (relayHost: string, id: string, nonce: string): string =>
  `rc-relay-auth-v1:${relayHost}:${id}:${nonce}`;
export const acceptMessage = (relayHost: string, id: string, sid: string): string =>
  `rc-relay-accept-v1:${relayHost}:${id}:${sid}`;

/** The address limits are counted for: IPv4 as is, IPv6 per /48 (one site). */
export function rateKey(ip: string): string {
  if (!ip.includes(":")) return ip;
  const v6 = ip.toLowerCase();
  const mapped = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/.exec(v6);
  if (mapped) return mapped[1]!;
  const halves = v6.split("::");
  if (halves.length > 2) return v6;
  const left = halves[0] ? halves[0].split(":") : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(":") : [];
  const groups =
    halves.length === 2 ? [...left, ...Array<string>(Math.max(0, 8 - left.length - right.length)).fill("0"), ...right] : left;
  return `${groups.slice(0, 3).map((g) => parseInt(g, 16).toString(16)).join(":")}::/48`;
}

const DAY_MS = 86_400_000;
/** Start of the UTC day of `ms`: the only precision `last_seen` is kept and reported in. */
export const day = (ms: number): number => ms - (ms % DAY_MS);

// Cheap 32-bit FNV-1a, used to keep client IPs out of socket attachments.
export function ipHash(ip: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < ip.length; i++) {
    h ^= ip.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

export function textTooLarge(s: string): boolean {
  return s.length * 3 > MAX_FRAME && encoder.encode(s).byteLength > MAX_FRAME;
}

export function truncate(s: string, max: number): string {
  const chars = Array.from(s);
  return chars.length > max ? chars.slice(0, max).join("") : s;
}

/** Accepts the WebSocket, sends `{"t":"error","code":code}` and closes it with `closeCode`. */
export function errorSocket(code: string, closeCode: number): Response {
  const pair = new WebSocketPair();
  const server = pair[1];
  server.accept();
  server.send(JSON.stringify({ t: "error", code }));
  server.close(closeCode, code);
  return new Response(null, { status: 101, webSocket: pair[0] });
}
