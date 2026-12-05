import { DurableObject } from "cloudflare:workers";
import {
  Close,
  MAX_NAME,
  MAX_OS,
  acceptMessage,
  authMessage,
  b64decode,
  b64encode,
  b64urlDecode,
  errorSocket,
  ipHash,
  isSid,
  rateKey,
  randomB64,
  randomHex,
  textTooLarge,
  truncate,
  verifyEd25519,
  MAX_FRAME,
  MAX_PENDING,
  day,
} from "./util";

export interface RelayEnv extends Env {
  AUTH_TIMEOUT_MS?: string;
  SESSION_TIMEOUT_MS?: string;
}

const RATE_WINDOW_MS = 60_000;
/** Connects from one IP to one id per minute. */
const RATE_PER_IP = 10;
/** Bound of the per-id log (attachments are limited to 16 KiB); when exceeded the oldest entries go. */
const RATE_LOG = 200;

const PING = '{"t":"ping"}';
const PONG = '{"t":"pong"}';
const PAIRED = '{"t":"paired"}';

/** [unix ms, hash of the client IP] of each accepted connect in the last minute. */
type RateLog = [number, number][];

// Socket state lives in the attachment so it survives hibernation and eviction.
type Att =
  | { r: "h"; id: string; ok: false; nonce: string; dl: number; rh: string } // control socket, waiting for auth
  | { r: "h"; id: string; ok: true; rl: RateLog } // authenticated control socket
  | { r: "v"; sid: string; p: boolean; dl: number } // viewer session socket (p = paired)
  | { r: "a"; sid: string } // host session socket, always paired
  | { r: "x" }; // closed by the relay

const sessionTag = (sid: string): string => `s:${sid}`;
const isOpen = (ws: WebSocket): boolean => ws.readyState === WebSocket.READY_STATE_OPEN;

function closeQuietly(ws: WebSocket, code?: number, reason?: string): void {
  try {
    ws.close(code, reason);
  } catch {
    // already closed
  }
}

/** Marks the socket dead, optionally sends `{"t":"error"}`, and closes it. */
function kill(ws: WebSocket, closeCode: number, reason: string, sendError: boolean): void {
  try {
    ws.serializeAttachment({ r: "x" } satisfies Att);
    if (sendError) ws.send(JSON.stringify({ t: "error", code: reason }));
  } catch {
    // already closed
  }
  closeQuietly(ws, closeCode, reason);
}

function isPing(text: string): boolean {
  if (text === PING) return true;
  if (text.length > 64) return false;
  try {
    return (JSON.parse(text) as { t?: unknown } | null)?.t === "ping";
  } catch {
    return false;
  }
}

function upgraded(client: WebSocket): Response {
  return new Response(null, { status: 101, webSocket: client });
}

/** One instance per device id: the host's control socket, its pending and paired sessions. */
export class Relay extends DurableObject<RelayEnv> {
  private peers = new Map<WebSocket, WebSocket>();

  constructor(ctx: DurableObjectState, env: RelayEnv) {
    super(ctx, env);
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair(PING, PONG));
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const id = url.searchParams.get("id") ?? "";
    switch (url.pathname) {
      case "/v1/host":
        return this.host(id, url.host);
      case "/v1/connect":
        return this.viewer(url, request.headers);
      case "/v1/accept":
        return this.accept(id, url);
      default:
        return new Response(null, { status: 404 });
    }
  }

  presence(): { online: boolean; last_seen: number | null } {
    const seen = this.ctx.storage.kv.get<number>("last_seen");
    return { online: this.control() !== undefined, last_seen: seen === undefined ? null : day(seen) };
  }

  private async host(id: string, relayHost: string): Promise<Response> {
    const [client, server] = Object.values(new WebSocketPair()) as [WebSocket, WebSocket];
    const nonce = randomB64(32);
    const dl = Date.now() + this.timeout("AUTH_TIMEOUT_MS", 10_000);
    this.ctx.acceptWebSocket(server, ["h"]);
    server.serializeAttachment({ r: "h", id, ok: false, nonce, dl, rh: relayHost } satisfies Att);
    server.send(JSON.stringify({ t: "challenge", nonce }));
    await this.schedule(dl);
    return upgraded(client);
  }

  private async viewer(url: URL, headers: Headers): Promise<Response> {
    const host = this.control();
    if (host === undefined) return errorSocket("offline", Close.OFFLINE);

    const att = host.deserializeAttachment() as Extract<Att, { ok: true }>;
    const now = Date.now();
    const ip = ipHash(rateKey(headers.get("x-rc-ip") ?? ""));
    const rl = att.rl.filter(([t]) => t > now - RATE_WINDOW_MS);
    if (this.waitingViewers() >= MAX_PENDING || rl.filter(([, h]) => h === ip).length >= RATE_PER_IP) {
      att.rl = rl;
      host.serializeAttachment(att);
      return errorSocket("rate_limited", Close.RATE_LIMITED);
    }
    rl.push([now, ip]);
    att.rl = rl.slice(-RATE_LOG);
    host.serializeAttachment(att);

    const sid = randomHex(8);
    const dl = now + this.timeout("SESSION_TIMEOUT_MS", 20_000);
    const [client, server] = Object.values(new WebSocketPair()) as [WebSocket, WebSocket];
    this.ctx.acceptWebSocket(server, [sessionTag(sid)]);
    server.serializeAttachment({ r: "v", sid, p: false, dl } satisfies Att);
    server.send(JSON.stringify({ t: "waiting", sid }));
    host.send(
      JSON.stringify({
        t: "incoming",
        sid,
        name: truncate(url.searchParams.get("name") ?? "", MAX_NAME),
        os: truncate(url.searchParams.get("os") ?? "", MAX_OS),
        country: headers.get("x-rc-country") || null,
      }),
    );
    await this.schedule(dl);
    return upgraded(client);
  }

  private async accept(id: string, url: URL): Promise<Response> {
    const sid = url.searchParams.get("sid") ?? "";
    const sig = b64urlDecode(url.searchParams.get("sig") ?? "");
    const stored = this.ctx.storage.kv.get<string>("key");
    const key = stored === undefined ? null : b64decode(stored);
    if (!isSid(sid) || !sig || !key || !(await verifyEd25519(key, sig, acceptMessage(url.host, id, sid)))) {
      return errorSocket("bad_auth", Close.BAD_AUTH);
    }

    let viewer: WebSocket | undefined;
    for (const ws of this.ctx.getWebSockets(sessionTag(sid))) {
      const a = ws.deserializeAttachment() as Att | null;
      if (a?.r === "a") return errorSocket("bad_auth", Close.BAD_AUTH);
      if (a?.r === "v" && !a.p && isOpen(ws)) viewer = ws;
    }
    if (viewer === undefined) return errorSocket("bad_auth", Close.BAD_AUTH);

    const va = viewer.deserializeAttachment() as Extract<Att, { r: "v" }>;
    if (va.dl <= Date.now()) {
      kill(viewer, Close.TIMEOUT, "timeout", true);
      return errorSocket("bad_auth", Close.BAD_AUTH);
    }

    const [client, server] = Object.values(new WebSocketPair()) as [WebSocket, WebSocket];
    this.ctx.acceptWebSocket(server, [sessionTag(sid)]);
    server.serializeAttachment({ r: "a", sid } satisfies Att);
    viewer.serializeAttachment({ r: "v", sid, p: true, dl: 0 } satisfies Att);
    this.peers.set(viewer, server);
    this.peers.set(server, viewer);
    viewer.send(PAIRED);
    server.send(PAIRED);
    return upgraded(client);
  }

  webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): void | Promise<void> {
    if (typeof message !== "string") {
      if (message.byteLength > MAX_FRAME) return this.tooLarge(ws);
      const peer = this.peers.get(ws) ?? this.resolvePeer(ws);
      if (peer !== undefined) {
        try {
          peer.send(message);
        } catch {
          // peer is closing; its close handler tears the pair down
        }
      }
      return;
    }
    if (textTooLarge(message)) return this.tooLarge(ws);
    const att = ws.deserializeAttachment() as Att | null;
    if (att?.r === "h" && !att.ok) return this.auth(ws, att, message);
    if (isPing(message)) ws.send(PONG);
  }

  webSocketClose(ws: WebSocket, code: number): void {
    this.closed(ws, code);
  }

  webSocketError(ws: WebSocket): void {
    this.closed(ws, 1011);
  }

  async alarm(): Promise<void> {
    const now = Date.now();
    let next = Infinity;
    for (const ws of this.ctx.getWebSockets()) {
      const a = ws.deserializeAttachment() as Att | null;
      if (a === null) continue;
      if (a.r === "h" && !a.ok) {
        if (a.dl <= now) kill(ws, Close.BAD_AUTH, "bad_auth", true);
        else next = Math.min(next, a.dl);
      } else if (a.r === "v" && !a.p) {
        if (a.dl <= now) kill(ws, Close.TIMEOUT, "timeout", true);
        else next = Math.min(next, a.dl);
      }
    }
    if (next !== Infinity) await this.ctx.storage.setAlarm(next);
  }

  private async auth(ws: WebSocket, att: Extract<Att, { ok: false }>, text: string): Promise<void> {
    if (isPing(text)) {
      ws.send(PONG);
      return;
    }
    let m: Record<string, unknown> | null = null;
    try {
      const v: unknown = JSON.parse(text);
      if (typeof v === "object" && v !== null) m = v as Record<string, unknown>;
    } catch {
      // malformed
    }
    const fields = ["key", "sig", "name", "os", "ver"] as const;
    if (m?.t !== "auth" || !fields.every((f) => typeof m[f] === "string")) {
      return kill(ws, Close.BAD_AUTH, "bad_auth", true);
    }
    const key = b64decode(m.key as string);
    const sig = b64decode(m.sig as string);
    if (!key || !sig || !(await verifyEd25519(key, sig, authMessage(att.rh, att.id, att.nonce)))) {
      return kill(ws, Close.BAD_AUTH, "bad_auth", true);
    }

    // The socket may have timed out or authenticated in another event while the signature was checked.
    const cur = ws.deserializeAttachment() as Att | null;
    if (cur?.r !== "h" || cur.ok) return;

    const kv = this.ctx.storage.kv;
    const keyB64 = b64encode(key);
    const stored = kv.get<string>("key");
    if (stored !== undefined && stored !== keyB64) return kill(ws, Close.ID_TAKEN, "id_taken", true);
    if (stored === undefined) kv.put("key", keyB64);
    this.seen();

    let rl: RateLog = [];
    for (const other of this.ctx.getWebSockets("h")) {
      if (other === ws) continue;
      const oa = other.deserializeAttachment() as Att | null;
      if (oa?.r === "h" && oa.ok) {
        rl = oa.rl;
        kill(other, Close.REPLACED, "replaced", false);
      }
    }
    ws.serializeAttachment({ r: "h", id: att.id, ok: true, rl } satisfies Att);
    ws.send(JSON.stringify({ t: "ok", claimed: stored === undefined }));
  }

  private closed(ws: WebSocket, code: number): void {
    const att = ws.deserializeAttachment() as Att | null;
    const peer = this.peers.get(ws) ?? (att?.r === "v" || att?.r === "a" ? this.findPeer(ws, att.sid) : undefined);
    this.peers.delete(ws);
    if (att?.r === "h" && att.ok) this.seen();
    if (peer !== undefined) {
      this.peers.delete(peer);
      kill(peer, Close.PEER_LEFT, "peer_left", false);
    }
    try {
      ws.serializeAttachment({ r: "x" } satisfies Att);
    } catch {
      // already gone
    }
    closeQuietly(ws, code >= 3000 && code <= 4999 ? code : 1000);
  }

  private tooLarge(ws: WebSocket): void {
    const peer = this.peers.get(ws) ?? this.resolvePeer(ws);
    this.peers.delete(ws);
    kill(ws, Close.BAD_REQUEST, "too_large", false);
    if (peer !== undefined) {
      this.peers.delete(peer);
      kill(peer, Close.PEER_LEFT, "peer_left", false);
    }
  }

  /** The paired peer of a session socket, from tags and attachments (after hibernation). */
  private resolvePeer(ws: WebSocket): WebSocket | undefined {
    const att = ws.deserializeAttachment() as Att | null;
    if (!(att?.r === "a" || (att?.r === "v" && att.p))) return undefined;
    const peer = this.findPeer(ws, att.sid);
    if (peer !== undefined) {
      this.peers.set(ws, peer);
      this.peers.set(peer, ws);
    }
    return peer;
  }

  private findPeer(ws: WebSocket, sid: string): WebSocket | undefined {
    const role = (ws.deserializeAttachment() as Att | null)?.r;
    for (const other of this.ctx.getWebSockets(sessionTag(sid))) {
      if (other === ws) continue;
      const r = (other.deserializeAttachment() as Att | null)?.r;
      if ((r === "a" || r === "v") && r !== role) return other;
    }
    return undefined;
  }

  /** Records today as last_seen; writes only when the day changed. */
  private seen(): void {
    const today = day(Date.now());
    if (this.ctx.storage.kv.get<number>("last_seen") !== today) this.ctx.storage.kv.put("last_seen", today);
  }

  private waitingViewers(): number {
    let n = 0;
    for (const ws of this.ctx.getWebSockets()) {
      const a = ws.deserializeAttachment() as Att | null;
      if (a?.r === "v" && !a.p && isOpen(ws)) n++;
    }
    return n;
  }

  /** The authenticated control socket, if the host is online. */
  private control(): WebSocket | undefined {
    for (const ws of this.ctx.getWebSockets("h")) {
      const a = ws.deserializeAttachment() as Att | null;
      if (a?.r === "h" && a.ok && isOpen(ws)) return ws;
    }
    return undefined;
  }

  private timeout(name: "AUTH_TIMEOUT_MS" | "SESSION_TIMEOUT_MS", fallback: number): number {
    const v = Number(this.env[name]);
    return Number.isFinite(v) && v > 0 ? v : fallback;
  }

  private async schedule(at: number): Promise<void> {
    const cur = await this.ctx.storage.getAlarm();
    if (cur === null || cur > at) await this.ctx.storage.setAlarm(at);
  }
}
